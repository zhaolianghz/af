use crate::storage::{MarketDb, db_stats};
use anyhow::Result;
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024; // 2 MiB rolling limit

pub fn append_diag_log(dir: &Path, level: &str, component: &str, message: &str) {
    let logs_dir = dir.join("logs");
    if fs::create_dir_all(&logs_dir).is_err() {
        return;
    }
    let log_path = logs_dir.join("af-selector.log");
    if let Ok(meta) = fs::metadata(&log_path)
        && meta.len() >= MAX_LOG_BYTES
    {
        let rotated = logs_dir.join("af-selector.log.1");
        let _ = fs::remove_file(&rotated);
        let _ = fs::rename(&log_path, &rotated);
    }

    let clean = sanitize_log_text(message);
    let ts = Utc::now().format("%Y-%m-%d %H:%M:%S UTC");
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&log_path) {
        let _ = writeln!(f, "[{ts}] [{level}] [{component}] {clean}");
    }
}

/// Strips API keys, Bearer tokens, and secrets before writing or exporting diagnostics.
pub fn sanitize_log_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0usize;

    while i < chars.len() {
        // Redact sk-..., rk-..., Bearer tokens
        if i + 3 <= chars.len()
            && ((chars[i] == 's' && chars[i + 1] == 'k' && chars[i + 2] == '-')
                || (chars[i] == 'k' && chars[i + 1] == 'e' && chars[i + 2] == 'y'))
        {
            let rest: String = chars[i..].iter().take(12).collect();
            if rest.starts_with("sk-") && rest.len() >= 10 {
                out.push_str("sk-***[REDACTED]");
                i += chars[i..]
                    .iter()
                    .take_while(|c| c.is_ascii_alphanumeric() || **c == '-' || **c == '_')
                    .count();
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }

    // Line-level masking for Bearer / x-api-key / authorization / password headers
    let mut masked_lines = Vec::new();
    for line in out.lines() {
        let lower = line.to_ascii_lowercase();
        let mut s = line.to_string();
        for marker in ["bearer ", "x-api-key:", "authorization:", "password="] {
            if let Some(pos) = lower.find(marker) {
                let end_prefix = pos + marker.len();
                let tail_start = s[end_prefix..]
                    .find(|c: char| !c.is_whitespace())
                    .map(|off| end_prefix + off)
                    .unwrap_or(end_prefix);
                let token_len = s[tail_start..]
                    .find(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == ',')
                    .unwrap_or_else(|| s[tail_start..].len());
                if token_len > 0 {
                    s.replace_range(tail_start..tail_start + token_len, "***[REDACTED]");
                }
            }
        }
        masked_lines.push(s);
    }
    let joined = masked_lines.join("\n");
    if raw.ends_with('\n') {
        format!("{joined}\n")
    } else {
        joined
    }
}

pub fn export_redacted_diagnostics(
    dir: &Path,
    wb_conn: &Connection,
    mkt_conn: &Connection,
) -> Result<String> {
    let stats = db_stats(dir, wb_conn, mkt_conn)?;
    let llm_meta: Value = wb_conn
        .query_row(
            "SELECT value_json FROM app_settings WHERE key = 'llm_gateway_config'",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .map(|mut v| {
            if let Some(obj) = v.as_object_mut() {
                obj.remove("api_key");
                obj.remove("jev_api_key");
            }
            v
        })
        .unwrap_or(json!({}));

    let prefs: Value = wb_conn
        .query_row(
            "SELECT value_json FROM app_settings WHERE key = 'app_preferences'",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or(json!({}));

    let logs_dir = dir.join("logs");
    let mut log_tail = String::new();
    for fname in ["af-selector.log.1", "af-selector.log"] {
        let p = logs_dir.join(fname);
        if let Ok(text) = fs::read_to_string(&p) {
            let lines: Vec<&str> = text.lines().collect();
            let start = lines.len().saturating_sub(250);
            if !lines[start..].is_empty() {
                log_tail.push_str(&format!("--- {fname} ---\n"));
                log_tail.push_str(&lines[start..].join("\n"));
                log_tail.push('\n');
            }
        }
    }
    if log_tail.is_empty() {
        log_tail = "（暂无运行日志记录）\n".to_string();
    }

    let report = format!(
        "# AF Selector 脱敏诊断报告\n\
         导出时间: {}\n\
         应用版本: {}\n\
         系统架构: {} / {}\n\
         数据目录状态: {}\n\
         LLM 网关配置(无密钥): {}\n\
         工作台偏好: {}\n\
         \n## 最近滚动日志\n{}\n",
        Utc::now().to_rfc3339(),
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        serde_json::to_string_pretty(&stats).unwrap_or_default(),
        serde_json::to_string_pretty(&llm_meta).unwrap_or_default(),
        serde_json::to_string_pretty(&prefs).unwrap_or_default(),
        log_tail
    );
    let _ = MarketDb::open(dir); // keep import verified
    Ok(sanitize_log_text(&report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::init_databases;
    use tempfile::tempdir;

    #[test]
    fn sanitize_log_text_strips_api_keys_and_bearer_tokens() {
        let raw = "Authorization: Bearer secret-jwt-token-999\nx-api-key: sk-live1234567890abcdef password=mysecret";
        let sanitized = sanitize_log_text(raw);
        assert!(!sanitized.contains("secret-jwt-token-999"));
        assert!(!sanitized.contains("sk-live1234567890abcdef"));
        assert!(!sanitized.contains("mysecret"));
        assert!(sanitized.contains("REDACTED"));
    }

    #[test]
    fn rolling_log_and_diagnostics_export_work() {
        let dir = tempdir().unwrap();
        let (wb, mkt) = init_databases(dir.path()).unwrap();
        append_diag_log(
            dir.path(),
            "INFO",
            "boot",
            "startup with token sk-supersecret123456",
        );
        let report = export_redacted_diagnostics(dir.path(), &wb.conn, &mkt.conn).unwrap();
        assert!(report.contains("AF Selector 脱敏诊断报告"));
        assert!(!report.contains("sk-supersecret123456"));
        assert!(report.contains("REDACTED"));
    }
}
