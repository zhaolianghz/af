//! Named, user-imported MCP servers shared by the interactive and background workers.

mod definition;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use definition::Definition;
#[cfg(target_os = "macos")]
use security_framework::{passwords, random::SecRandom};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::ErrorKind,
    path::Path,
};

const FILENAME: &str = "market-mcp.json";
const SERVICE: &str = "AF Selector · Imported Market MCP";
type Profiles = BTreeMap<String, Profile>;

#[derive(Serialize, Deserialize)]
struct Profile {
    transport: String,
    #[serde(default)]
    revision: String,
    #[serde(flatten)]
    storage: Storage,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Storage {
    Definition(Definition),
    Keychain(String),
}

trait Vault {
    fn put(&self, account: &str, bytes: &[u8]) -> Result<()>;
    fn get(&self, account: &str) -> Result<Vec<u8>>;
    fn remove(&self, account: &str);
}

struct Keychain;

#[cfg(target_os = "macos")]
impl Vault for Keychain {
    fn put(&self, account: &str, bytes: &[u8]) -> Result<()> {
        passwords::set_generic_password(SERVICE, account, bytes)
            .context("无法将 MCP 配置保存到 macOS 钥匙串")
    }
    fn get(&self, account: &str) -> Result<Vec<u8>> {
        passwords::get_generic_password(SERVICE, account)
            .context("无法从 macOS 钥匙串读取 MCP 配置")
    }
    fn remove(&self, account: &str) {
        let _ = passwords::delete_generic_password(SERVICE, account);
    }
}

#[cfg(not(target_os = "macos"))]
impl Vault for Keychain {
    fn put(&self, _account: &str, _bytes: &[u8]) -> Result<()> {
        anyhow::bail!("当前系统不支持 macOS 钥匙串托管凭证")
    }
    fn get(&self, _account: &str) -> Result<Vec<u8>> {
        anyhow::bail!("当前系统不支持 macOS 钥匙串托管凭证")
    }
    fn remove(&self, _account: &str) {}
}

fn read(dir: &Path) -> Result<Profiles> {
    let mut profiles: Profiles = match File::open(dir.join(FILENAME)) {
        Ok(file) => serde_json::from_reader(file)
            .map_err(|_| anyhow::anyhow!("已保存的 MCP 配置索引损坏"))?,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Profiles::new()),
        Err(e) => return Err(e).context("无法读取 MCP 配置索引"),
    };
    for (name, profile) in &mut profiles {
        if profile.revision.is_empty() {
            // Older indexes contain either a public definition or an opaque Keychain locator.
            // Use only this persisted representation, independent of environment or vault access.
            let stored = serde_json::to_vec(&(name, &profile.transport, &profile.storage))?;
            profile.revision = format!("r0-{}", URL_SAFE_NO_PAD.encode(Sha256::digest(stored)));
        } else {
            let valid = match profile.revision.split_once('-') {
                Some(("r1", id)) if id.len() == 32 => id,
                Some(("r0", id)) if id.len() == 43 => id,
                _ => anyhow::bail!("已保存的 MCP 配置版本无效"),
            };
            ensure!(
                valid
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
                "已保存的 MCP 配置版本无效"
            );
        }
    }
    Ok(profiles)
}

fn random_id() -> Result<String> {
    let mut id = [0_u8; 24];
    #[cfg(target_os = "macos")]
    SecRandom::default().copy_bytes(&mut id)?;
    #[cfg(not(target_os = "macos"))]
    {
        use rand::RngCore;
        rand::thread_rng().fill_bytes(&mut id);
    }
    Ok(URL_SAFE_NO_PAD.encode(id))
}

fn lock_file(dir: &Path) -> Result<File> {
    fs::create_dir_all(dir)?;
    Ok(File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("market-mcp.lock"))?)
}

fn metadata(profiles: &Profiles) -> Value {
    Value::Array(
        profiles
            .iter()
            .map(|(name, profile)| json!({"name":name,"transport":profile.transport,"revision":profile.revision}))
            .collect(),
    )
}

/// This metadata is the only part of an imported definition exposed to the WebView.
pub fn list(dir: &Path) -> Result<Value> {
    Ok(metadata(&read(dir)?))
}

pub fn require_profile(dir: &Path, name: &str) -> Result<()> {
    ensure!(read(dir)?.contains_key(name), "请选择已导入的 MCP 配置");
    Ok(())
}

pub fn import(dir: &Path, config: &Value) -> Result<Value> {
    import_with(dir, config, &Keychain)
}

fn import_with(dir: &Path, config: &Value, vault: &dyn Vault) -> Result<Value> {
    let definitions = definition::parse(config)?;
    let lock = lock_file(dir)?;
    lock.lock()?;
    let mut profiles = read(dir)?;
    let mut staged = Vec::new();
    let mut retired = Vec::new();
    let committed = (|| -> Result<()> {
        for (name, definition) in definitions {
            let transport = definition.transport().to_owned();
            let revision = format!("r1-{}", random_id()?);
            let storage = if definition.needs_vault() {
                // Write a new immutable revision before publishing its reference.
                // A failing write cannot invalidate a previously usable profile.
                let account = random_id()?;
                vault.put(&account, &serde_json::to_vec(&definition)?)?;
                staged.push(account.clone());
                Storage::Keychain(account)
            } else {
                Storage::Definition(definition)
            };
            if let Some(Profile {
                storage: Storage::Keychain(account),
                ..
            }) = profiles.insert(
                name,
                Profile {
                    transport,
                    revision,
                    storage,
                },
            ) {
                retired.push(account);
            }
        }
        ensure!(profiles.len() <= 256, "已导入的 MCP 服务器超过 256 个");
        let temp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(temp.as_file(), &profiles)?;
        temp.as_file().sync_all()?;
        temp.persist(dir.join(FILENAME))
            .context("无法保存 MCP 配置索引")?;
        Ok(())
    })();
    let unused = match committed {
        Ok(()) => {
            // A volume that cannot confirm the rename may still recover the prior
            // index after a crash. Keep its old Keychain entries in that case.
            if File::open(dir).and_then(|file| file.sync_all()).is_err() {
                retired.clear();
            }
            retired
        }
        Err(_) => staged,
    };
    for account in unused {
        vault.remove(&account);
    }
    committed?;
    Ok(metadata(&profiles))
}

/// Resolve only for an explicit native connection. The returned value can contain credentials.
pub fn resolve(dir: &Path, name: &str) -> Result<Value> {
    resolve_checked(dir, name, None)
}

pub fn resolve_checked(dir: &Path, name: &str, expected: Option<&str>) -> Result<Value> {
    resolve_with(dir, name, expected, &Keychain)
}

fn resolve_with(
    dir: &Path,
    name: &str,
    expected: Option<&str>,
    vault: &dyn Vault,
) -> Result<Value> {
    let lock = lock_file(dir)?;
    lock.lock_shared()?;
    let profile = read(dir)?
        .remove(name)
        .context("未找到所选的行情 MCP 服务")?;
    ensure!(
        expected.is_none_or(|rev| rev == profile.revision),
        "所选行情 MCP 配置已更新，请重新选择并保存行情连接"
    );
    let definition = match profile.storage {
        Storage::Definition(definition) => definition,
        Storage::Keychain(account) => serde_json::from_slice(&vault.get(&account)?)
            .map_err(|_| anyhow::anyhow!("钥匙串中的 MCP 配置无效"))?,
    };
    ensure!(
        definition.transport() == profile.transport,
        "行情 MCP 传输配置不一致"
    );
    definition.resolve()
}
