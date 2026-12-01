use super::{Record, Records, insert_project, save_dataset, save_pool, select_project};
use crate::{
    lab,
    model::{Config, Kind, recent_sessions, shanghai},
    source::Source,
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use rusqlite::TransactionBehavior;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;

/// Capture remote data before opening a write transaction. The assistant and
/// workflow runner only consume the resulting immutable, local dataset.
pub(crate) fn capture_mcp_study(
    dir: &Path,
    cfg: &Config,
    src: &Source<'_>,
    now: DateTime<Utc>,
) -> Result<Value> {
    ensure!(cfg.kind.is_mcp(), "请选择 MCP 行情源");
    let (calendar, calendar_tool) =
        src.mcp_calendar_with_tool(now.with_timezone(&shanghai()).date_naive())?;
    let days = recent_sessions(&calendar, now, cfg.time, 60)?;
    let first = days[0];
    let last = *days.last().context("缺少已到期交易日")?;
    let mut market = src.bars(first, last)?;
    let tool = market.mcp_history_tool.context("缺少历史日线工具来源")?;
    let mut records = Records {
        symbols: cfg.symbols.clone(),
        days: days.iter().map(ToString::to_string).collect(),
        ..Records::default()
    };
    let mut digest = Sha256::new();
    digest.update(serde_json::to_vec(&(
        src.cache_id(),
        &cfg.symbols,
        &days,
        tool,
    ))?);
    for (symbol, bars) in market.series {
        let mut original = market
            .mcp_rows
            .remove(&symbol)
            .context("日线缺少 MCP 原始记录")?;
        for (day, bar) in bars {
            ensure!(
                days.binary_search(&day).is_ok(),
                "{symbol} 的日线 {day} 不在服务返回的交易日历内"
            );
            let raw = original.remove(&day).context("日线缺少 MCP 原始字段")?;
            let optional_price = |field: &str, min: f64, max: f64| -> Result<Option<f64>> {
                if raw[field].is_null() {
                    return Ok(None);
                }
                let price = raw[field]
                    .as_f64()
                    .filter(|p| p.is_finite() && *p > 0. && (min..=max).contains(p))
                    .with_context(|| format!("{symbol} {day} 的 {field} 超出日线价格范围"))?;
                Ok(Some(price))
            };
            let low = optional_price("low_price", 0., bar.close)?;
            let open = optional_price("open_price", low.unwrap_or(0.), bar.high)?;
            digest.update(serde_json::to_vec(&(&symbol, day, &raw))?);
            records.rows.insert(
                (symbol.clone(), day.to_string()),
                Record {
                    suspended: false,
                    open,
                    high: Some(bar.high),
                    low,
                    close: Some(bar.close),
                    volume: Some(bar.volume),
                    line: None,
                    raw,
                },
            );
        }
    }
    ensure!(!records.rows.is_empty(), "该区间没有可保存的 MCP 历史日线");
    let provider = match cfg.kind {
        Kind::HithinkMcp => "同花顺 MCP",
        Kind::TdxMcp => "通达信 MCP",
        _ => "自定义 MCP",
    };
    let name = format!("{provider} · {last}");
    let mut meta = json!({
        "name":format!("{provider} 日线"), "source":cfg.kind, "endpoint":cfg.mcp_url(),
        "calendar":"mcp", "calendar_tool":calendar_tool, "history_tool":tool,
        "adjust":cfg.adjust, "input_price_unit":"yuan", "input_volume_unit":"shares",
        "ohlc":records.rows.values().all(|r| r.open.is_some() && r.low.is_some()),
        "digest":format!("{:x}", digest.finalize()),
    });
    if !cfg.mcp_profile.is_empty() {
        meta["mcp_profile"] = json!(cfg.mcp_profile);
    }
    let mut db = lab::open(dir)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let dataset = save_dataset(&tx, None, meta, &records)?;
    let pool = save_pool(&tx, None, &format!("{provider} 股票池"), &records.symbols)?;
    let strategy = tx.query_row(
        "SELECT sample_strategy FROM data_workspace WHERE id=1",
        [],
        |r| r.get(0),
    )?;
    let project_id = insert_project(&tx, &name, &dataset, &pool, strategy)?;
    let project = select_project(&tx, project_id)?;
    tx.commit()?;
    Ok(json!({"project":project,"dataset":dataset,"pool":pool}))
}
