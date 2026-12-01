use super::{
    Progress, Quote, Row, Source, Universe, count, directory_row, finish, json, name, response,
    symbol,
};
use crate::model::shanghai;
use anyhow::{Context, Result, bail, ensure};
use chrono::NaiveDateTime;
use encoding_rs::GBK;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
};

const RANK: &str = "https://proxy.finance.qq.com/cgi/cgi-bin/rank/hs/getBoardRankList";
const QUOTES: &str = "https://qt.gtimg.cn/q=";
const PAGE: usize = 200;
const MAX_BATCH_BYTES: u64 = 2 * 1024 * 1024;

fn tencent_symbol(id: &str) -> Result<String> {
    let (market, code) = id.split_at_checked(2).context("腾讯行情缺少市场代码")?;
    let exchange = match market {
        "sh" => "SH",
        "sz" => "SZ",
        "bj" => "BJ",
        _ => bail!("腾讯行情返回未知市场"),
    };
    symbol(code, exchange)
}

// Tencent's 沪深京 board rejects sorting by code. Market capitalization changes
// during trading: deduplicate across pages, reconcile against the board total,
// and visit the opposite ordering if a listing crossed a page boundary.
fn directory(
    size: usize,
    mut fetch: impl FnMut(usize, &str) -> Result<Value>,
    progress: Progress<'_>,
) -> Result<Vec<Row>> {
    let mut stocks = BTreeMap::new();
    let mut expected = None;
    for direction in ["up", "down"] {
        let mut offset = 0;
        loop {
            let reply = fetch(offset, direction)?;
            ensure!(reply["code"] == 0, "腾讯沪深京目录返回业务错误");
            let data = &reply["data"];
            let total = count(&data["total"])?;
            ensure!(
                *expected.get_or_insert(total) == total,
                "腾讯 A 股目录总数在分页期间发生变化"
            );
            let items = data["rank_list"]
                .as_array()
                .context("腾讯缺少沪深京股票列表")?;
            let span = size.min(total - offset);
            ensure!(
                data["offset"].as_u64() == Some(offset as u64) && items.len() == span,
                "腾讯 A 股目录页与请求区间不符"
            );
            for item in items {
                let id = tencent_symbol(item["code"].as_str().context("腾讯目录缺少股票代码")?)?;
                stocks
                    .entry(id.clone())
                    .or_insert_with(|| directory_row(id, item["name"].as_str()));
            }
            ensure!(stocks.len() <= total, "腾讯 A 股目录在分页期间发生变化");
            progress(0, total)?;
            if stocks.len() == total {
                return Ok(stocks.into_values().collect());
            }
            offset += span;
            if offset == total {
                break;
            }
        }
    }
    bail!("腾讯沪深京目录在分页期间发生变化，未能核齐全部股票，请重试")
}

fn number(text: &str) -> Option<f64> {
    text.parse::<f64>().ok().filter(|n| n.is_finite())
}

fn merge_quotes(rows: &mut [Row], bytes: &[u8]) -> Result<()> {
    let (text, _, bad_encoding) = GBK.decode(bytes);
    ensure!(
        !bad_encoding && !text.trim().is_empty(),
        "腾讯行情为空或 GBK 编码无效"
    );
    let mut seen = BTreeSet::new();
    for line in text
        .split(';')
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        let (id, payload) = line
            .strip_prefix("v_")
            .and_then(|line| line.split_once("=\""))
            .and_then(|(id, rest)| Some((id, rest.strip_suffix('"')?)))
            .context("腾讯行情批次格式无效")?;
        if id == "pv_none_match" {
            continue;
        }
        let ticker = tencent_symbol(id)?;
        let i = rows
            .binary_search_by(|row| row.symbol.cmp(&ticker))
            .map_err(|_| anyhow::anyhow!("腾讯返回本批未请求的代码 {ticker}"))?;
        ensure!(seen.insert(i), "腾讯重复返回 {ticker}");
        if payload.is_empty() || payload == "~" {
            continue;
        }
        let fields: Vec<_> = payload.split('~').collect();
        ensure!(
            fields.get(2).copied() == id.get(2..),
            "腾讯报价与所请求证券代码不符"
        );
        let row = &mut rows[i];
        if let Some(current_name) = name(fields.get(1).copied()) {
            row.name = Some(current_name);
        }
        if fields.get(40) == Some(&"S") {
            continue;
        }
        let num = |i: usize| fields.get(i).and_then(|s| number(s));
        let stamp = fields
            .get(30)
            .and_then(|s| NaiveDateTime::parse_from_str(s, "%Y%m%d%H%M%S").ok())
            .and_then(|t| t.and_local_timezone(shanghai()).single());
        // The compound field 35 includes turnover in yuan. Fields 57 and 37
        // are in ten-thousand yuan, with 37 the more heavily rounded value.
        let yuan = fields
            .get(35)
            .and_then(|s| number(s.split('/').nth(2)?))
            .or_else(|| num(57).or_else(|| num(37)).map(|v| v * 10_000.));
        Quote {
            time_ms: stamp.map(|t| t.timestamp_millis()),
            last: num(3),
            previous: num(4),
            open: num(5),
            lots: num(36).or_else(|| num(6)),
            change: num(31),
            change_pct: num(32),
            high: num(33),
            low: num(34),
            yuan,
            pe_ttm: num(39),
        }
        .apply(row);
        // Tencent's quote page renders slots 7/8 as 外盘/内盘 in board lots.
        // Slot 10 is a bid queue size and slot 36 is the total traded volume.
        if row.quote_ms.is_some()
            && let Some(total) = row.values.get("volume").map(|shares| shares / 100.)
        {
            for (index, key) in [(7, "active_buy_lots"), (8, "active_sell_lots")] {
                if let Some(lots) = fields.get(index).and_then(|s| s.parse::<u64>().ok())
                    && lots as f64 <= total
                {
                    row.values.insert(key.into(), lots as f64);
                }
            }
        }
    }
    Ok(())
}

pub(super) fn universe(source: &Source<'_>, progress: Progress<'_>) -> Result<Universe> {
    let mut rows = directory(
        PAGE,
        |offset, direction| {
            // The web client's version opts into the current 沪深京 universe, including Beijing.
            json(
                source
                    .agent
                    .get(RANK)
                    .set("Referer", "https://stockapp.finance.qq.com/")
                    .query("_appver", "11.17.0")
                    .query("board_code", "aStock")
                    .query("sort_type", "marketValue")
                    .query("direct", direction)
                    .query("offset", &offset.to_string())
                    .query("count", &PAGE.to_string()),
            )
            .context("腾讯沪深京股票目录读取失败")
        },
        progress,
    )?;
    let total = rows.len();
    let mut loaded = 0;
    for batch in rows.chunks_mut(PAGE) {
        quote_batch(source, batch)?;
        loaded += batch.len();
        progress(loaded, total)?;
    }
    finish(rows)
}

pub(super) fn quote_batch(source: &Source<'_>, batch: &mut [Row]) -> Result<()> {
    let ids = batch
        .iter()
        .map(|row| {
            let (code, exchange) = row
                .symbol
                .split_once('.')
                .expect("validated A-share symbol");
            format!("{}{code}", exchange.to_ascii_lowercase())
        })
        .collect::<Vec<_>>()
        .join(",");
    let req = source
        .agent
        .get(&format!("{QUOTES}{ids}"))
        .set("Referer", "https://gu.qq.com/");
    let mut bytes = Vec::new();
    response(req)
        .context("腾讯批量行情读取失败")?
        .into_reader()
        .take(MAX_BATCH_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_BATCH_BYTES, "腾讯行情批次过大");
    merge_quotes(batch, &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn moving_directory_reconciles_both_orders_and_propagates_cancel() {
        let page = |offset, ids: &[&str]| {
            json!({"code":0,"data":{"total":3,"offset":offset,"rank_list":
            ids.iter().map(|id| json!({"code":id,"name":"测试"})).collect::<Vec<_>>() }})
        };
        let mut calls = vec![];
        let rows = directory(
            2,
            |offset, direction| {
                calls.push((offset, direction.to_owned()));
                Ok(match (offset, direction) {
                    (0, "up") => page(0, &["sz000001", "sh600000"]),
                    (2, "up") => page(2, &["sh600000"]),
                    (0, "down") => page(0, &["bj920001", "sh600000"]),
                    _ => panic!("unexpected page"),
                })
            },
            &|_, _| Ok(()),
        )
        .unwrap();
        assert_eq!(
            rows.iter().map(|s| s.symbol.as_str()).collect::<Vec<_>>(),
            ["000001.SZ", "600000.SH", "920001.BJ"]
        );
        assert_eq!(calls.len(), 3);
        let err = directory(2, |_, _| Ok(page(0, &["sz000001", "sh600000"])), &|_, _| {
            bail!("已取消")
        })
        .unwrap_err();
        assert_eq!(err.to_string(), "已取消");
    }

    #[test]
    fn gbk_quote_preserves_yuan_source_time_and_missing_or_suspended_members() {
        let mut rows = vec![
            directory_row("000001.SZ".into(), None),
            directory_row("600000.SH".into(), Some("浦发银行")),
            directory_row("920001.BJ".into(), Some("纬达光电")),
        ];
        let mut fields = vec![""; 58];
        for (i, s) in [
            (1, "平安银行"),
            (2, "000001"),
            (3, "12.22"),
            (7, "0"),
            (8, "1874222"),
            (10, "999"),
            (4, "12.04"),
            (5, "11.99"),
            (30, "20261120161500"),
            (31, "0.18"),
            (32, "1.50"),
            (33, "12.25"),
            (34, "11.91"),
            (35, "12.22/2134989/2581567474"),
            (36, "2134989"),
            (37, "258157"),
            (39, "5.45"),
            (52, "4.54"),
        ] {
            fields[i] = s;
        }
        let traded = format!("v_sz000001=\"{}\";", fields.join("~"));
        fields[1] = "浦发银行";
        fields[2] = "600000";
        fields[40] = "S";
        let body = format!(
            "{traded}\nv_sh600000=\"{}\";\nv_pv_none_match=\"1\";",
            fields.join("~")
        );
        let (bytes, _, _) = GBK.encode(&body);
        merge_quotes(&mut rows, &bytes).unwrap();
        assert_eq!(rows[0].name.as_deref(), Some("平安银行"));
        assert_eq!(rows[0].values.get("active_buy_lots"), Some(&0.));
        assert_eq!(rows[0].values.get("active_sell_lots"), Some(&1874222.));
        assert_eq!(rows[0].values["volume"], 213_498_900.);
        assert_eq!(rows[0].values["turnover"], 2_581_567_474.);
        assert_eq!(rows[0].values["pe_ttm"], 5.45);
        let expected = NaiveDateTime::parse_from_str("2026-11-20 16:15:00", "%Y-%m-%d %H:%M:%S")
            .unwrap()
            .and_local_timezone(shanghai())
            .unwrap()
            .timestamp_millis();
        assert_eq!(rows[0].quote_ms, Some(expected));
        assert_eq!(rows[0].valuation_ms, Some(expected));
        assert!(
            rows[1..]
                .iter()
                .all(|row| row.quote_ms.is_none() && row.values.is_empty())
        );
        assert!(merge_quotes(&mut rows, b"v_sh600999=\"\";").is_err());
        assert!(merge_quotes(&mut rows, b"v_sh600000=\"1~test~600999~10\";").is_err());
    }
}
