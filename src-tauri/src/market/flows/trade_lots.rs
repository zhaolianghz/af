use super::{cached, direct};
use crate::{
    model::{Kind, shanghai},
    source::Source,
    store::Store,
};
use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path, time::Duration};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Stock {
    pub symbol: String,
    pub name: String,
}

impl Stock {
    pub fn is_named_in(&self, text: &str) -> bool {
        if text.contains(&self.name) && !self.name.is_empty() && self.name != self.symbol {
            return true;
        }
        let Some((code, _)) = self.symbol.split_once('.') else {
            return false;
        };
        text.split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
            .map(|token| token.trim_matches('.'))
            .any(|token| token == code || token.eq_ignore_ascii_case(&self.symbol))
    }

    pub fn from_row(row: &Value) -> Option<Self> {
        let symbol = row["symbol"].as_str()?;
        let (code, exchange) = symbol.split_once('.')?;
        (code.len() == 6
            && code.bytes().all(|b| b.is_ascii_digit())
            && matches!(exchange, "SH" | "SZ" | "BJ"))
        .then(|| Self {
            symbol: symbol.into(),
            name: row["name"].as_str().unwrap_or(symbol).into(),
        })
    }

    // Recover identifiers for conversations saved before structured stock lists
    // were added; monetary amounts and percentages in old text are never parsed.
    pub fn in_answer(text: &str) -> Vec<Self> {
        let mut result = Vec::new();
        for line in text.lines() {
            let Some((name, tail)) = line.trim().split_once('（') else {
                continue;
            };
            let Some((symbol, _)) = tail.split_once('）') else {
                continue;
            };
            if !name.is_empty()
                && name.chars().count() <= 20
                && let Some(s) = Self::from_row(&json!({"name":name,"symbol":symbol}))
                && !result.iter().any(|r: &Self| r.symbol == s.symbol)
            {
                result.push(s);
            }
        }
        result
    }
}

fn observation(
    symbol: &str,
    date: NaiveDate,
    at: DateTime<chrono::FixedOffset>,
    source: &str,
    url: &Value,
    buy: u64,
    sell: Option<u64>,
) -> Option<Value> {
    (at.with_timezone(&shanghai()).date_naive() == date).then(|| {
        json!({"symbol":symbol,"date":date,"as_of":at.to_rfc3339(),
        "source":source,"url":url,"active_buy_lots":buy,"active_sell_lots":sell})
    })
}

fn eastmoney(agent: &ureq::Agent, stock: &Stock, date: NaiveDate) -> Option<Value> {
    let (code, exchange) = stock.symbol.split_once('.')?;
    let market = if exchange == "SH" { 1 } else { 0 };
    let url = format!(
        "https://push2.eastmoney.com/api/qt/stock/get?secid={market}.{code}&fields=f57,f58,f47,f49,f161,f86"
    );
    let payload: Value = agent
        .get(&url)
        .set("Referer", "https://quote.eastmoney.com/")
        .call()
        .ok()?
        .into_json()
        .ok()?;
    let row = &payload["data"];
    if payload["rc"] != 0 || row["f57"].as_str() != Some(code) {
        return None;
    }
    let stamp = DateTime::from_timestamp(row["f86"].as_i64()?, 0)?.with_timezone(&shanghai());
    // These field IDs belong to the single-security stock/get endpoint.
    let total = row["f47"].as_u64().filter(|n| *n > 0)?;
    let buy = row["f49"].as_u64().filter(|n| *n <= total)?;
    let sell = row["f161"].as_u64().filter(|n| *n <= total);
    observation(
        &stock.symbol,
        date,
        stamp,
        "东方财富",
        &json!(url),
        buy,
        sell,
    )
}

/// Enrich only the securities displayed to the user. Preserve the quote that
/// supplied each side count even if ranking prices came from another provider.
pub(super) fn collect(
    db: &Connection,
    dir: &Path,
    date: NaiveDate,
    stocks: &[Stock],
    quotes: &Value,
) -> Value {
    let mut found = BTreeMap::new();
    for row in quotes.as_array().into_iter().flatten() {
        if let (Some(id), Some(buy), Some(stamp), Some(source)) = (
            row["symbol"].as_str(),
            row["active_buy_lots"].as_u64(),
            row["as_of"].as_str(),
            row["source"].as_str(),
        ) && stocks.iter().any(|s| s.symbol == id)
            && let Ok(at) = DateTime::parse_from_rfc3339(stamp)
            && let Some(v) = observation(
                id,
                date,
                at,
                source,
                &row["url"],
                buy,
                row["active_sell_lots"].as_u64(),
            )
        {
            found.insert(id.to_owned(), v);
        }
    }
    if date == Utc::now().with_timezone(&shanghai()).date_naive() && found.len() < stocks.len() {
        let configs = Store::open(dir)
            .and_then(|s| s.universe_sources())
            .unwrap_or_default();
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(3))
            .build();
        for cfg in configs {
            let missing: Vec<_> = stocks
                .iter()
                .filter(|s| !found.contains_key(&s.symbol))
                .collect();
            if missing.is_empty() {
                break;
            }
            match cfg.kind {
                Kind::Tencent => {
                    let ids = missing.iter().map(|s| s.symbol.clone()).collect::<Vec<_>>();
                    if let Ok(rows) =
                        Source::new_at(&cfg, dir).and_then(|s| s.public_quote_batch(&ids, date))
                    {
                        for r in rows {
                            let at = r
                                .quote_ms
                                .and_then(DateTime::from_timestamp_millis)
                                .map(|t| t.with_timezone(&shanghai()));
                            if let (Some(buy), Some(at), Some((code, exchange))) = (
                                r.values.get("active_buy_lots"),
                                at,
                                r.symbol.split_once('.'),
                            ) && r.values.get("volume").is_some_and(|n| *n > 0.)
                                && let Some(v) = observation(
                                    &r.symbol,
                                    date,
                                    at,
                                    "腾讯行情",
                                    &json!(format!(
                                        "https://qt.gtimg.cn/q={}{code}",
                                        exchange.to_ascii_lowercase()
                                    )),
                                    *buy as u64,
                                    r.values.get("active_sell_lots").map(|n| *n as u64),
                                )
                            {
                                found.insert(r.symbol, v);
                            }
                        }
                    }
                }
                Kind::Eastmoney => {
                    for stock in missing {
                        if let Some(v) = eastmoney(&agent, stock, date) {
                            found.insert(stock.symbol.clone(), v);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let mut evidence = json!({});
    for stock in stocks {
        let series = format!("stock_trade_lots/{}", stock.symbol);
        if let Some(v) = found.remove(&stock.symbol) {
            evidence[&stock.symbol] = direct(db, &series, date, Ok(v), "");
        } else if let Some(v) = cached(db, &series, date)
            && v["symbol"] == stock.symbol
        {
            evidence[&stock.symbol] = v;
        }
    }
    evidence
}

pub(super) fn describe(evidence: &Value, symbol: &str) -> String {
    let obs = &evidence[symbol];
    let Some(buy) = obs["active_buy_lots"].as_u64() else {
        return "主动买入手数未取得".into();
    };
    let mut text = format!("主动买入 {buy} 手");
    if let Some(sell) = obs["active_sell_lots"].as_u64() {
        text.push_str(&format!("，主动卖出 {sell} 手"));
    }
    text.push_str(&format!(
        "（{}{}）",
        obs["source"].as_str().unwrap_or("行情"),
        if obs["cached"] == true {
            "同日缓存"
        } else {
            ""
        }
    ));
    text
}
