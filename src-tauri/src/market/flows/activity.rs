use anyhow::Result;
use chrono::{Datelike, Days, NaiveDate, Weekday};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Default)]
struct Breadth {
    symbols: usize,
    advancers: usize,
    decliners: usize,
    shares: f64,
}

impl Breadth {
    fn add(&mut self, close: f64, previous: f64, volume: f64) {
        self.symbols += 1;
        self.advancers += usize::from(close > previous);
        self.decliners += usize::from(close < previous);
        self.shares += volume;
    }

    fn row(&self, name: &str, group: &str) -> Value {
        json!({
            "name":name, "group":group, "symbol_count":self.symbols,
            "advancers":self.advancers, "decliners":self.decliners,
            "unchanged":self.symbols - self.advancers - self.decliners,
            "volume_shares":self.shares, "amount_yuan":null
        })
    }
}

pub(crate) fn from_cache(db: &Connection, date: NaiveDate) -> Result<Value> {
    // Require a common immediately preceding weekday. A missing holiday or suspension
    // bar must never silently turn a multi-session move into a single-day move.
    let baseline = match date.weekday() {
        Weekday::Sat | Weekday::Sun => None,
        Weekday::Mon => date.checked_sub_days(Days::new(3)),
        _ => date.pred_opt(),
    };
    let mut totals = Breadth::default();
    let mut groups = BTreeMap::<String, Breadth>::new();
    let mut on_date = 0;
    let mut labeled = 0;
    if let Some(previous_day) = baseline {
        let mut stmt = db.prepare(
            "WITH traded AS (
                 SELECT symbol, day, close, volume FROM bars_1d
                 WHERE day IN (?1,?2)
                   AND typeof(close) IN ('real','integer') AND close > 0 AND close <= ?3
                   AND typeof(volume) IN ('real','integer') AND volume > 0 AND volume <= ?3
             )
             SELECT i.industry, b.close, b.volume, p.close
             FROM traded b
             LEFT JOIN instruments i ON i.symbol = b.symbol
             LEFT JOIN traded p ON p.symbol = b.symbol AND p.day = ?2
             WHERE b.day = ?1 AND b.symbol GLOB '[0-9][0-9][0-9][0-9][0-9][0-9].??'
               AND ((substr(b.symbol,8)='SH' AND substr(b.symbol,1,3) IN ('600','601','603','605','688','689'))
                 OR (substr(b.symbol,8)='SZ' AND substr(b.symbol,1,2) IN ('00','30'))
                 OR (substr(b.symbol,8)='BJ' AND (substr(b.symbol,1,3)='920'
                      OR (?1 < '2025-10-09' AND substr(b.symbol,1,1) IN ('4','8')))))
               AND b.symbol NOT IN ('600001.SH','830001.BJ')
               AND NOT EXISTS (
                   SELECT 1 FROM market_calendars c, json_each(c.days) d
                   WHERE c.source IN ('offline_sample','test_fixture') AND d.value IN (?1,?2)
               )",
        )?;
        let mut bars = stmt.query(params![
            date.to_string(),
            previous_day.to_string(),
            f64::MAX
        ])?;
        while let Some(bar) = bars.next()? {
            let close: f64 = bar.get(1)?;
            let volume: f64 = bar.get(2)?;
            on_date += 1;
            let Some(previous) = bar.get::<_, Option<f64>>(3)? else {
                continue;
            };
            totals.add(close, previous, volume);
            let label: Option<String> = bar.get(0)?;
            if let Some(label) = label.as_deref().map(str::trim)
                && !matches!(label, "" | "-" | "--" | "未知" | "未分类")
            {
                groups
                    .entry(label.to_owned())
                    .or_default()
                    .add(close, previous, volume);
                labeled += 1;
            }
        }
    }
    let mut rows = Vec::new();
    if totals.symbols > 0 {
        rows.push(totals.row("本地可比样本合计", "sample"));
        rows.extend(
            groups
                .iter()
                .map(|(name, group)| group.row(name, "cached_board")),
        );
    }
    Ok(json!({
        "date":date.to_string(), "source":"本地行情缓存（market.sqlite / bars_1d）",
        "scope":"沪深北 A 股缓存样本，涨跌按两日缓存价格比较。分组使用当前缓存的板块标签（含行业或概念）。成交量单位为股。",
        "comparison_date":baseline.map(|d| d.to_string()),
        "coverage":{"traded_symbols_on_date":on_date,"comparable_symbols":totals.symbols,
            "symbols_with_board_label":labeled},
        "rows":rows
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_only_the_same_two_traded_dates_and_counts_unlabeled_stocks() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE instruments(symbol TEXT PRIMARY KEY,industry TEXT);
             CREATE TABLE bars_1d(symbol TEXT,day TEXT,close REAL,volume REAL,turnover REAL, PRIMARY KEY(symbol,day));
             CREATE TABLE market_calendars(source TEXT,days TEXT);
             INSERT INTO instruments VALUES ('600000.SH','银行'), ('000001.SZ','--');
             INSERT INTO bars_1d VALUES
             ('600000.SH','2026-11-27',10,100,1.1),('600000.SH','2026-11-30',11,200,2.1),
             ('000001.SZ','2026-11-27',10,100,1.1),('000001.SZ','2026-11-30',9,400,4.1),
             ('920001.BJ','2026-11-27',9,100,1.1),('920001.BJ','2026-11-30',9,410,4.1),
             ('600036.SH','2026-11-26',10,100,1.1),('600036.SH','2026-11-30',12,150,3.1),
             ('600111.SH','2026-11-27',10,100,1.1),('600111.SH','2026-11-30',10,0,0),
             ('000001.SH','2026-11-27',10,100,1.1),('000001.SH','2026-11-30',12,150,3.1);"
        ).unwrap();
        let date = "2026-11-30".parse().unwrap();
        let result = from_cache(&db, date).unwrap();
        assert_eq!(result["comparison_date"], "2026-11-27");
        assert_eq!(
            result["coverage"],
            json!({"traded_symbols_on_date":4,"comparable_symbols":3,"symbols_with_board_label":1})
        );
        let rows = result["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["advancers"], 1);
        assert_eq!(rows[0]["decliners"], 1);
        assert_eq!(rows[0]["unchanged"], 1);
        assert_eq!(rows[0]["volume_shares"], 1010.);
        assert!(rows[0]["amount_yuan"].is_null());
        assert_eq!(rows[1]["name"], "银行");
        assert_eq!(rows[1]["symbol_count"], 1);

        db.execute(
            "INSERT INTO market_calendars VALUES ('test_fixture','[\"2026-11-27\"]')",
            [],
        )
        .unwrap();
        assert_eq!(from_cache(&db, date).unwrap()["rows"], json!([]));
        assert_eq!(
            from_cache(&db, "2026-12-01".parse().unwrap()).unwrap()["rows"],
            json!([])
        );
    }
}
