use super::{MarketData, Source, ThsBar, insert};
use crate::mcp_client::{Session, with_session};
use crate::model::{Bar, Date, Kind, McpAuth, shanghai};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, FixedOffset, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

mod universe;

const CALENDAR: &str = "get_a_share_calendar_trading_days";
const BATCH: &str = "get_a_share_prices_historical_batch";
const SINGLE: &str = "get_a_share_prices_historical";
const SNAPSHOT: &str = "get_a_share_prices_snapshot";
const BATCH_SIZE: usize = 10;

pub(super) fn advertised<'a>(catalog: &'a Value, name: &str) -> Result<&'a Value> {
    catalog["tools"]
        .as_array()
        .context("行情 MCP 缺少工具目录")?
        .iter()
        .find(|tool| tool["name"].as_str() == Some(name))
        .with_context(|| format!("行情 MCP 未提供 {name}"))
}

// Verify the published argument names, primitive types and choices against this connection.
// Other schema constraints are enforced by the server when it receives tools/call.
fn accepts(schema: &Value, value: &Value) -> bool {
    let is_type = |kind: &str| match kind {
        "string" => value.is_string(),
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        "null" => value.is_null(),
        _ => false,
    };
    if let Some(allowed) = schema.as_bool() {
        return allowed;
    }
    schema.is_object()
        && schema.get("type").is_none_or(|t| match t {
            Value::String(kind) => is_type(kind),
            Value::Array(kinds) => kinds.iter().filter_map(Value::as_str).any(is_type),
            _ => false,
        })
        && schema.get("const").is_none_or(|v| v == value)
        && schema
            .get("enum")
            .is_none_or(|vs| vs.as_array().is_some_and(|vs| vs.contains(value)))
        && schema.get("anyOf").is_none_or(|vs| {
            vs.as_array()
                .is_some_and(|options| options.iter().any(|s| accepts(s, value)))
        })
        && schema.get("oneOf").is_none_or(|vs| {
            vs.as_array().is_some_and(|options| {
                options.iter().filter(|s| accepts(s, value)).take(2).count() == 1
            })
        })
        && schema.get("allOf").is_none_or(|vs| {
            vs.as_array()
                .is_some_and(|vs| vs.iter().all(|s| accepts(s, value)))
        })
}

pub(super) fn check_arguments(catalog: &Value, name: &str, args: &Value) -> Result<()> {
    let tool = advertised(catalog, name)?;
    let schema = &tool["inputSchema"];
    let args = args.as_object().context("MCP 工具参数需要 JSON 对象")?;
    ensure!(schema["type"] == "object", "{name} 的入参结构已变更");
    if let Some(required) = schema.get("required") {
        for key in required.as_array().context("MCP 必填参数列表格式无效")? {
            let key = key.as_str().context("MCP 必填参数名称无效")?;
            ensure!(args.contains_key(key), "{name} 需要额外的参数 {key}");
        }
    }
    for (key, value) in args {
        let property = schema["properties"]
            .get(key)
            .with_context(|| format!("{name} 未声明参数 {key}"))?;
        ensure!(
            accepts(property, value),
            "{name} 的 {key} 不支持所需类型或取值"
        );
    }
    Ok(())
}

pub(super) fn provider_payload(tool: &str, mut result: Value) -> Result<Value> {
    if result["isError"] == true {
        // The transport redacts reflected credentials before returning tool content.
        let detail = result["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|item| item["type"] == "text")
            .filter_map(|item| item["text"].as_str())
            .find_map(|s| {
                let text: String = s
                    .trim()
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(200)
                    .collect();
                (!text.is_empty()).then_some(text)
            });
        if let Some(detail) = detail {
            bail!("行情 MCP 工具 {tool} 执行失败：{detail}");
        }
        bail!("行情 MCP 工具 {tool} 执行失败");
    }
    let mut payload =
        if let Some(structured) = result.get_mut("structuredContent").filter(|v| !v.is_null()) {
            structured.take()
        } else {
            let content = result["content"]
                .as_array()
                .context("MCP 工具缺少行情内容")?;
            let mut documents = content
                .iter()
                .filter(|item| item["type"] == "text")
                .filter_map(|item| item["text"].as_str())
                .filter_map(|text| serde_json::from_str::<Value>(text).ok())
                .filter(|v| v.is_object());
            let payload = documents.next().context("MCP 工具未返回行情 JSON 对象")?;
            ensure!(documents.next().is_none(), "MCP 工具返回多个行情 JSON 对象");
            payload
        };
    // Some MCP SDKs wrap a tool's return value under result in structuredContent.
    if payload.get("code").is_none()
        && let Some(inner) = payload.get_mut("result")
    {
        payload = inner.take();
    }
    if let Some(s) = payload.as_str() {
        payload = serde_json::from_str(s).context("MCP 行情内容不是有效的 JSON")?;
    }
    if let Some(code) = payload.get("code") {
        let code = code.as_i64().context("同花顺行情业务状态码无效")?;
        ensure!(
            code == 0,
            "同花顺行情业务错误 {code}，请检查权限、额度和参数"
        );
        payload = payload
            .get_mut("data")
            .context("同花顺响应缺少 data")?
            .take();
    }
    ensure!(payload.is_object(), "行情工具 {tool} 缺少有效数据");
    Ok(payload)
}

fn history_args(tool: &str, symbols: &[String], adjust: &str, start: i64, end: i64) -> Value {
    let key = if tool == BATCH { "thscodes" } else { "thscode" };
    json!({(key):symbols.join(","), "start":start, "end":end, "interval":"1d", "adjust":adjust})
}

fn shanghai_time(ms: i64) -> Result<DateTime<FixedOffset>> {
    ensure!(ms >= 0, "行情时间戳无效");
    Ok(DateTime::<Utc>::from_timestamp_millis(ms)
        .context("行情毫秒时间戳无效")?
        .with_timezone(&shanghai()))
}

fn market_items(value: &mut Value) -> Result<Vec<Value>> {
    match value.get_mut("item").map(Value::take) {
        Some(Value::Array(items)) => Ok(items),
        _ => bail!("行情响应缺少 item 数组"),
    }
}

fn trading_days(mut payload: Value, as_of: Date) -> Result<Vec<Date>> {
    let mut days = Vec::new();
    for item in market_items(&mut payload)? {
        let date = item
            .get("date")
            .map(|date| {
                Date::parse_from_str(date.as_str().context("交易日格式无效")?, "%Y%m%d")
                    .context("交易日需要 yyyyMMdd 格式")
            })
            .transpose()?;
        let stamp_date = item
            .get("date_ms")
            .map(|stamp| {
                Ok::<_, anyhow::Error>(
                    shanghai_time(stamp.as_i64().context("交易日毫秒时间戳无效")?)?.date_naive(),
                )
            })
            .transpose()?;
        if let (Some(readable), Some(stamp)) = (date, stamp_date) {
            ensure!(readable == stamp, "交易日期与上海时区时间戳不符");
        }
        let date = date.or(stamp_date).context("交易日缺少日期")?;
        if date <= as_of {
            days.push(date);
        }
    }
    days.sort_unstable();
    ensure!(!days.is_empty(), "等待行情：截至 {as_of} 的交易日历为空");
    ensure!(
        !days.windows(2).any(|pair| pair[0] == pair[1]),
        "交易日历含重复日期"
    );
    Ok(days)
}

fn check_symbol(row: &Value, symbol: &str) -> Result<()> {
    if let Some(code) = row.get("thscode") {
        ensure!(code == symbol, "行情记录代码与请求的 {symbol} 不符");
    }
    if let Some(code) = row.get("ticker") {
        ensure!(
            code.as_str() == symbol.split_once('.').map(|(ticker, _)| ticker),
            "行情记录 ticker 与 {symbol} 不符"
        );
    }
    Ok(())
}

fn optional_number(row: &Value, field: &str) -> Result<Option<f64>> {
    row.get(field)
        .filter(|v| !v.is_null())
        .map(|v| {
            v.as_f64()
                .filter(|n| n.is_finite())
                .with_context(|| format!("行情字段 {field} 需要有限数值"))
        })
        .transpose()
}

fn append_history(
    data: &mut MarketData,
    symbol: &str,
    rows: Vec<Value>,
    start: Date,
    end: Date,
) -> Result<()> {
    ensure!(
        !rows.is_empty(),
        "等待行情：{symbol} 缺少 {start} 至 {end} 的日线"
    );
    for raw in rows {
        check_symbol(&raw, symbol)?;
        let row = ThsBar::deserialize(&raw).with_context(|| format!("{symbol} 日线字段无效"))?;
        let date = shanghai_time(row.date_ms)?.date_naive();
        let open = optional_number(&raw, "open_price")?;
        let low = optional_number(&raw, "low_price")?;
        ensure!(
            open.is_none_or(|o| o > 0. && o <= row.high_price)
                && low
                    .is_none_or(|l| l > 0. && l <= row.close_price && open.is_none_or(|o| l <= o)),
            "{symbol} {date} 的开盘或最低价无效"
        );
        ensure!(
            optional_number(&raw, "turnover")?.is_none_or(|v| v >= 0.),
            "{symbol} {date} 的成交额无效"
        );
        let bar = Bar {
            close: row.close_price,
            high: row.high_price,
            volume: row.volume,
        };
        insert(&mut data.series, symbol, date, bar, start, end)?;
        data.mcp_rows
            .entry(symbol.into())
            .or_default()
            .insert(date, raw);
    }
    Ok(())
}

fn collect_history(
    data: &mut MarketData,
    mut payload: Value,
    tool: &str,
    symbols: &[String],
    adjust: &str,
    start: Date,
    end: Date,
) -> Result<()> {
    // Single-code history omits the request settings in its documented response.
    if tool == BATCH || payload.get("interval").is_some() {
        ensure!(
            payload["interval"] == "1d",
            "行情源返回的 K 线周期与日线不符"
        );
    }
    if tool == BATCH || payload.get("adjust").is_some() {
        ensure!(
            payload["adjust"] == adjust,
            "行情源返回的复权口径与 {adjust} 不符"
        );
    }
    if tool == SINGLE {
        let symbol = &symbols[0];
        check_symbol(&payload, symbol)?;
        return append_history(data, symbol, market_items(&mut payload)?, start, end);
    }
    let mut remaining: std::collections::BTreeSet<_> = symbols.iter().map(String::as_str).collect();
    for mut group in market_items(&mut payload)? {
        let rows = market_items(&mut group)?;
        let symbol = group["thscode"].as_str().context("批量日线缺少股票代码")?;
        ensure!(
            remaining.remove(symbol),
            "日线返回了未请求或重复的代码 {symbol}"
        );
        append_history(data, symbol, rows, start, end)?;
    }
    if let Some(symbol) = remaining.first() {
        bail!("等待行情：{symbol} 缺少 {start} 至 {end} 的日线");
    }
    Ok(())
}

fn snapshot_rows(mut payload: Value, symbols: &[String]) -> Result<Vec<Value>> {
    let stamp = payload
        .get("timestamp")
        .filter(|v| !v.is_null())
        .map(|v| shanghai_time(v.as_i64().context("行情快照的毫秒时间戳无效")?))
        .transpose()?
        .map(|ts| ts.to_rfc3339_opts(SecondsFormat::AutoSi, false));
    let mut rows = BTreeMap::new();
    for raw in market_items(&mut payload)? {
        let symbol = raw["thscode"]
            .as_str()
            .context("行情快照缺少完整股票代码")?;
        ensure!(
            symbols.iter().any(|s| s == symbol),
            "快照返回了未请求的代码 {symbol}"
        );
        check_symbol(&raw, symbol)?;
        let price = optional_number(&raw, "last_price")?
            .filter(|p| *p > 0.)
            .with_context(|| format!("等待行情：{symbol} 缺少有效最新价"))?;
        let mut row = json!({"symbol":symbol, "price":price});
        if let Some(ts) = &stamp {
            row["as_of"] = json!(ts);
        }
        if let Some(name) = raw["name"].as_str().filter(|s| !s.trim().is_empty()) {
            row["name"] = json!(name);
        }
        for field in [
            "price_change",
            "price_change_ratio_pct",
            "open_price",
            "high_price",
            "low_price",
            "prev_price",
            "volume",
            "turnover",
        ] {
            if let Some(n) = optional_number(&raw, field)? {
                ensure!(
                    matches!(field, "price_change" | "price_change_ratio_pct") || n >= 0.,
                    "{symbol} 的快照字段 {field} 无效"
                );
                row[field] = raw[field].clone();
            }
        }
        ensure!(
            rows.insert(symbol.to_owned(), row).is_none(),
            "快照重复返回 {symbol}"
        );
    }
    symbols
        .iter()
        .map(|s| {
            rows.remove(s)
                .with_context(|| format!("等待行情：缺少 {s} 的行情快照"))
        })
        .collect()
}

impl Source<'_> {
    pub(super) fn with_market_session<T>(
        &self,
        action: impl FnOnce(&mut Session<'_>) -> Result<T>,
    ) -> Result<T> {
        self.require_market_key()?;
        self.mcp_session(action)
    }

    fn mcp_session<T>(&self, action: impl FnOnce(&mut Session<'_>) -> Result<T>) -> Result<T> {
        let started = Instant::now();
        self.screen_session(
            &|| {
                ensure!(
                    started.elapsed() < Duration::from_secs(180),
                    "MCP 行情任务超时"
                );
                Ok(())
            },
            action,
        )
    }

    pub(super) fn screen_session<T>(
        &self,
        poll: &dyn Fn() -> Result<()>,
        action: impl FnOnce(&mut Session<'_>) -> Result<T>,
    ) -> Result<T> {
        if let Some(profile) = &self.profile {
            return with_session(profile, false, poll, action);
        }
        let url = self.cfg.mcp_url().context("请选择 MCP 行情源")?;
        self.mcp_session_at(url, poll, action)
    }

    fn mcp_session_at<T>(
        &self,
        url: &str,
        poll: &dyn Fn() -> Result<()>,
        action: impl FnOnce(&mut Session<'_>) -> Result<T>,
    ) -> Result<T> {
        let mut config = json!({"transport":"http", "url":url, "headers":{}});
        if let Some(key) = &self.key {
            if self.cfg.kind == Kind::Mcp && self.cfg.mcp_auth == McpAuth::Bearer {
                config["headers"]["Authorization"] = json!(format!("Bearer {key}"));
            } else {
                config["headers"]["X-api-key"] = json!(key);
            }
        }
        with_session(&config, false, poll, action)
    }

    pub fn mcp_catalog(&self) -> Result<Value> {
        let mut catalog = self.mcp_session(|s| s.discover())?;
        let sample = [self
            .cfg
            .symbols
            .first()
            .cloned()
            .unwrap_or_else(|| "000001.SZ".to_owned())];
        let history = [BATCH, SINGLE].iter().any(|tool| {
            check_arguments(
                &catalog,
                tool,
                &history_args(tool, &sample, &self.cfg.adjust, 0, 0),
            )
            .is_ok()
        });
        let local = (self.cfg.kind == Kind::TdxMcp)
            .then(|| super::tdx_mcp::panel_tools(&catalog, &self.cfg.adjust));
        let universe = check_arguments(&catalog, SNAPSHOT, &json!({"limit":100,"offset":0}))
            .is_ok()
            || (local.is_some() && super::tdx_mcp::has_universe_tools(&catalog));
        let question = advertised(&catalog, "tdx_wenda_quotes").is_ok();
        catalog["capabilities"] = json!({"universe":universe,"question":question,
            "calendar":check_arguments(&catalog, CALENDAR, &json!({})).is_ok() || local.as_ref().is_some_and(|p| p.calendar),
            "history":history || local.as_ref().is_some_and(|p| p.history),
            "snapshot":check_arguments(&catalog, SNAPSHOT, &json!({"thscodes":sample.join(",")})).is_ok() || local.as_ref().is_some_and(|p| p.snapshot),
        });
        Ok(catalog)
    }

    pub fn mcp_call(&self, tool: &str, arguments: &Value) -> Result<Value> {
        ensure!(arguments.is_object(), "MCP 工具参数需要 JSON 对象");
        self.with_market_session(|session| {
            advertised(&session.discover()?, tool)?;
            session.invoke(tool, arguments)
        })
    }

    pub fn mcp_snapshot(&self) -> Result<Value> {
        self.with_market_session(|session| {
            let catalog = session.discover()?;
            ensure!(!self.cfg.symbols.is_empty(), "请填写快照股票池");
            if self.cfg.kind == Kind::TdxMcp
                && super::tdx_mcp::fixed_pool_tools(&catalog, &self.cfg.adjust)?.snapshot
            {
                return super::tdx_mcp::local_snapshot(session, &catalog, &self.cfg.symbols);
            }
            let mut snapshots = Vec::new();
            for symbols in self.cfg.symbols.chunks(BATCH_SIZE) {
                let args = json!({"thscodes": symbols.join(",")});
                check_arguments(&catalog, SNAPSHOT, &args)?;
                let payload = provider_payload(SNAPSHOT, session.invoke(SNAPSHOT, &args)?)?;
                snapshots.extend(snapshot_rows(payload, symbols)?);
            }
            Ok(json!({"tool":SNAPSHOT, "snapshots":snapshots}))
        })
    }

    pub(super) fn mcp_calendar(&self, as_of: Date) -> Result<Vec<Date>> {
        Ok(self.mcp_calendar_with_tool(as_of)?.0)
    }

    pub(crate) fn mcp_calendar_with_tool(&self, as_of: Date) -> Result<(Vec<Date>, &'static str)> {
        self.with_market_session(|session| {
            let catalog = session.discover()?;
            if self.cfg.kind == Kind::TdxMcp
                && super::tdx_mcp::fixed_pool_tools(&catalog, &self.cfg.adjust)?.calendar
            {
                let days = super::tdx_mcp::local_calendar(session, &catalog, as_of)?;
                return Ok((days, super::tdx_mcp::CALENDAR));
            }
            let args = json!({});
            check_arguments(&catalog, CALENDAR, &args)?;
            let days = trading_days(
                provider_payload(CALENDAR, session.invoke(CALENDAR, &args)?)?,
                as_of,
            )?;
            Ok((days, CALENDAR))
        })
    }

    pub(super) fn mcp_bars(&self, start: Date, end: Date) -> Result<MarketData> {
        ensure!(start <= end, "日线开始日应早于或等于结束日");
        let from = start
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_local_timezone(shanghai())
            .single()
            .context("日线起始时间无效")?
            .timestamp_millis();
        let to = end
            .and_hms_milli_opt(23, 59, 59, 999)
            .unwrap()
            .and_local_timezone(shanghai())
            .single()
            .context("日线结束时间无效")?
            .timestamp_millis();
        ensure!(from >= 0, "历史行情需要非负毫秒时间戳");
        self.with_market_session(|session| {
            let catalog = session.discover()?;
            let symbols = &self.cfg.symbols;
            if self.cfg.kind == Kind::TdxMcp
                && super::tdx_mcp::fixed_pool_tools(&catalog, &self.cfg.adjust)?.history
            {
                return super::tdx_mcp::local_bars(
                    session,
                    &catalog,
                    symbols,
                    &self.cfg.adjust,
                    start,
                    end,
                );
            }
            let first = symbols.first().context("请填写日线股票池")?;
            let args =
                |tool, batch: &[String]| history_args(tool, batch, &self.cfg.adjust, from, to);
            let first_batch = &symbols[..symbols.len().min(BATCH_SIZE)];
            let (tool, size) = match check_arguments(&catalog, BATCH, &args(BATCH, first_batch)) {
                Ok(()) => (BATCH, BATCH_SIZE),
                Err(batch_error) => {
                    check_arguments(&catalog, SINGLE, &args(SINGLE, std::slice::from_ref(first)))
                        .with_context(|| {
                        format!("无可用批量日线工具（{batch_error}），逐股日线也不可用")
                    })?;
                    (SINGLE, 1)
                }
            };
            let mut data = MarketData {
                mcp_history_tool: Some(tool),
                ..Default::default()
            };
            for batch in symbols.chunks(size) {
                let args = args(tool, batch);
                check_arguments(&catalog, tool, &args)?;
                let payload = provider_payload(tool, session.invoke(tool, &args)?)?;
                collect_history(
                    &mut data,
                    payload,
                    tool,
                    batch,
                    &self.cfg.adjust,
                    start,
                    end,
                )?;
            }
            Ok(data)
        })
    }
}

#[cfg(test)]
mod tests;
