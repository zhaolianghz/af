mod activity;
mod aggregate;
pub(crate) mod leaders;
mod member_funds;
mod members;
mod report;
mod sectors;
mod trade_lots;

use anyhow::{Context, Result, ensure};
use chrono::{Datelike, Duration, NaiveDate, Utc};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(crate) use report::render;
const MARKET_PAGE: &str = "https://data.eastmoney.com/zjlx/dpzjlx.html";
const SECTOR_PAGE: &str = "https://vip.stock.finance.sina.com.cn/moneyflow/";
const CONNECT_RULE: &str =
    "https://www.sse.com.cn/aboutus/mediacenter/hotandd/c/c_20240412_10753188.shtml";

#[derive(Clone, Default, Deserialize, Serialize)]
pub(crate) struct FlowRequest {
    pub date: NaiveDate,
    #[serde(default)]
    pub market: bool,
    #[serde(default)]
    pub sectors: bool,
    #[serde(default)]
    pub northbound: bool,
    #[serde(default)]
    pub selling: bool,
    #[serde(default)]
    pub high_selling: bool,
    #[serde(default)]
    pub gross_in: bool,
    #[serde(default)]
    pub industry_question: Option<String>,
    #[serde(default)]
    pub industry_orders: bool,
    #[serde(default)]
    pub indirect: bool,
    #[serde(default)]
    pub limitation: Option<String>,
}

fn mentions(s: &str, words: &[&str]) -> bool {
    words.iter().any(|word| s.contains(word))
}

fn date_from_text(s: &str, today: NaiveDate) -> Result<Option<NaiveDate>> {
    // Parse a single day, including unpadded Chinese dates. Never substitute today for an invalid date.
    let normalized = s.replace(['年', '月', '/'], "-");
    for part in normalized.split(|c: char| !c.is_ascii_digit() && c != '-') {
        let part = part.trim_matches('-');
        let parts: Vec<_> = part.split('-').collect();
        if parts.len() == 3 || (parts.len() == 2 && s.contains('月')) {
            let raw = if parts.len() == 2 {
                format!("{}-{part}", today.year())
            } else {
                part.to_string()
            };
            return Ok(Some(
                NaiveDate::parse_from_str(&raw, "%Y-%m-%d").context("日期无效")?,
            ));
        }
    }
    Ok(if mentions(s, &["前天", "前日"]) {
        today.checked_sub_signed(Duration::days(2))
    } else if mentions(s, &["昨天", "昨日"]) {
        today.pred_opt()
    } else if mentions(s, &["今天", "今日", "当下", "现在", "最新", "实时"]) {
        Some(today)
    } else {
        None
    })
}

impl FlowRequest {
    pub fn detect(s: &str, prior: Option<&Self>, today: NaiveDate) -> Option<Self> {
        let sector = mentions(s, &["行业", "板块"]);
        let broad = mentions(s, &["市场", "大盘", "沪深", "两市", "A股", "A 股"]);
        let north = mentions(s, &["北向", "北上资金", "陆股通"]);
        let orders = mentions(s, &["主力", "大单", "超大单"]);
        let selling = mentions(
            s,
            &[
                "卖出",
                "卖得少",
                "卖得多",
                "流出多",
                "流出最多",
                "流出少",
                "流出最少",
                "卖盘",
                "抛压",
                "毛流出",
            ],
        );
        let flows = mentions(
            s,
            &[
                "资金走势",
                "资金流",
                "资金面",
                "资金动向",
                "资金走向",
                "资金往哪",
                "资金去",
                "净流入",
                "净流出",
                "净买入",
                "资金净额",
            ],
        );
        let proxy = mentions(s, &["侧面", "旁证", "间接", "量价"]);
        let followup = prior.is_some()
            && (sector
                || selling
                || proxy
                || mentions(
                    s,
                    &[
                        "哪里可以拿",
                        "哪里能查",
                        "数据来源",
                        "从哪里",
                        "昨天呢",
                        "今天呢",
                    ],
                ));
        if mentions(
            s,
            &[
                "回测",
                "/screen",
                "选股",
                "筛选股票",
                "我的资金",
                "我的账户",
                "我的持仓",
                "账户资金",
                "账户的资金",
                "我的仓位",
                "我账户",
                "美股",
                "港股",
                "港币",
                "南向",
                "ETF申购",
                "ETF赎回",
                "期货",
                "加密货币",
                ".SH",
                ".SZ",
                ".BJ",
                "个股",
                "这只股",
            ],
        ) || s
            .as_bytes()
            .windows(6)
            .any(|b| b.iter().all(u8::is_ascii_digit))
            || !(flows
                || north
                || orders && (broad || sector || mentions(s, &["流入", "流出"]))
                || sector && (selling || mentions(s, &["流入", "流出"]))
                || followup)
        {
            return None;
        }
        let scope_followup =
            followup && !sector && !north && !broad && !orders && !flows && !selling;
        let generic = !sector && !north && !orders && !selling;
        let mut req = if scope_followup {
            prior?.clone()
        } else {
            Self {
                market: broad || generic || orders && !sector,
                sectors: sector || generic || selling,
                northbound: north || generic,
                ..Self::default()
            }
        };
        req.indirect |= proxy;
        req.selling |= selling;
        req.high_selling |= mentions(
            s,
            &[
                "卖出多",
                "卖得多",
                "卖出最多",
                "卖出额最高",
                "流出多",
                "流出最多",
                "流出额最高",
            ],
        );
        req.gross_in |= selling
            || mentions(
                s,
                &[
                    "流入多",
                    "流入最多",
                    "流入额",
                    "流入总额",
                    "买入多",
                    "买入额",
                ],
            );
        if sector && !scope_followup {
            req.industry_question = Some(s.into());
        }
        req.industry_orders |= sector && orders;
        if mentions(
            s,
            &[
                "本周",
                "这周",
                "上周",
                "本月",
                "上月",
                "最近",
                "近几",
                "过去",
                "连续",
                "上一交易日",
                "上个交易日",
                "个交易日",
                "环比",
                "同比",
                "近五",
                "近三",
                "近5",
                "近3",
                "趋势图",
                "逐分钟",
                "分时走势",
            ],
        ) || (mentions(s, &["今天", "今日"]) && mentions(s, &["昨天", "昨日", "前天"]))
            || s.matches("月").count() > 1
            || s.matches('-').count() > 2
        {
            req.limitation = Some("当前资金流工具按单日取证。请指定一个日期（如 YYYY-MM-DD），区间趋势需要逐日同口径数据。".into());
        }
        if scope_followup
            && date_from_text(s, today).ok().flatten().is_some()
            && !s.contains("交易日")
        {
            req.limitation = None;
        }
        match date_from_text(s, today) {
            Ok(value) => {
                req.date = value
                    .or_else(|| prior.filter(|_| followup).map(|p| p.date))
                    .unwrap_or(today)
            }
            Err(_) => req.limitation = Some("无法识别交易日期，请使用 YYYY-MM-DD。".into()),
        }
        Some(req)
    }
}

fn direct(db: &Connection, name: &str, date: NaiveDate, fresh: Result<Value>, url: &str) -> Value {
    let day = date.to_string();
    let fresh = fresh.and_then(|v| {
        ensure!(v["date"].as_str() == Some(&day), "来源交易日不匹配");
        Ok(v)
    });
    match fresh {
        Ok(mut value) => {
            let checked = Utc::now()
                .with_timezone(&crate::model::shanghai())
                .to_rfc3339();
            value["retrieved_at"] = json!(checked);
            if let Ok(raw) = serde_json::to_string(&value) {
                let _ = db.execute(
                    "INSERT INTO fund_flow_cache (series,day,payload) VALUES (?1,?2,?3)
                     ON CONFLICT(series,day) DO UPDATE SET payload=excluded.payload",
                    params![name, day, raw],
                );
            }
            value
        }
        Err(err) => cached(db, name, date)
            .unwrap_or_else(|| json!({"unavailable":true,"reason":err.to_string(),"url":url})),
    }
}

fn cached(db: &Connection, name: &str, date: NaiveDate) -> Option<Value> {
    let day = date.to_string();
    let raw: String = db
        .query_row(
            "SELECT payload FROM fund_flow_cache WHERE series=?1 AND day=?2",
            params![name, day],
            |r| r.get(0),
        )
        .ok()?;
    let mut value: Value = serde_json::from_str(&raw).ok()?;
    if value["date"].as_str() != Some(&day) || !value["retrieved_at"].is_string() {
        return None;
    }
    value["cached"] = json!(true);
    Some(value)
}

pub(crate) fn collect(db: &Connection, req: &FlowRequest) -> Value {
    let mut evidence = json!({"request":req});
    if req.limitation.is_some() {
        return evidence;
    }
    let (market, sectors) = std::thread::scope(|scope| {
        let market = req
            .market
            .then(|| scope.spawn(|| aggregate::fetch(req.date)));
        let sectors = req.sectors.then(|| sectors::fetch(req.date));
        let market = market.map(|job| {
            job.join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("沪深数据请求中断")))
        });
        (market, sectors)
    });
    if let Some(result) = market {
        evidence["market"] = direct(db, "eastmoney_market", req.date, result, MARKET_PAGE);
    }
    if let Some(result) = sectors {
        evidence["sectors"] = direct(db, "sina_industry", req.date, result, SECTOR_PAGE);
    }
    if req.indirect
        || evidence["sectors"]["unavailable"] == true
        || evidence["market"]["unavailable"] == true
    {
        evidence["activity"] = activity::from_cache(db, req.date)
            .unwrap_or_else(|e| json!({"unavailable":true,"reason":e.to_string()}));
    }
    if req.northbound {
        evidence["northbound"] = json!({"source":"沪深港交易所","url":CONNECT_RULE,
            "daily_net_disclosed": if req.date >= NaiveDate::from_ymd_opt(2024,8,19).unwrap() {Some(false)} else {None}});
    }
    evidence
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_market_industry_account_and_followups_in_scope() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let general = FlowRequest::detect("今天的资金走势", None, today).unwrap();
        assert!(general.market && general.sectors && general.northbound);
        for prompt in [
            "我的资金走势",
            "回测主力策略",
            "600519 的资金流向",
            "那哪些板块呢",
            "美股市场资金走势",
        ] {
            assert!(
                FlowRequest::detect(prompt, None, today).is_none(),
                "{prompt}"
            );
        }
        let prev = FlowRequest::detect("11月30日沪深大盘主力资金流向", None, today).unwrap();
        let sectors =
            FlowRequest::detect("那哪些板块流入多、卖出少？", Some(&prev), today).unwrap();
        assert_eq!(sectors.date, today.pred_opt().unwrap());
        assert!(sectors.sectors && sectors.selling && !sectors.market && !sectors.northbound);
        assert!(
            FlowRequest::detect("本周的资金走势", None, today)
                .unwrap()
                .limitation
                .is_some()
        );
        assert!(
            FlowRequest::detect("2026-02-30 的资金走势", None, today)
                .unwrap()
                .limitation
                .is_some()
        );
    }

    #[test]
    fn same_day_provider_cache_cannot_fill_another_date() {
        let dir = tempfile::tempdir().unwrap();
        let market = crate::storage::MarketDb::open(dir.path()).unwrap();
        let db = &market.conn;
        let date = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let data = json!({"date":date,"source":"test","main_net_yuan":0});
        direct(db, "market", date, Ok(data.clone()), MARKET_PAGE);
        let recovered = direct(
            db,
            "market",
            date,
            Err(anyhow::anyhow!("disconnected")),
            MARKET_PAGE,
        );
        assert_eq!(recovered["main_net_yuan"], 0);
        assert_eq!(recovered["cached"], true);
        let other_day = direct(
            db,
            "market",
            date.pred_opt().unwrap(),
            Ok(data),
            MARKET_PAGE,
        );
        assert_eq!(other_day["unavailable"], true);
        assert!(other_day["main_net_yuan"].is_null());
    }

    #[test]
    fn inflows_outflows_and_order_size_have_distinct_evidence() {
        let facts = json!({"request":{"date":"2026-10-09","sectors":true,"selling":true,"industry_orders":true},
            "sectors":{"coverage":"测试覆盖 2 个行业","rows":[
                {"name":"甲","net_yuan":200000000,"gross_in_yuan":800000000,"gross_out_yuan":600000000},
                {"name":"乙","net_yuan":-100000000,"gross_in_yuan":100000000,"gross_out_yuan":200000000}]}});
        let output = render(&facts);
        assert!(output.contains("净流入居前：甲 2.00") && output.contains("流入总额最高：甲 8.00"));
        assert!(output.contains("主动卖出总额最低：乙 2.00"));
        assert!(output.contains("没有按订单规模分拆"));
        assert!(output.contains("甲（流入 8.00、卖出 6.00、卖出占比 42.9%）"));
        let mut incomplete = facts;
        for row in incomplete["sectors"]["rows"].as_array_mut().unwrap() {
            row.as_object_mut().unwrap().remove("gross_out_yuan");
        }
        assert!(render(&incomplete).contains("主动卖出总额最低：缺少单边成交金额"));
    }
}
