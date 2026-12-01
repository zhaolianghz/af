use std::{collections::BTreeMap, time::Duration};

use anyhow::{Context, Result, ensure};
use chrono::{DateTime, FixedOffset, NaiveDate, Timelike, Utc};
use serde_json::{Value, json};

pub(super) const API: &str =
    "https://vip.stock.finance.sina.com.cn/quotes_service/api/json_v2.php/MoneyFlow.";
pub(super) const CLOCK: &str = "ssi_get_extend?id=2";
const COUNT: &str = "ssc_bkzj_bk?fenlei=0";
const LIST: &str = "ssl_bkzj_bk?sort=netamount&asc=0&fenlei=0";
const PAGE_SIZE: usize = 100;

pub(crate) fn fetch(date: NaiveDate) -> Result<Value> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(5))
        .build();
    snapshot(date, |path| {
        let response = agent.get(&format!("{API}{path}")).call()?;
        response
            .into_json()
            .context("新浪行业资金接口 JSON 无法解析")
    })
}

// Sina's money-flow page displays ssi_get_extend(id=2) as its data update
// time. The industry list itself contains no date. Check the publisher's
// clock on both sides of the pagination so a change of trading day is caught.
fn snapshot(date: NaiveDate, mut get: impl FnMut(&str) -> Result<Value>) -> Result<Value> {
    let start = update_time(&get(CLOCK)?, date)?;
    let count = get(COUNT)?;
    let total = count
        .as_u64()
        .or_else(|| count.as_str()?.parse().ok())
        .context("新浪行业资金缺少行业总数")?;
    ensure!((1..=1000).contains(&total), "新浪行业数异常：{total}");
    let mut sectors = BTreeMap::new();
    let mut seen_codes = std::collections::BTreeSet::new();
    for page in 1..=10 {
        let data = get(&list_page(page))?;
        let page_rows = data.as_array().context("新浪行业资金缺少列表")?;
        let count_before = seen_codes.len();
        for item in page_rows {
            if item["cate_type"].as_str() != Some("0") {
                continue;
            }
            let Some(code) = item["category"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            seen_codes.insert(code.to_owned());
            if let Some(row) = sector_row(item) {
                sectors.insert(code.to_owned(), row);
            }
        }
        if seen_codes.len() >= total as usize || seen_codes.len() == count_before {
            break;
        }
    }
    let end = update_time(&get(CLOCK)?, date)?;
    ensure!(end >= start, "新浪行业数据更新时间回退");
    ensure!(!sectors.is_empty(), "新浪未返回可核对的行业资金金额");
    ensure!(
        seen_codes.len() <= total as usize,
        "新浪行业列表数量与公布总数不一致"
    );
    let mut rows: Vec<_> = sectors.into_iter().collect();
    rows.sort_by(|(_, a), (_, b)| b.net.total_cmp(&a.net).then(a.name.cmp(&b.name)));
    let complete = rows.len() == total as usize;
    let coverage = if complete {
        format!("新浪行业分类完整排名，共 {total} 个行业")
    } else {
        format!(
            "新浪行业分类样本 {} 个，来源公布共 {total} 个行业",
            rows.len()
        )
    };
    let rows: Vec<_> = rows
        .into_iter()
        .map(|(node, r)| {
            json!({
                "node":node, "name": r.name, "gross_in_yuan": r.inflow, "gross_out_yuan": r.outflow,
                "net_yuan": r.net, "main_net_yuan": null, "large_net_yuan": null
            })
        })
        .collect();
    Ok(json!({
        "date": date, "as_of": end.to_rfc3339(), "source": "新浪财经·行业资金流向",
        "url": format!("{API}{}", list_page(1)),
        "date_url": format!("{API}{CLOCK}"), "count_url": format!("{API}{COUNT}"),
        "methodology_url": "https://finance.sina.com.cn/temp/guest4377.shtml",
        "scope": "新浪行业分类。按新浪成交方向统计，流入包含主动买盘及中性盘，流出为主动卖盘。净额按来源原值，单位为元。主力及大单金额未披露。",
        "ranking_metric": "net_yuan", "coverage": coverage, "complete": complete, "rows": rows
    }))
}

fn list_page(page: usize) -> String {
    format!("{LIST}&page={page}&num={PAGE_SIZE}")
}

pub(super) fn update_time(clock: &Value, date: NaiveDate) -> Result<DateTime<FixedOffset>> {
    let seconds = clock
        .as_i64()
        .or_else(|| clock.as_str()?.parse().ok())
        .context("新浪资金流向未给出更新时间")?;
    let time = DateTime::<Utc>::from_timestamp(seconds, 0)
        .context("新浪资金流向更新时间无效")?
        .with_timezone(&FixedOffset::east_opt(8 * 3600).unwrap());
    ensure!(
        time.date_naive() == date,
        "新浪行业资金快照时间为 {time}，请求日为 {date}"
    );
    ensure!(
        (time.hour(), time.minute()) >= (9, 30),
        "新浪行业资金更新时间早于开盘：{time}"
    );
    Ok(time)
}

struct Sector {
    name: String,
    inflow: f64,
    outflow: f64,
    net: f64,
}

fn sector_row(item: &Value) -> Option<Sector> {
    fn amount(value: &Value) -> Option<f64> {
        value
            .as_f64()
            .or_else(|| value.as_str()?.parse().ok())
            .filter(|x| x.is_finite())
    }
    let name = item["name"].as_str()?.trim();
    let inflow = amount(&item["inamount"])?;
    let outflow = amount(&item["outamount"])?;
    let net = amount(&item["netamount"])?;
    // The provider reports yuan, with up to four fractional digits.
    if name.is_empty() || inflow < 0.0 || outflow < 0.0 || (inflow - outflow - net).abs() > 1.0 {
        return None;
    }
    Some(Sector {
        name: name.to_owned(),
        inflow,
        outflow,
        net,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE_TIME: i64 = 1796108547; // 2026-12-01 15:02:27 +08:00

    fn date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 1).unwrap()
    }

    #[test]
    fn dated_pages_expose_gross_and_net_in_yuan_and_keep_order_sizes_unknown() {
        let result = snapshot(date(), |path| Ok(match path {
            CLOCK => json!(FIXTURE_TIME.to_string()),
            COUNT => json!("2"),
            p if p == list_page(1) => json!([{"cate_type":"0","category":"new_jxhy","name":"机械行业",
                "inamount":"33975710000","outamount":"40365880000","netamount":"-6390170000"}]),
            p if p == list_page(2) => json!([{"cate_type":"0","category":"new_ysjs","name":"有色金属",
                "inamount":"25870677216.3300","outamount":"23631438133.2200","netamount":"2239239083.1100"}]),
            _ => panic!("unexpected request {path}"),
        })).unwrap();
        assert_eq!(result["as_of"], "2026-12-01T15:02:27+08:00");
        assert_eq!(result["complete"], true);
        let first = &result["rows"][0];
        assert_eq!(first["name"], "有色金属");
        assert_eq!(first["node"], "new_ysjs");
        assert_eq!(first["gross_in_yuan"], 25_870_677_216.33);
        assert_eq!(first["gross_out_yuan"], 23_631_438_133.22);
        assert_eq!(first["net_yuan"], 2_239_239_083.11);
        assert!(first["main_net_yuan"].is_null() && first["large_net_yuan"].is_null());
    }

    #[test]
    fn stale_clock_or_rollover_cannot_label_rows_with_the_requested_date() {
        let stale = snapshot(date(), |_| Ok(json!(FIXTURE_TIME - 86400))).unwrap_err();
        assert!(stale.to_string().contains("2026-11-30"));
        let mut clocks = [FIXTURE_TIME, FIXTURE_TIME + 86400].into_iter();
        let future = snapshot(date(), |path| {
            Ok(match path {
                CLOCK => json!(clocks.next().unwrap()),
                COUNT => json!(1),
                _ => json!([{"cate_type":"0","category":"new_fdc","name":"房地产",
                "inamount":12,"outamount":9,"netamount":3}]),
            })
        })
        .unwrap_err();
        assert!(future.to_string().contains("2026-12-02"));
    }

    #[test]
    fn incomplete_or_repeated_pages_cannot_become_a_complete_ranking() {
        let result = snapshot(date(), |path| Ok(match path {
            CLOCK => json!(FIXTURE_TIME),
            COUNT => json!(3),
            _ => json!([{"cate_type":"0","category":"new_a","name":"甲","inamount":12,"outamount":9,"netamount":3},
                        {"cate_type":"0","category":"new_b","name":"乙","inamount":"-","outamount":7,"netamount":2}]),
        })).unwrap();
        assert_eq!(result["complete"], false);
        assert_eq!(result["rows"].as_array().unwrap().len(), 1);
        assert!(result["coverage"].as_str().unwrap().contains("样本 1 个"));
    }

    #[test]
    #[ignore = "requires live Sina market data"]
    fn live_sector_flows() {
        let zone = FixedOffset::east_opt(8 * 3600).unwrap();
        let date = Utc::now().with_timezone(&zone).date_naive();
        println!(
            "{}",
            serde_json::to_string_pretty(&fetch(date).unwrap()).unwrap()
        );
    }
}
