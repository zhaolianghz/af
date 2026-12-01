use super::{
    CALENDAR, KLINE, SNAPSHOT, bars_args, calendar_args, check_arguments, date, is_a_share,
    local_call, number, trading_days, valid_prices, yuan,
};
use crate::{
    mcp_client::Session,
    model::{Bar, Date, shanghai},
    source::{MarketData, insert},
};
use anyhow::{Context, Result, bail, ensure};
use chrono::{Days, Utc};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub(in crate::source) struct PanelTools {
    pub(in crate::source) calendar: bool,
    pub(in crate::source) history: bool,
    pub(in crate::source) snapshot: bool,
}

fn dividend(adjust: &str) -> Result<&str> {
    match adjust {
        "none" => Ok("none"),
        "forward" => Ok("front"),
        "backward" => Ok("back"),
        _ => bail!("通达信不支持指定的复权方式"),
    }
}

pub(in crate::source) fn panel_tools(catalog: &Value, adjust: &str) -> PanelTools {
    let day = Utc::now().with_timezone(&shanghai()).date_naive();
    PanelTools {
        calendar: check_arguments(catalog, CALENDAR, &calendar_args(day, day)).is_ok(),
        history: dividend(adjust).is_ok_and(|d| {
            check_arguments(catalog, KLINE, &bars_args(&["600000.SH"], day, day, d)).is_ok()
        }),
        snapshot: check_arguments(catalog, SNAPSHOT, &json!({"stock_code":"600000.SH"})).is_ok(),
    }
}

pub(in crate::source) fn fixed_pool_tools(catalog: &Value, adjust: &str) -> Result<PanelTools> {
    if let Some([only]) = catalog["tools"].as_array().map(Vec::as_slice)
        && only["name"] == super::WENDA
    {
        bail!(
            "此通达信问小达连接提供单只证券问答。请在行情工具里提交问题，或为股票池选择支持交易日历和日线的行情源"
        );
    }
    Ok(panel_tools(catalog, adjust))
}

pub(in crate::source) fn local_calendar(
    session: &mut Session<'_>,
    catalog: &Value,
    as_of: Date,
) -> Result<Vec<Date>> {
    // The workbench consumes up to 60 completed sessions, including holiday gaps.
    let start = as_of
        .checked_sub_days(Days::new(366))
        .context("交易日历日期越界")?;
    let payload = local_call(session, catalog, CALENDAR, calendar_args(start, as_of))?;
    trading_days(&payload, start, as_of)
}

fn append_records(
    data: &mut MarketData,
    symbol: &str,
    records: &Value,
    start: Date,
    end: Date,
) -> Result<()> {
    let records = records.as_array().context("通达信日线缺少记录数组")?;
    let mut seen = BTreeSet::new();
    for row in records {
        let day = date(&row["date"])?;
        ensure!(
            (start..=end).contains(&day) && seen.insert(day),
            "通达信 {symbol} 日线日期超出范围或重复"
        );
        let close = number(row, "Close")?.filter(|n| *n > 0.);
        let high = number(row, "High")?.filter(|n| *n > 0.);
        let volume = number(row, "Volume")?;
        if close.is_none() && high.is_none() && volume.is_none_or(|v| v == 0.) {
            continue;
        }
        let bar = Bar {
            close: close.with_context(|| format!("{symbol} {day} 缺少收盘价"))?,
            high: high.with_context(|| format!("{symbol} {day} 缺少最高价"))?,
            volume: volume.with_context(|| format!("{symbol} {day} 缺少成交量"))?,
        };
        let open = number(row, "Open")?.filter(|n| *n > 0.);
        let low = number(row, "Low")?.filter(|n| *n > 0.);
        valid_prices(bar.close, open, Some(bar.high), low)?;
        insert(&mut data.series, symbol, day, bar, start, end)?;
        // Keep the actual TDX record alongside the normalized values consumed by research.
        let evidence = json!({"source_record":row,"open_price":open,"low_price":low,"high_price":bar.high,
            "close_price":bar.close,"volume":bar.volume,"turnover":yuan(row)?});
        data.mcp_rows
            .entry(symbol.to_owned())
            .or_default()
            .insert(day, evidence);
    }
    Ok(())
}

pub(in crate::source) fn local_bars(
    session: &mut Session<'_>,
    catalog: &Value,
    symbols: &[String],
    adjust: &str,
    start: Date,
    end: Date,
) -> Result<MarketData> {
    ensure!(
        !symbols.is_empty() && start <= end,
        "请填写日线股票池和日期区间"
    );
    let dividend = dividend(adjust)?;
    let mut data = MarketData {
        mcp_history_tool: Some(KLINE),
        ..Default::default()
    };
    for batch in symbols.chunks(10) {
        let codes: Vec<_> = batch.iter().map(String::as_str).collect();
        let mut from = start;
        loop {
            // Bound both the terminal request and the MCP response size for long histories.
            let to = from
                .checked_add_days(Days::new(366))
                .unwrap_or(end)
                .min(end);
            let payload = local_call(
                session,
                catalog,
                KLINE,
                bars_args(&codes, from, to, dividend),
            )?;
            let groups = payload
                .as_object()
                .context("通达信日线缺少按股票代码分组的数据")?;
            ensure!(
                groups.keys().all(|code| codes.contains(&code.as_str())),
                "通达信日线包含本批未请求的股票"
            );
            for (code, records) in groups {
                append_records(&mut data, code, records, from, to)?;
            }
            if to == end {
                break;
            }
            from = to.succ_opt().context("日线日期越界")?;
        }
        for code in &codes {
            ensure!(
                data.series.contains_key(*code),
                "等待行情：通达信缺少 {code} 在请求区间的日线"
            );
        }
    }
    Ok(data)
}

pub(in crate::source) fn local_snapshot(
    session: &mut Session<'_>,
    catalog: &Value,
    symbols: &[String],
) -> Result<Value> {
    ensure!(!symbols.is_empty(), "请填写快照股票池");
    let mut snapshots = Vec::new();
    for symbol in symbols {
        let payload = local_call(session, catalog, SNAPSHOT, json!({"stock_code":symbol}))?;
        ensure!(payload.is_object(), "通达信快照无效");
        super::check_identity(&payload, symbol)?;
        let price = number(&payload, "Now")?
            .filter(|v| *v > 0.)
            .with_context(|| format!("等待行情：{symbol} 缺少有效最新价"))?;
        let open = number(&payload, "Open")?.filter(|n| *n > 0.);
        let high = number(&payload, "Max")?.filter(|n| *n > 0.);
        let low = number(&payload, "Min")?.filter(|n| *n > 0.);
        valid_prices(price, open, high, low)?;
        // The published single-symbol snapshot has no trade timestamp.
        let mut row = json!({"symbol":symbol,"price":price,"open_price":open,"high_price":high,
            "low_price":low,"turnover":yuan(&payload)?});
        if let Some(name) = super::stock_name(&payload, symbol) {
            row["name"] = json!(name);
        }
        if let Some(reference) = number(&payload, "LastClose")?.filter(|n| *n > 0.) {
            let change = price - reference;
            let pct = change / reference * 100.;
            ensure!(pct.is_finite(), "通达信快照涨跌幅无效");
            row["prev_price"] = json!(reference);
            row["price_change"] = json!(change);
            row["price_change_ratio_pct"] = json!(pct);
        }
        if symbol
            .split_once('.')
            .is_some_and(|(code, market)| is_a_share(code, market))
            && let Some(lots) = number(&payload, "Volume")?
        {
            let shares = lots * 100.;
            ensure!(shares.is_finite(), "通达信快照成交量超出范围");
            row["volume"] = json!(shares);
        }
        snapshots.push(row);
    }
    Ok(json!({"tool":SNAPSHOT,"snapshots":snapshots}))
}
