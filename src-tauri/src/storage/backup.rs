use aes_gcm::{
    Aes256Gcm, Key, Nonce,
    aead::{Aead, KeyInit},
};
use anyhow::{Context, Result, bail, ensure};
use pbkdf2::pbkdf2_hmac;
use rand::RngCore;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::{fs, path::Path};

const BACKUP_MAGIC: &[u8; 8] = b"AFWBK200";
const PBKDF2_ITERS: u32 = 100_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DbStats {
    pub home_dir: String,
    pub workbench_bytes: u64,
    pub market_bytes: u64,
    pub bars_1d_count: i64,
    pub bars_intraday_count: i64,
    pub skills_count: i64,
    pub memory_rules_count: i64,
}

pub fn db_stats(dir: &Path, wb_conn: &Connection, mkt_conn: &Connection) -> Result<DbStats> {
    let wb_size = fs::metadata(dir.join("workbench.sqlite"))
        .map(|m| m.len())
        .unwrap_or(0);
    let mkt_size = fs::metadata(dir.join("market.sqlite"))
        .map(|m| m.len())
        .unwrap_or(0);
    let bars_1d_count: i64 = mkt_conn
        .query_row("SELECT count(*) FROM bars_1d", [], |r| r.get(0))
        .unwrap_or(0);
    let bars_intraday_count: i64 = mkt_conn
        .query_row("SELECT count(*) FROM bars_intraday", [], |r| r.get(0))
        .unwrap_or(0);
    let skills_count: i64 = wb_conn
        .query_row("SELECT count(*) FROM skills", [], |r| r.get(0))
        .unwrap_or(0);
    let memory_rules_count: i64 = wb_conn
        .query_row("SELECT count(*) FROM memory_rules", [], |r| r.get(0))
        .unwrap_or(0);

    Ok(DbStats {
        home_dir: dir.display().to_string(),
        workbench_bytes: wb_size,
        market_bytes: mkt_size,
        bars_1d_count,
        bars_intraday_count,
        skills_count,
        memory_rules_count,
    })
}

fn derive_key(password: &str, salt: &[u8; 16]) -> [u8; 32] {
    let mut key = [0u8; 32];
    pbkdf2_hmac::<Sha256>(password.as_bytes(), salt, PBKDF2_ITERS, &mut key);
    key
}

/// Creates a consistent SQLite snapshot of `workbench.sqlite` via `VACUUM INTO`
/// and encrypts it with PBKDF2-HMAC-SHA256 + AES-256-GCM.
pub fn export_encrypted_backup(
    dir: &Path,
    wb_conn: &Connection,
    password: &str,
) -> Result<Vec<u8>> {
    ensure!(password.len() >= 6, "备份密码至少需要 6 位字符");
    let tmp = tempfile::NamedTempFile::new_in(dir)?;
    let tmp_path = tmp.path().to_path_buf();
    drop(tmp);
    let _ = fs::remove_file(&tmp_path);

    let escaped = tmp_path.to_string_lossy().replace('\'', "''");
    wb_conn.execute_batch(&format!("VACUUM INTO '{escaped}';"))?;
    let plain = fs::read(&tmp_path).context("读取快照文件失败")?;
    let _ = fs::remove_file(&tmp_path);

    let mut salt = [0u8; 16];
    let mut nonce_bytes = [0u8; 12];
    let mut rng = rand::thread_rng();
    rng.fill_bytes(&mut salt);
    rng.fill_bytes(&mut nonce_bytes);

    let raw_key = derive_key(password, &salt);
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&raw_key));
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce_bytes), plain.as_slice())
        .map_err(|e| anyhow::anyhow!("加密备份失败: {e}"))?;

    let mut out = Vec::with_capacity(BACKUP_MAGIC.len() + 16 + 12 + ciphertext.len());
    out.extend_from_slice(BACKUP_MAGIC);
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Decrypts an encrypted `.afbak` backup and restores `workbench.sqlite` atomically.
pub fn restore_encrypted_backup(dir: &Path, payload: &[u8], password: &str) -> Result<()> {
    ensure!(
        payload.len() > BACKUP_MAGIC.len() + 28 && &payload[..8] == BACKUP_MAGIC,
        "无效的加密备份文件头"
    );
    let mut salt = [0u8; 16];
    let mut nonce_bytes = [0u8; 12];
    salt.copy_from_slice(&payload[8..24]);
    nonce_bytes.copy_from_slice(&payload[24..36]);
    let ciphertext = &payload[36..];

    let raw_key = derive_key(password, &salt);
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&raw_key));
    let plain = cipher
        .decrypt(Nonce::from_slice(&nonce_bytes), ciphertext)
        .map_err(|_| anyhow::anyhow!("密码错误或备份文件已损坏"))?;

    // Quick SQLite header verification
    if !plain.starts_with(b"SQLite format 3\0") {
        bail!("解密内容不是有效的 SQLite 数据库");
    }

    let tmp_restore = dir.join("workbench.restore.tmp");
    fs::write(&tmp_restore, &plain)?;
    // Verify integrity via rusqlite
    {
        let check = Connection::open(&tmp_restore)?;
        let ok: String = check.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        ensure!(ok == "ok", "恢复数据库完整性校验失败: {ok}");
    }
    // Remove stale WAL/SHM before swap
    let _ = fs::remove_file(dir.join("workbench.sqlite-wal"));
    let _ = fs::remove_file(dir.join("workbench.sqlite-shm"));
    fs::rename(&tmp_restore, dir.join("workbench.sqlite"))?;
    Ok(())
}
