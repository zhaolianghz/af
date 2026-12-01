use super::{Progress, Quote, Row, Source, Universe, count, directory_row, finish, json, symbol};
use crate::model::shanghai;
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, NaiveDate, NaiveDateTime};
use serde_json::Value;

const LIST: &str = "https://push2.eastmoney.com/api/qt/clist/get";
const DATA_CENTER: &str = "https://datacenter-web.eastmoney.com/api/data/v1/get";
// The 沪深京A股 board on quote.eastmoney.com/center/gridlist.html. f:!2
// excludes removed listings. The 262144 flag selects Beijing-listed stocks.
const A_SHARES: &str =
    "m:0+t:6+f:!2,m:0+t:80+f:!2,m:1+t:2+f:!2,m:1+t:23+f:!2,m:0+t:81+s:262144+f:!2";
const QUOTE_FIELDS: &[&str] = &[
    "f2", "f3", "f4", "f5", "f6", "f15", "f16", "f17", "f18", "f115", "f124", "f292",
];
const LIST_PAGE: usize = 100;
const REPORT_PAGE: usize = 500;

struct Page {
    total: usize,
    rows: Vec<Row>,
}

fn quote_row(raw: &Value, symbol: String, stock_name: Option<&str>) -> Row {
    let num = |field: &str| {
        let value = &raw[field];
        value
            .as_f64()
            .or_else(|| value.as_str()?.parse().ok())
            .filter(|n| n.is_finite())
    };
    let mut row = directory_row(symbol, stock_name);
    // Suspended STAR Market rows can repeat yesterday's close as their
    // current price. The exchange status still identifies the suspension.
    if raw["f292"] == 6 {
        return row;
    }
    let seconds = raw["f124"]
        .as_i64()
        .filter(|s| (631_152_000..=9_999_999_999).contains(s));
    // fltt=2 and data-center quoteColumns both return decimal prices, percent
    // points, board lots, and yuan. f115 is rolling P/E; f9 is dynamic P/E.
    Quote {
        time_ms: seconds.map(|s| s * 1000),
        last: num("f2"),
        change: num("f4"),
        change_pct: num("f3"),
        open: num("f17"),
        high: num("f15"),
        low: num("f16"),
        previous: num("f18"),
        lots: num("f5"),
        yuan: num("f6"),
        pe_ttm: num("f115"),
    }
    .apply(&mut row);
    row
}

fn list_page(source: &Source<'_>, page: usize) -> Result<Page> {
    let fields = format!("f12,f13,f14,{}", QUOTE_FIELDS.join(","));
    let data = json(
        source
            .agent
            .get(LIST)
            .set("Referer", "https://quote.eastmoney.com/")
            .query("pn", &page.to_string())
            .query("pz", &LIST_PAGE.to_string())
            .query("np", "1")
            .query("fltt", "2")
            .query("invt", "2")
            .query("fid", "f12")
            .query("po", "0")
            .query("fs", A_SHARES)
            .query("fields", &fields),
    )?;
    parse_list(&data)
}

fn parse_list(data: &Value) -> Result<Page> {
    ensure!(data["rc"] == 0, "东财行情中心返回业务错误");
    let data = &data["data"];
    let total = count(&data["total"])?;
    let mut rows = Vec::new();
    for item in data["diff"].as_array().context("东财缺少行情列表")? {
        let code = item["f12"].as_str().context("东财行情缺少代码")?;
        let exchange = match item["f13"].as_u64() {
            Some(0) if code.starts_with(['4', '8']) || code.starts_with("92") => "BJ",
            Some(0) => "SZ",
            Some(1) => "SH",
            _ => anyhow::bail!("东财行情返回未知市场"),
        };
        rows.push(quote_row(
            item,
            symbol(code, exchange)?,
            item["f14"].as_str(),
        ));
    }
    Ok(Page { total, rows })
}

fn append(
    rows: &mut Vec<Row>,
    expected: &mut Option<usize>,
    page: Page,
    size: usize,
) -> Result<usize> {
    ensure!(
        *expected.get_or_insert(page.total) == page.total,
        "东财 A 股目录总数在分页期间发生变化"
    );
    ensure!(
        rows.len() < page.total && page.rows.len() == size.min(page.total - rows.len()),
        "东财 A 股目录页长度与总数不符"
    );
    for row in page.rows {
        ensure!(
            rows.last().is_none_or(|last| last.symbol < row.symbol),
            "东财 A 股目录代码重复或分页顺序回退"
        );
        rows.push(row);
    }
    Ok(page.total)
}

fn report(source: &Source<'_>, report: &str, columns: &str) -> ureq::Request {
    source
        .agent
        .get(DATA_CENTER)
        .set("Referer", "https://data.eastmoney.com/")
        .query("reportName", report)
        .query("columns", columns)
        .query("source", "WEB")
        .query("client", "WEB")
}

fn report_rows(data: &Value) -> Result<&Vec<Value>> {
    ensure!(
        data["success"] == true && data["code"] == 0,
        "东财数据中心返回业务错误"
    );
    data["result"]["data"]
        .as_array()
        .context("东财数据中心缺少行情目录")
}

fn report_date(item: &Value) -> Result<NaiveDate> {
    let text = item["TRADE_DATE"].as_str().context("东财目录缺少交易日")?;
    Ok(NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S")?.date())
}

fn report_page(
    source: &Source<'_>,
    date: NaiveDate,
    page: usize,
    quote_columns: &str,
) -> Result<Page> {
    let data = json(
        report(
            source,
            "RPT_VALUEANALYSIS_DET",
            "SECUCODE,SECURITY_CODE,SECURITY_NAME_ABBR,TRADE_DATE",
        )
        .query("filter", &format!("(TRADE_DATE='{date}')"))
        .query("sortColumns", "SECURITY_CODE")
        .query("sortTypes", "1")
        .query("pageNumber", &page.to_string())
        .query("pageSize", &REPORT_PAGE.to_string())
        .query("quoteColumns", quote_columns),
    )?;
    parse_report(&data, date)
}

fn parse_report(data: &Value, date: NaiveDate) -> Result<Page> {
    let items = report_rows(data)?;
    let total = count(&data["result"]["count"])?;
    let mut rows = Vec::with_capacity(items.len());
    for item in items {
        let (code, exchange) = item["SECUCODE"]
            .as_str()
            .and_then(|v| v.split_once('.'))
            .context("东财数据中心缺少完整证券代码")?;
        ensure!(
            Some(code) == item["SECURITY_CODE"].as_str() && report_date(item)? == date,
            "东财目录的股票代码或交易日不符"
        );
        let row = quote_row(
            item,
            symbol(code, exchange)?,
            item["SECURITY_NAME_ABBR"].as_str(),
        );
        if let Some(stamp) = row.quote_ms.and_then(DateTime::from_timestamp_millis) {
            ensure!(
                stamp.with_timezone(&shanghai()).date_naive() <= date,
                "东财上市目录尚未更新至本次行情的交易日"
            );
        }
        rows.push(row);
    }
    Ok(Page { total, rows })
}

fn quote_columns() -> String {
    QUOTE_FIELDS
        .iter()
        .map(|f| format!("{f}~01~SECURITY_CODE~{f}"))
        .collect::<Vec<_>>()
        .join(",")
}

pub(super) fn quote_batch(
    source: &Source<'_>,
    symbols: &[String],
    date: NaiveDate,
) -> Result<Vec<Row>> {
    // This report attaches live quoteColumns to the selected trading day's directory.
    let ids = symbols
        .iter()
        .map(|id| format!("\"{id}\""))
        .collect::<Vec<_>>()
        .join(",");
    let reply = json(
        report(
            source,
            "RPT_VALUEANALYSIS_DET",
            "SECUCODE,SECURITY_CODE,SECURITY_NAME_ABBR,TRADE_DATE",
        )
        .query(
            "filter",
            &format!("(TRADE_DATE='{date}')(SECUCODE in ({ids}))"),
        )
        .query("pageNumber", "1")
        .query("pageSize", &symbols.len().to_string())
        .query("quoteColumns", &quote_columns())
        .timeout(std::time::Duration::from_secs(5)),
    )?;
    let page = parse_report(&reply, date)?;
    ensure!(
        page.total == page.rows.len() && page.rows.iter().all(|r| symbols.contains(&r.symbol)),
        "东财返回了不匹配的报价批次"
    );
    Ok(page.rows)
}

// Data Center can attach the current quote feed to its own dated, listed-A-share
// roster. Only quoteColumns supply quotes and their timestamps. The report date
// is a membership date, not a publication time or an intraday quote timestamp.
fn data_center(source: &Source<'_>, progress: Progress<'_>) -> Result<Universe> {
    let data = json(
        report(source, "RPT_VALUEMARKET", "TRADE_DATE")
            .query("sortColumns", "TRADE_DATE")
            .query("sortTypes", "-1")
            .query("pageNumber", "1")
            .query("pageSize", "1"),
    )?;
    let date = report_date(report_rows(&data)?.first().context("东财没有最近交易日")?)?;
    let quote_columns = quote_columns();
    let mut rows = Vec::new();
    let mut expected = None;
    loop {
        let page = rows.len() / REPORT_PAGE + 1;
        let next = report_page(source, date, page, &quote_columns)?;
        let total = append(&mut rows, &mut expected, next, REPORT_PAGE)?;
        progress(rows.len(), total)?;
        if rows.len() == total {
            return finish(rows);
        }
    }
}

pub(super) fn universe(source: &Source<'_>, progress: Progress<'_>) -> Result<Universe> {
    let mut rows = Vec::new();
    let mut expected = None;
    loop {
        let page = rows.len() / LIST_PAGE + 1;
        let next = list_page(source, page)
            .and_then(|page| append(&mut rows, &mut expected, page, LIST_PAGE));
        match next {
            Ok(total) => {
                // Keep cancellation outside provider fallback handling.
                progress(rows.len(), total)?;
                if rows.len() == total {
                    return finish(rows);
                }
            }
            Err(list_error) => {
                progress(0, 0)?;
                return data_center(source, progress).with_context(|| {
                    format!("东财行情中心分页失败（{list_error:#}），数据中心备用行情读取失败")
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn report_and_quote_center_use_source_time_lots_and_ttm() {
        let item = json!({"f2":12.22,"f3":1.5,"f4":0.18,"f5":2134989,"f6":2581567474.27,"f9":4.54,"f115":5.45,"f124":1795160052});
        let row = quote_row(&item, "000001.SZ".into(), Some("平安银行"));
        assert_eq!(row.quote_ms, Some(1_795_160_052_000));
        assert_eq!(row.valuation_ms, row.quote_ms);
        assert_eq!(row.values["volume"], 213_498_900.);
        assert_eq!(row.values["turnover"], 2_581_567_474.27);
        assert_eq!(row.values["pe_ttm"], 5.45);
        assert_eq!(row.values["price_change_ratio_pct"], 1.5);
        for item in [
            json!({"f2":"-","f18":11,"f115":-5.93,"f124":1795160061}),
            json!({"f2":12, "f124":0}),
            json!({"f2":0.40,"f5":"-","f18":0.40,"f115":-0.23,"f124":1795162304,"f292":6}),
        ] {
            let row = quote_row(&item, "000635.SZ".into(), Some("英 力 特"));
            assert!(row.values.is_empty() && row.quote_ms.is_none() && row.valuation_ms.is_none());
            assert_eq!(row.name.as_deref(), Some("英 力 特"));
        }
    }

    #[test]
    fn stable_code_pages_require_matching_total_length_and_unique_order() {
        let page = |total, codes: &[&str]| Page {
            total,
            rows: codes
                .iter()
                .map(|c| directory_row((*c).into(), None))
                .collect(),
        };
        let mut rows = vec![];
        let mut expected = None;
        append(
            &mut rows,
            &mut expected,
            page(3, &["000001.SZ", "600000.SH"]),
            2,
        )
        .unwrap();
        assert!(append(&mut rows, &mut expected, page(3, &[]), 2).is_err());
        assert!(append(&mut rows, &mut expected, page(4, &["920001.BJ"]), 2).is_err());
        assert!(append(&mut rows, &mut expected, page(3, &["600000.SH"]), 2).is_err());
        append(&mut rows, &mut expected, page(3, &["920001.BJ"]), 2).unwrap();
    }

    #[test]
    fn membership_comes_from_the_requested_market_and_trading_day() {
        let list = json!({"rc":0,"data":{"total":3,"diff":[
            {"f12":"000001","f13":0},{"f12":"600000","f13":1},{"f12":"920001","f13":0}
        ]}});
        let codes: Vec<_> = parse_list(&list)
            .unwrap()
            .rows
            .into_iter()
            .map(|r| r.symbol)
            .collect();
        assert_eq!(codes, ["000001.SZ", "600000.SH", "920001.BJ"]);
        let date = NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
        let mut doc = json!({"code":0,"success":true,"result":{"count":1,"data":[{
            "SECUCODE":"920001.BJ","SECURITY_CODE":"920001","SECURITY_NAME_ABBR":"纬达光电",
            "TRADE_DATE":"2026-11-20 00:00:00","f2":8.86,"f124":1795160027
        }]}});
        assert!(parse_report(&doc, date).unwrap().rows[0].quote_ms.is_some());
        doc["result"]["data"][0]["f124"] = json!(1795160027 + 86400);
        assert!(parse_report(&doc, date).is_err());
        doc["result"]["data"][0]["f124"] = Value::Null;
        assert!(parse_report(&doc, date).unwrap().rows[0].quote_ms.is_none());
        doc["result"]["data"][0]["SECURITY_CODE"] = json!("000001");
        assert!(parse_report(&doc, date).is_err());
    }
}
