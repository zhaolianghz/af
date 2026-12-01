use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime};
use serde_json::{Value, json};
use std::time::Duration;

const PAGE: &str = "https://data.eastmoney.com/zjlx/dpzjlx.html";
const MOBILE: &str = "https://emdatah5.eastmoney.com/dc/zjlx/history";
const MOBILE_API: &str = "https://emdatah5.eastmoney.com/dc/ZJLX/getDBHistoryData";
const DAILY: &str = "https://push2his.eastmoney.com/api/qt/stock/fflow/daykline/get?secid=1.000001&secid2=0.399001&klt=101&lmt=0&fields1=f1,f2,f3,f7&fields2=f51,f52,f53,f54,f55,f56";
const SNAPSHOT: &str = "https://push2.eastmoney.com/api/qt/ulist.np/get?fltt=2&secids=1.000001,0.399001&fields=f12,f13,f62,f66,f72,f124";
const MINUTES: &str = "https://push2.eastmoney.com/api/qt/stock/fflow/kline/get?secid=1.000001&secid2=0.399001&klt=1&lmt=0&fields1=f1,f2,f3,f7&fields2=f51,f52,f53,f54,f55,f56";

pub(crate) fn fetch(date: NaiveDate) -> Result<Value> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(4))
        .build();
    let mut failures = Vec::new();
    for (name, url) in [
        ("两市日线", MOBILE),
        ("两市快照", SNAPSHOT),
        ("日线", DAILY),
        ("分时", MINUTES),
    ] {
        match read_feed(&agent, url, date) {
            Ok((as_of, amounts)) if amounts.iter().any(Option::is_some) => {
                return Ok(json!({
                    "date": date,
                    "as_of": as_of,
                    "source": format!("东方财富·沪深资金流向（{name}）"),
                    "url": url,
                    "scope": "沪深两市",
                    "main_net_yuan": amounts[0],
                    "large_net_yuan": amounts[1],
                    "extra_large_net_yuan": amounts[2],
                }));
            }
            Ok(_) => failures.push(format!("{name}：该日净额全部缺失")),
            Err(error) => failures.push(format!("{name}：{error}")),
        }
    }
    bail!(
        "东方财富缺少 {date} 沪深资金流向（{}）",
        failures.join("，")
    )
}

fn read_feed(
    agent: &ureq::Agent,
    url: &str,
    date: NaiveDate,
) -> Result<(String, [Option<f64>; 3])> {
    if url == MOBILE {
        let sh = exchange_daily(agent, date, 1, "000001")?;
        let sz = exchange_daily(agent, date, 0, "399001")?;
        return Ok((date.to_string(), [0, 1, 2].map(|i| sum(sh[i], sz[i]))));
    }
    let payload = load(agent.get(url).set("Referer", PAGE))?;
    if url == SNAPSHOT {
        snapshot(&payload["data"], date)
    } else {
        kline(&payload["data"], date, url == MINUTES)
    }
}

fn exchange_daily(
    agent: &ureq::Agent,
    date: NaiveDate,
    market: i64,
    code: &str,
) -> Result<[Option<f64>; 3]> {
    let request = agent
        .get(MOBILE_API)
        .set("Referer", MOBILE)
        .query("secid", &format!("{market}.{code}"))
        .query("fields1", "f1,f2,f3")
        .query("fields2", "f51,f52,f53,f54,f55,f56");
    let response = load(request)?;
    let data = &response["data"];
    ensure!(
        data["code"] == code && data["market"] == market,
        "日线市场不符"
    );
    Ok(kline(data, date, false)?.1)
}

fn load(req: ureq::Request) -> Result<Value> {
    let response = req.call().map_err(|err| match err {
        ureq::Error::Status(code, _) => anyhow::anyhow!("行情服务返回 HTTP {code}"),
        ureq::Error::Transport(err) => anyhow::anyhow!("行情连接失败（{}）", err.kind()),
    })?;
    let payload: Value = response.into_json().context("行情服务未返回有效 JSON")?;
    ensure!(payload["rc"] == 0, "服务返回错误状态");
    Ok(payload)
}

fn sum(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    let total = a? + b?;
    total.is_finite().then_some(total)
}

// Eastmoney's dapan.js requests the Shanghai/Shenzhen pair. Both chart feeds
// use f51 for local time and f52/f55/f56 for main/large/extra-large net yuan.
fn kline(data: &Value, date: NaiveDate, intraday: bool) -> Result<(String, [Option<f64>; 3])> {
    let rows = data["klines"].as_array().context("缺少资金流序列")?;
    let (time, columns) = rows
        .iter()
        .filter_map(|row| {
            let (stamp, columns) = row.as_str()?.split_once(',')?;
            let time = if intraday {
                NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d %H:%M").ok()?
            } else {
                NaiveDate::parse_from_str(stamp, "%Y-%m-%d")
                    .ok()?
                    .and_hms_opt(0, 0, 0)?
            };
            (time.date() == date).then_some((time, columns))
        })
        .max_by_key(|(time, _)| *time)
        .context("没有请求交易日的数据")?;
    let columns: Vec<_> = columns.split(',').collect();
    ensure!(columns.len() >= 5, "资金流字段不完整");
    let format = if intraday {
        "%Y-%m-%d %H:%M"
    } else {
        "%Y-%m-%d"
    };
    Ok((
        time.format(format).to_string(),
        [0, 3, 4].map(|i| columns[i].parse::<f64>().ok().filter(|n| n.is_finite())),
    ))
}

// Mirrors the provider's dashboard: add each metric only when both exchange
// quotes have a value and both provider timestamps belong to the requested day.
fn snapshot(data: &Value, date: NaiveDate) -> Result<(String, [Option<f64>; 3])> {
    let rows = data["diff"].as_array().context("缺少交易所快照")?;
    ensure!(rows.len() == 2, "快照未覆盖沪深两市");
    let shanghai = FixedOffset::east_opt(8 * 3600).unwrap();
    let mut times = Vec::with_capacity(2);
    for (market, code) in [(1, "000001"), (0, "399001")] {
        let row = rows
            .iter()
            .find(|r| r["f13"] == market && r["f12"] == code)
            .context("快照未覆盖沪深两市")?;
        let stamp = row["f124"]
            .as_i64()
            .and_then(|s| DateTime::from_timestamp(s, 0))
            .context("交易所快照时间缺失")?;
        let local = stamp.with_timezone(&shanghai);
        ensure!(local.date_naive() == date, "交易所快照日期不符");
        times.push(local);
    }
    times.sort_unstable();
    let mut as_of = times[0].format("%Y-%m-%d %H:%M:%S").to_string();
    if times[0] != times[1] {
        as_of.push_str(&times[1].format("～%H:%M:%S").to_string());
    }
    Ok((
        as_of,
        ["f62", "f72", "f66"].map(|field| sum(rows[0][field].as_f64(), rows[1][field].as_f64())),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kline_matches_the_date_and_uses_the_latest_cumulative_amounts() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let minute = json!({"klines":[
            "2026-12-01 15:00,-10,2,8,-8,-2",
            "2026-12-01 09:35,-8,1,7,-7,-1",
            "2026-12-02 15:00,-15,8,7,-10,-5"
        ]});
        assert_eq!(
            kline(&minute, date, true).unwrap(),
            (
                "2026-12-01 15:00".to_owned(),
                [Some(-10.), Some(-8.), Some(-2.)]
            )
        );
        assert!(kline(&minute, date, false).is_err());
        let daily = json!({"klines":["2026-12-01,0,0,0,-,NaN"]});
        assert_eq!(
            kline(&daily, date, false).unwrap(),
            (date.to_string(), [Some(0.), None, None])
        );
        assert!(kline(&daily, date.pred_opt().unwrap(), false).is_err());
    }

    #[test]
    fn snapshot_requires_both_exchanges_and_matching_dates() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let mut data = json!({"diff":[
            {"f12":"399001","f13":0,"f124":1796109534,"f62":-9,"f72":-4,"f66":"-"},
            {"f12":"000001","f13":1,"f124":1796109543,"f62":3,"f72":0,"f66":3}
        ]});
        assert_eq!(
            snapshot(&data, date).unwrap(),
            (
                "2026-12-01 15:18:54～15:19:03".to_owned(),
                [Some(-6.), Some(-4.), None]
            )
        );
        data["diff"][1]["f124"] = json!(1796109543 - 86400);
        assert!(snapshot(&data, date).is_err());
        data["diff"][1] = data["diff"][0].clone();
        assert!(snapshot(&data, date).is_err());
    }

    #[test]
    #[ignore = "calls the Eastmoney public service; set AF_FLOW_TEST_DATE on non-trading days"]
    fn live_aggregate_flow() {
        let today = chrono::Utc::now()
            .with_timezone(&FixedOffset::east_opt(8 * 3600).unwrap())
            .date_naive();
        let date = std::env::var("AF_FLOW_TEST_DATE")
            .ok()
            .map(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").unwrap())
            .unwrap_or(today);
        let value = fetch(date).unwrap();
        println!("{value}");
        assert_eq!(value["date"], date.to_string());
        assert_eq!(value["scope"], "沪深两市");
    }
}
