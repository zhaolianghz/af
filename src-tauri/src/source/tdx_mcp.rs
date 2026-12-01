use super::{
    Source,
    hithink_mcp::{advertised, check_arguments, provider_payload},
};
use crate::{
    ai_pick::{Row, Universe},
    mcp_client::Session,
    model::{Date, shanghai},
};
use anyhow::{Context, Result, bail, ensure};
use chrono::{Days, NaiveDateTime, NaiveTime, Utc};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

mod panel;
pub(super) use panel::{fixed_pool_tools, local_bars, local_calendar, local_snapshot, panel_tools};

// Documented by adambbhe/TDX-local-MCP in INTERFACE.md and tdx_local_mcp/server.py.
const STOCK_LIST: &str = "tdx_stock_list";
pub(super) const CALENDAR: &str = "tdx_trading_calendar";
const KLINE: &str = "tdx_kline";
const STOCK_INFO: &str = "tdx_stock_info";
const SNAPSHOT: &str = "tdx_snapshot";
const WENDA: &str = "tdx_wenda_quotes";
const BATCH: usize = 100;
const QUOTE_FIELDS: &[&str] = &[
    "Open",
    "High",
    "Low",
    "Close",
    "Volume",
    "Amount",
    "ForwardFactor",
];

fn calendar_args(start: Date, end: Date) -> Value {
    json!({"market":"SH","start_time":start.format("%Y%m%d").to_string(),
        "end_time":end.format("%Y%m%d").to_string()})
}

fn bars_args(codes: &[&str], start: Date, end: Date, dividend: &str) -> Value {
    json!({"stock_list":codes, "period":"1d", "count":-1,
        "start_time":start.format("%Y%m%d").to_string(), "end_time":end.format("%Y%m%d").to_string(),
        "dividend_type":dividend, "field_list":QUOTE_FIELDS, "fill_data":false})
}

pub(super) fn has_universe_tools(catalog: &Value) -> bool {
    let panel = panel_tools(catalog, "none");
    panel.history
        && panel.calendar
        && check_arguments(catalog, STOCK_LIST, &json!({"market":0})).is_ok()
}

fn local_call(
    session: &mut Session<'_>,
    catalog: &Value,
    tool: &str,
    args: Value,
) -> Result<Value> {
    check_arguments(catalog, tool, &args)?;
    let mut envelope = provider_payload(tool, session.invoke(tool, &args)?)?;
    if envelope["success"] == false {
        let detail: String = envelope["error"]
            .as_str()
            .unwrap_or("终端调用失败")
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control())
            .take(180)
            .collect();
        bail!("通达信 {tool} 执行失败：{detail}");
    }
    ensure!(
        envelope["success"] == true,
        "通达信 {tool} 缺少业务成功状态"
    );
    let payload = envelope
        .get_mut("data")
        .context("通达信工具缺少 data")?
        .take();
    ensure!(!payload.is_null(), "通达信 {tool} 返回空数据");
    if let Some(code) = payload.get("ErrorId") {
        ensure!(
            code == "0" || code.as_i64() == Some(0),
            "通达信终端的 {tool} 返回业务错误"
        );
    }
    Ok(payload)
}

fn date(value: &Value) -> Result<Date> {
    let text = match value {
        Value::String(s) => s.clone(),
        Value::Number(n) if n.is_u64() => n.to_string(),
        _ => bail!("通达信返回了无效的交易日"),
    };
    Date::parse_from_str(&text, "%Y%m%d")
        .or_else(|_| text.parse())
        // The bridge retains hours and minutes if its pandas index has a nonzero time.
        .or_else(|_| NaiveDateTime::parse_from_str(&text, "%Y-%m-%d %H:%M").map(|v| v.date()))
        .context("通达信交易日格式无效")
}

fn trading_days(payload: &Value, start: Date, end: Date) -> Result<Vec<Date>> {
    let mut days = BTreeSet::new();
    for raw in payload.as_array().context("通达信交易日历缺少日期数组")? {
        let day = date(raw)?;
        ensure!(
            (start..=end).contains(&day),
            "通达信交易日历超出请求日期范围"
        );
        ensure!(days.insert(day), "通达信交易日历重复返回 {day}");
    }
    ensure!(!days.is_empty(), "通达信未提供 {start} 至 {end} 的交易日");
    Ok(days.into_iter().collect())
}

// Stock lists from some terminal releases include other instrument classes.
fn is_a_share(code: &str, market: &str) -> bool {
    match market {
        "SH" => ["600", "601", "603", "605", "688", "689"]
            .iter()
            .any(|p| code.starts_with(p)),
        "SZ" => ("000001"..="004999").contains(&code) || code.starts_with("30"),
        // BSE switched its remaining listings to 920 on 2025-10-09. The
        // terminal's wider Beijing catalogue can also contain NEEQ securities.
        "BJ" => code.starts_with("920"),
        _ => false,
    }
}

type Directory = BTreeMap<String, Option<String>>;

fn stock_name(record: &Value, symbol: &str) -> Option<String> {
    let name = record.get("Name")?.as_str()?.trim();
    (!matches!(name, "" | "-" | "--") && name != symbol && Some(name) != symbol.split('.').next())
        .then(|| name.to_owned())
}

fn check_identity(record: &Value, symbol: &str) -> Result<()> {
    if let Some(code) = record.get("Code") {
        ensure!(
            code.as_str()
                .is_some_and(|c| c == symbol || Some(c) == symbol.split('.').next()),
            "通达信返回了与 {symbol} 不同的股票"
        );
    }
    Ok(())
}

fn add_directory(entries: &mut Directory, list: &Value, beijing_only: bool) -> Result<()> {
    for item in list.as_array().context("通达信证券目录缺少代码数组")? {
        let symbol = item
            .as_str()
            .or_else(|| item["Code"].as_str())
            .context("通达信证券目录缺少代码")?;
        let (code, market) = symbol.split_once('.').context("通达信证券代码缺少交易所")?;
        ensure!(
            code.len() == 6 && code.bytes().all(|c| c.is_ascii_digit()) && !market.is_empty(),
            "通达信证券代码无效"
        );
        if !is_a_share(code, market) {
            continue;
        }
        ensure!(
            !beijing_only || market == "BJ",
            "通达信北京市场目录包含其他市场的股票"
        );
        let name = stock_name(item, symbol);
        ensure!(
            entries.insert(symbol.to_owned(), name).is_none(),
            "通达信证券目录重复返回 {symbol}"
        );
    }
    Ok(())
}

fn local_directory(session: &mut Session<'_>, catalog: &Value) -> Result<Directory> {
    let mut directory = Directory::new();
    add_directory(
        &mut directory,
        &local_call(session, catalog, STOCK_LIST, json!({"market":0}))?,
        false,
    )?;
    // Older local bridges expose Beijing separately. Newer TQ versions return the
    // complete A-share category for the default market, including Beijing.
    if !directory.keys().any(|symbol| symbol.ends_with(".BJ")) {
        add_directory(
            &mut directory,
            &local_call(session, catalog, STOCK_LIST, json!({"market":3}))?,
            true,
        )?;
    }
    for market in [".SH", ".SZ", ".BJ"] {
        ensure!(
            directory.keys().any(|symbol| symbol.ends_with(market)),
            "通达信代码目录缺少 {market} 股票，无法核实沪深北全 A 股范围"
        );
    }
    Ok(directory)
}

fn number(row: &Value, key: &str) -> Result<Option<f64>> {
    let Some(value) = row.get(key).filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    if value
        .as_str()
        .is_some_and(|s| matches!(s.trim(), "" | "-" | "--"))
    {
        return Ok(None);
    }
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite() && *n >= 0.)
        .map(Some)
        .with_context(|| format!("通达信行情字段 {key} 数值无效"))
}

fn yuan(row: &Value) -> Result<Option<f64>> {
    number(row, "Amount")?
        .map(|n| {
            let amount = n * 10_000.;
            ensure!(amount.is_finite(), "通达信成交额超出范围");
            Ok(amount)
        })
        .transpose()
}

fn valid_prices(close: f64, open: Option<f64>, high: Option<f64>, low: Option<f64>) -> Result<()> {
    ensure!(
        high.is_none_or(|h| h >= close && open.is_none_or(|o| o <= h))
            && low.is_none_or(|l| l <= close && open.is_none_or(|o| l <= o)),
        "通达信开高低收的价格范围不一致"
    );
    Ok(())
}

fn quote(
    symbol: &str,
    name: Option<String>,
    records: Option<&Value>,
    previous: Date,
    day: Date,
) -> Result<Row> {
    let mut row = Row {
        symbol: symbol.to_owned(),
        name,
        values: BTreeMap::new(),
        quote_ms: None,
        valuation_ms: None,
    };
    let Some(records) = records else {
        return Ok(row);
    };
    let mut bars = BTreeMap::new();
    for record in records.as_array().context("通达信日线缺少记录数组")? {
        let trade_day = date(&record["date"])?;
        ensure!(
            trade_day == previous || trade_day == day,
            "{symbol} 日线超出请求的交易日"
        );
        ensure!(
            bars.insert(trade_day, record).is_none(),
            "通达信重复返回 {symbol} 的 {trade_day} 日线"
        );
    }
    let Some(&bar) = bars.get(&day) else {
        return Ok(row);
    };
    let Some(close) = number(bar, "Close")?.filter(|n| *n > 0.) else {
        return Ok(row);
    };
    // A suspended/empty bar sometimes carries prices from the prior session.
    let volume = number(bar, "Volume")?;
    if volume == Some(0.) {
        return Ok(row);
    }
    row.values.insert("last_price".into(), close);
    for (from, to) in [
        ("Open", "open_price"),
        ("High", "high_price"),
        ("Low", "low_price"),
    ] {
        if let Some(n) = number(bar, from)?.filter(|v| *v > 0.) {
            row.values.insert(to.into(), n);
        }
    }
    valid_prices(
        close,
        row.values.get("open_price").copied(),
        row.values.get("high_price").copied(),
        row.values.get("low_price").copied(),
    )?;
    if let Some(n) = volume {
        row.values.insert("volume".into(), n);
    }
    if let Some(n) = yuan(bar)? {
        row.values.insert("turnover".into(), n);
    }
    // The previous unadjusted close is a reference price only when the terminal
    // reports an unchanged corporate-action factor across both trading sessions.
    if let Some(&prior) = bars.get(&previous)
        && let Some(factor) = number(bar, "ForwardFactor")?.filter(|n| *n > 0.)
        && number(prior, "ForwardFactor")? == Some(factor)
        && let Some(prior_close) = number(prior, "Close")?.filter(|n| *n > 0.)
    {
        let pct = (close - prior_close) / prior_close * 100.;
        ensure!(pct.is_finite(), "通达信涨跌幅超出范围");
        row.values.insert("prev_price".into(), prior_close);
        row.values
            .insert("price_change".into(), close - prior_close);
        row.values.insert("price_change_ratio_pct".into(), pct);
    }
    row.quote_ms = Some(
        day.and_hms_opt(15, 0, 0)
            .unwrap()
            .and_local_timezone(shanghai())
            .unwrap()
            .timestamp_millis(),
    );
    Ok(row)
}

fn local_universe(
    session: &mut Session<'_>,
    catalog: &Value,
    as_of: Date,
    needs_names: bool,
    report: &dyn Fn(usize, usize) -> Result<()>,
) -> Result<Universe> {
    let start = as_of
        .checked_sub_days(Days::new(45))
        .context("交易日历日期越界")?;
    let days = trading_days(
        &local_call(session, catalog, CALENDAR, calendar_args(start, as_of))?,
        start,
        as_of,
    )?;
    let [.., previous, day] = days.as_slice() else {
        bail!("通达信交易日历至少需要两个已完成的交易日")
    };
    let directory = local_directory(session, catalog)?;
    let total = directory.len();
    report(0, total)?;
    let mut rows = Vec::with_capacity(total);
    let entries: Vec<_> = directory.into_iter().collect();
    for batch in entries.chunks(BATCH) {
        let codes: Vec<_> = batch.iter().map(|(symbol, _)| symbol.as_str()).collect();
        let payload = local_call(
            session,
            catalog,
            KLINE,
            bars_args(&codes, *previous, *day, "none"),
        )?;
        let groups = payload
            .as_object()
            .context("通达信批量日线缺少按股票代码分组的数据")?;
        ensure!(
            groups.keys().all(|code| codes.contains(&code.as_str())),
            "通达信日线包含本批未请求的股票"
        );
        for (code, name) in batch {
            let name = if needs_names && name.is_none() {
                let info = local_call(session, catalog, STOCK_INFO, json!({"stock_code":code}))?;
                check_identity(&info, code)?;
                stock_name(&info, code)
            } else {
                name.clone()
            };
            rows.push(quote(code, name, groups.get(code), *previous, *day)?);
        }
        report(rows.len(), total)?;
    }
    let stamp = rows
        .iter()
        .find_map(|row| row.quote_ms)
        .with_context(|| format!("通达信终端未提供 {day} 的已收盘日线，请检查盘后数据下载"))?;
    Ok(Universe {
        rows,
        total,
        start_ms: Some(stamp),
        end_ms: Some(stamp),
    })
}

impl Source<'_> {
    pub(super) fn tdx_universe(
        &self,
        valuations: bool,
        progress: &dyn Fn(usize, usize) -> Result<()>,
    ) -> Result<Universe> {
        self.tdx_universe_named(valuations, false, progress)
    }

    pub(crate) fn tdx_universe_named(
        &self,
        valuations: bool,
        needs_names: bool,
        progress: &dyn Fn(usize, usize) -> Result<()>,
    ) -> Result<Universe> {
        let now = Utc::now().with_timezone(&shanghai());
        let as_of = if now.time() < NaiveTime::from_hms_opt(15, 0, 0).unwrap() {
            now.date_naive().pred_opt().context("交易日期越界")?
        } else {
            now.date_naive()
        };
        let position = Cell::new((0, 0));
        let last_report = Cell::new(Instant::now());
        let report = |done, total| {
            position.set((done, total));
            last_report.set(Instant::now());
            progress(done, total)
        };
        report(0, 0)?;
        let poll = || {
            if last_report.get().elapsed() >= Duration::from_secs(2) {
                let (done, total) = position.get();
                report(done, total)?;
            }
            Ok(())
        };
        let local = self.screen_session(&poll, |session| {
            let catalog = session.discover()?;
            let compatible_quote = check_arguments(
                &catalog, "get_a_share_prices_snapshot", &json!({"limit":100,"offset":0})
            ).is_ok();
            if compatible_quote {
                return Ok(None);
            }
            if has_universe_tools(&catalog) {
                ensure!(
                    !valuations,
                    "此通达信本地连接可核实已收盘行情，尚无可核实的全市场估值倍数。可选择东方财富或同花顺 MCP 运行估值条件"
                );
                return local_universe(session, &catalog, as_of, needs_names, &report).map(Some);
            }
            if advertised(&catalog, WENDA).is_ok() {
                bail!("通达信问小达 tdx_wenda_quotes 每次查询单个品种。可在行情工具中查询个股，或选择东方财富、腾讯财经或提供沪深北证券目录和批量日线的通达信 MCP 运行全 A 股筛选");
            }
            bail!("该通达信 MCP 缺少可核实的全 A 股行情接口。TDX-local-MCP 需要 tdx_stock_list、tdx_trading_calendar 和 tdx_kline，可在行情工具中查看此连接的工具目录");
        })?;
        match local {
            Some(universe) => Ok(universe),
            None => self.hithink_universe(valuations, progress),
        }
    }
}

#[cfg(test)]
mod tests;
