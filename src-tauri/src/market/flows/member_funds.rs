use std::{collections::BTreeSet, time::Duration};

use anyhow::{Context, Result, ensure};
use chrono::NaiveDate;
use serde::Serialize;
use serde_json::{Value, json};

use super::sectors::{API, CLOCK, update_time};

const PAGE_SIZE: usize = 100;

pub(super) fn fetch(node: &str, date: NaiveDate, symbols: &[String]) -> Result<Value> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(5))
        .build();
    snapshot(node, date, symbols, |path| {
        agent
            .get(&format!("{API}{path}"))
            .call()?
            .into_json()
            .context("新浪个股资金接口 JSON 无法解析")
    })
}

#[derive(Serialize)]
struct StockFlow {
    symbol: String,
    name: String,
    net_yuan: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    main_net_yuan: Option<f64>,
}

// The page scales these API values by 10^-4 to display 万元. Retain the original yuan.
fn net_amount(row: &Value, incoming: &str, outgoing: &str, net: &str) -> Option<f64> {
    let number = |key: &str| {
        row[key]
            .as_f64()
            .or_else(|| row[key].as_str()?.parse().ok())
            .filter(|n| n.is_finite())
    };
    let incoming = number(incoming)?;
    let outgoing = number(outgoing)?;
    let net = number(net)?;
    (incoming >= 0. && outgoing >= 0. && (incoming - outgoing - net).abs() <= 1.).then_some(net)
}

fn list_page(node: &str, page: usize) -> String {
    format!("ssl_bkzj_ssggzj?bankuai=0/{node}&sort=symbol&asc=1&page={page}&num={PAGE_SIZE}")
}

fn snapshot(
    node: &str,
    date: NaiveDate,
    symbols: &[String],
    mut get: impl FnMut(&str) -> Result<Value>,
) -> Result<Value> {
    ensure!(
        node.starts_with("new_") && node.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'),
        "缺少有效的新浪行业代码"
    );
    let wanted: BTreeSet<&str> = symbols.iter().map(String::as_str).collect();
    ensure!(!wanted.is_empty(), "缺少待核对的行业成分股代码");
    let start = update_time(&get(CLOCK)?, date)?;
    let count_path = format!("ssc_bkzj_ssggzj?bankuai=0/{node}");
    let count = get(&count_path)?;
    let total = count
        .as_u64()
        .or_else(|| count.as_str()?.parse().ok())
        .filter(|n| (1..=10_000).contains(n))
        .context("新浪行业成分股资金列表缺少有效的股票总数")? as usize;
    let mut seen = BTreeSet::new();
    let mut rows = Vec::new();
    for page in 1..=total.div_ceil(PAGE_SIZE) {
        let data = get(&list_page(node, page))?;
        for item in data.as_array().context("新浪缺少行业成分股资金列表")? {
            let raw = item["symbol"].as_str().context("新浪个股资金缺少代码")?;
            ensure!(seen.insert(raw.to_owned()), "新浪个股资金分页代码重复");
            let Some((exchange, code)) = raw.split_at_checked(2) else {
                continue;
            };
            if !matches!(exchange, "sh" | "sz" | "bj")
                || code.len() != 6
                || !code.bytes().all(|b| b.is_ascii_digit())
            {
                continue;
            }
            let symbol = format!("{code}.{}", exchange.to_ascii_uppercase());
            if !wanted.contains(symbol.as_str()) {
                continue;
            }
            let name = item["name"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let (Some(name), Some(net_yuan)) =
                (name, net_amount(item, "inamount", "outamount", "netamount"))
            {
                rows.push(StockFlow {
                    symbol,
                    name: name.into(),
                    net_yuan,
                    main_net_yuan: net_amount(item, "r0_in", "r0_out", "r0_net"),
                });
            }
        }
    }
    let end = update_time(&get(CLOCK)?, date)?;
    ensure!(end == start, "新浪资金数据在取数期间已更新，请刷新重试");
    ensure!(
        seen.len() == total,
        "新浪成分股资金分页不完整（{}/{total}）",
        seen.len()
    );
    ensure!(
        !rows.is_empty(),
        "新浪未返回与该行业成分股匹配的 {date} 净流入金额"
    );
    rows.sort_by(|a, b| {
        b.net_yuan
            .total_cmp(&a.net_yuan)
            .then(a.symbol.cmp(&b.symbol))
    });
    Ok(json!({
        "node":node, "date":date, "as_of":end.to_rfc3339(),
        "source":"新浪财经·行业成分股资金流向",
        "url":format!("{API}{}", list_page(node, 1)), "count_url":format!("{API}{count_path}"),
        "date_url":format!("{API}{CLOCK}"), "methodology_url":"https://finance.sina.com.cn/temp/guest4377.shtml",
        "metric":"个股成交方向净流入（流入额减流出额，元）",
        "main_metric":"新浪个股主力净流入（单笔成交额≥100万元，元）",
        "provider_count":total, "requested_count":wanted.len(), "matched_count":rows.len(),
        "complete":rows.len() == wanted.len(), "rows":rows
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAMP: i64 = 1796108547; // Sina update clock, 2026-12-01 15:02:27 +08:00.

    #[test]
    fn verifies_yuan_amounts_and_intersects_by_full_exchange_code() {
        let date = "2026-12-01".parse().unwrap();
        let symbols = ["600111.SH", "000831.SZ", "000831.SZ", "600009.SH"].map(String::from);
        let result = snapshot("new_ysjs", date, &symbols, |path| {
            Ok(match path {
                CLOCK => json!(STAMP),
                "ssc_bkzj_ssggzj?bankuai=0/new_ysjs" => json!("4"),
                p if p == list_page("new_ysjs", 1) => json!([
                    {"symbol":"sz000831","name":"中国稀土","inamount":12,"outamount":6,"netamount":6,
                     "r0_in":"--","r0_out":3,"r0_net":4},
                    {"symbol":"sh600111","name":"北方稀土","inamount":"2406405097.8900","outamount":"1243715041.7900",
                     "netamount":"1162690056.1000","r0_in":"1851137333.7100","r0_out":"953441411.3000","r0_net":"897695922.4100"},
                    {"symbol":"sz600009","name":"其他","inamount":20,"outamount":2,"netamount":18},
                    {"symbol":"sh600009","name":"缺失","amount":500,"netamount":"--"}
                ]),
                _ => panic!("unexpected request {path}"),
            })
        }).unwrap();
        assert_eq!(result["date"], "2026-12-01");
        assert_eq!(result["requested_count"], 3);
        assert_eq!(result["matched_count"], 2);
        assert_eq!(result["complete"], false);
        assert_eq!(result["rows"][0]["symbol"], "600111.SH");
        assert_eq!(result["rows"][0]["net_yuan"], 1_162_690_056.10);
        assert_eq!(result["rows"][0]["main_net_yuan"], 897_695_922.41);
        assert!(result["rows"][1]["main_net_yuan"].is_null());
    }

    #[test]
    fn rejects_another_trading_date_and_unverified_pagination() {
        let symbols = ["600111.SH".to_owned()];
        let stale = snapshot(
            "new_ysjs",
            "2026-11-30".parse().unwrap(),
            &symbols,
            |path| {
                assert_eq!(path, CLOCK);
                Ok(json!(STAMP))
            },
        );
        assert!(stale.unwrap_err().to_string().contains("2026-12-01"));
        let truncated = snapshot(
            "new_ysjs",
            "2026-12-01".parse().unwrap(),
            &symbols,
            |path| {
                Ok(match path {
                    CLOCK => json!(STAMP),
                    p if p.starts_with("ssc_") => json!(2),
                    _ => {
                        json!([{"symbol":"sh600111","name":"北方稀土","inamount":10,"outamount":4,"netamount":6}])
                    }
                })
            },
        );
        assert!(truncated.unwrap_err().to_string().contains("分页不完整"));
    }

    #[test]
    #[ignore = "uses the current public Sina money-flow snapshot"]
    fn live_same_industry_stock_flow() -> Result<()> {
        let date = chrono::Utc::now()
            .with_timezone(&crate::model::shanghai())
            .date_naive();
        let result = fetch("new_ysjs", date, &["600111.SH".into(), "000831.SZ".into()])?;
        assert_eq!(result["complete"], true);
        assert!(result["rows"][0]["net_yuan"].is_number());
        println!("{}", serde_json::to_string_pretty(&result)?);
        Ok(())
    }
}
