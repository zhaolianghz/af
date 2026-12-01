use anyhow::{Context, Result};
use chrono::{Datelike, Duration as ChronoDuration, NaiveDate};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::{fs, path::Path, time::Duration};

pub struct MarketDb {
    pub conn: Connection,
}

impl MarketDb {
    pub fn open(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir)?;
        let db_path = dir.join("market.sqlite");
        let conn = Connection::open(&db_path)
            .with_context(|| format!("无法打开 market.sqlite: {}", db_path.display()))?;

        conn.busy_timeout(Duration::from_secs(8))?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA foreign_keys=ON;
             PRAGMA synchronous=NORMAL;",
        )?;

        Self::init_schema(&conn)?;
        if conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM market_calendars WHERE source='offline_sample')",
            [],
            |r| r.get::<_, bool>(0),
        )? {
            process_legacy_sample(&conn, true)?;
        }
        if !conn.query_row("SELECT EXISTS (SELECT 1 FROM instruments)", [], |r| {
            r.get::<_, bool>(0)
        })? {
            conn.execute_batch("INSERT OR IGNORE INTO instruments (symbol, name, exchange, industry) VALUES
                ('600519.SH','贵州茅台','SH','白酒消费'), ('603728.SH','鸣志电器','SH','人形机器人'),
                ('688012.SH','中微公司','SH','半导体设备'), ('300308.SZ','中际旭创','SZ','AI算力CPO'),
                ('000001.SZ','平安银行','SZ','银行金融'), ('000858.SZ','五粮液','SZ','白酒消费')")?;
        }
        Ok(Self { conn })
    }

    pub fn init_schema(conn: &Connection) -> Result<()> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS market_calendars (
                source TEXT PRIMARY KEY,
                asof TEXT NOT NULL,
                days TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS instruments (
                symbol TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                exchange TEXT NOT NULL,
                industry TEXT,
                is_st INTEGER DEFAULT 0,
                list_date TEXT
            );

            CREATE TABLE IF NOT EXISTS bars_1d (
                symbol TEXT,
                day TEXT,
                open REAL,
                high REAL,
                low REAL,
                close REAL,
                volume REAL,
                turnover REAL,
                PRIMARY KEY(symbol, day)
            );

            CREATE TABLE IF NOT EXISTS bars_intraday (
                symbol TEXT,
                period TEXT,
                timestamp TEXT,
                open REAL,
                high REAL,
                low REAL,
                close REAL,
                volume REAL,
                turnover REAL,
                PRIMARY KEY(symbol, period, timestamp)
            );

            CREATE TABLE IF NOT EXISTS fund_flow_cache (
                series TEXT NOT NULL,
                day TEXT NOT NULL,
                payload TEXT NOT NULL,
                PRIMARY KEY(series, day)
            );

            CREATE TABLE IF NOT EXISTS desk_sector_snapshot (
                id INTEGER PRIMARY KEY CHECK(id = 1),
                as_of INTEGER NOT NULL,
                payload TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS adjust_factors (
                symbol TEXT,
                day TEXT,
                factor REAL NOT NULL,
                PRIMARY KEY(symbol, day)
            );",
        )?;
        Ok(())
    }

    pub fn save_calendar(&self, source: &str, asof: &str, days: &[String]) -> Result<()> {
        self.conn.execute(
            "INSERT INTO market_calendars (source, asof, days) VALUES (?1, ?2, ?3)
             ON CONFLICT(source) DO UPDATE SET asof=excluded.asof, days=excluded.days",
            params![source, asof, serde_json::to_string(days)?],
        )?;
        Ok(())
    }

    pub fn get_calendar(&self, source: &str) -> Result<Option<Vec<String>>> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT days FROM market_calendars WHERE source=?1",
                params![source],
                |r| r.get(0),
            )
            .optional()?;
        raw.map(|s| Ok(serde_json::from_str(&s)?)).transpose()
    }

    pub fn save_bars_1d(
        &self,
        symbol: &str,
        bars: &[(String, f64, f64, f64, f64, f64, f64)],
    ) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO bars_1d (symbol, day, open, high, low, close, volume, turnover)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(symbol, day) DO UPDATE SET
                   open=excluded.open, high=excluded.high, low=excluded.low,
                   close=excluded.close, volume=excluded.volume, turnover=excluded.turnover",
            )?;
            for (day, open, high, low, close, vol, turnover) in bars {
                stmt.execute(params![symbol, day, open, high, low, close, vol, turnover])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_bars_1d(&self, symbol: &str, start_day: &str, end_day: &str) -> Result<Vec<Value>> {
        let mut stmt = self.conn.prepare(
            "SELECT day, open, high, low, close, volume, turnover FROM bars_1d
             WHERE symbol = ?1 AND day >= ?2 AND day <= ?3 ORDER BY day ASC",
        )?;
        let rows = stmt.query_map(params![symbol, start_day, end_day], |r| {
            Ok(json!({
                "time": r.get::<_, String>(0)?,
                "date": r.get::<_, String>(0)?,
                "open": r.get::<_, f64>(1)?,
                "high": r.get::<_, f64>(2)?,
                "low": r.get::<_, f64>(3)?,
                "close": r.get::<_, f64>(4)?,
                "volume": r.get::<_, f64>(5)?,
                "turnover": r.get::<_, f64>(6)?,
            }))
        })?;
        let mut res = Vec::new();
        for r in rows {
            res.push(r?);
        }
        Ok(res)
    }

    pub fn list_instruments(&self) -> Result<Vec<Value>> {
        let mut stmt = self.conn.prepare(
            "SELECT symbol, name, exchange, COALESCE(industry,''), is_st FROM instruments ORDER BY symbol ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(json!({
                "symbol": r.get::<_, String>(0)?,
                "name": r.get::<_, String>(1)?,
                "exchange": r.get::<_, String>(2)?,
                "industry": r.get::<_, String>(3)?,
                "is_st": r.get::<_, i64>(4)? != 0,
            }))
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn search_instruments(&self, query: &str, limit: usize) -> Result<Vec<Value>> {
        let q = query.trim();
        let lim = limit.clamp(1, 30) as i64;
        let mut out = Vec::new();
        if q.is_empty() {
            let mut stmt = self.conn.prepare(
                "SELECT i.symbol, i.name, COALESCE(i.industry, '')
                 FROM instruments i
                 WHERE EXISTS (SELECT 1 FROM bars_1d b WHERE b.symbol = i.symbol)
                 ORDER BY i.symbol ASC
                 LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![lim], |r| {
                Ok(json!({
                    "symbol": r.get::<_, String>(0)?,
                    "name": r.get::<_, String>(1)?,
                    "industry": r.get::<_, String>(2)?,
                }))
            })?;
            for r in rows {
                out.push(r?);
            }
            return Ok(out);
        }
        let like_any = format!("%{q}%");
        let like_prefix = format!("{q}%");
        let mut stmt = self.conn.prepare(
            "SELECT symbol, name, COALESCE(industry, '')
             FROM instruments
             WHERE symbol LIKE ?1 OR name LIKE ?1
             ORDER BY CASE WHEN symbol LIKE ?2 OR name LIKE ?2 THEN 0 ELSE 1 END,
                      length(name) ASC, symbol ASC
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![like_any, like_prefix, lim], |r| {
            Ok(json!({
                "symbol": r.get::<_, String>(0)?,
                "name": r.get::<_, String>(1)?,
                "industry": r.get::<_, String>(2)?,
            }))
        })?;
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn purge_intraday_before(&self, keep_days: usize) -> Result<usize> {
        let count: i64 = self
            .conn
            .query_row("SELECT count(*) FROM bars_intraday", [], |r| r.get(0))?;
        let deleted = if count > (keep_days * 480) as i64 {
            self.conn.execute(
                "DELETE FROM bars_intraday WHERE timestamp < datetime('now', ?1)",
                params![format!("-{} days", keep_days)],
            )?
        } else {
            0
        };
        Ok(deleted)
    }

    /// Upserts a full-market universe snapshot (instruments + latest 1d bars) into `market.sqlite`.
    pub fn upsert_universe_snapshot(
        &self,
        universe: &crate::ai_pick::Universe,
    ) -> Result<(usize, String)> {
        let fallback_day = chrono::Utc::now()
            .with_timezone(&crate::model::shanghai())
            .date_naive()
            .format("%Y-%m-%d")
            .to_string();
        let tx = self.conn.unchecked_transaction()?;
        let mut synced = 0usize;
        {
            let mut ins_inst = tx.prepare_cached(
                "INSERT INTO instruments (symbol, name, exchange, industry, is_st, list_date)
                 VALUES (?1, ?2, ?3, COALESCE((SELECT industry FROM instruments WHERE symbol=?1), ''), ?4, COALESCE((SELECT list_date FROM instruments WHERE symbol=?1), '2020-01-01'))
                 ON CONFLICT(symbol) DO UPDATE SET
                   name=excluded.name,
                   exchange=excluded.exchange,
                   is_st=excluded.is_st",
            )?;
            let mut ins_bar = tx.prepare_cached(
                "INSERT INTO bars_1d (symbol, day, open, high, low, close, volume, turnover)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(symbol, day) DO UPDATE SET
                   open=excluded.open, high=excluded.high, low=excluded.low,
                   close=excluded.close, volume=excluded.volume, turnover=excluded.turnover",
            )?;
            for row in &universe.rows {
                let exchange = row.symbol.split('.').nth(1).unwrap_or("SH");
                let name = row.name.as_deref().unwrap_or(&row.symbol);
                let is_st = if name.contains("ST") { 1 } else { 0 };
                ins_inst.execute(params![row.symbol, name, exchange, is_st])?;

                if let Some(close) = row.values.get("last_price").copied().filter(|v| *v > 0.0) {
                    let open = row.values.get("open_price").copied().unwrap_or(close);
                    let high = row
                        .values
                        .get("high_price")
                        .copied()
                        .unwrap_or(close.max(open));
                    let low = row
                        .values
                        .get("low_price")
                        .copied()
                        .unwrap_or(close.min(open));
                    let volume = row.values.get("volume").copied().unwrap_or(0.0);
                    let turnover = row.values.get("turnover").copied().unwrap_or(0.0);
                    let day = row
                        .quote_ms
                        .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis)
                        .map(|dt| {
                            dt.with_timezone(&crate::model::shanghai())
                                .date_naive()
                                .format("%Y-%m-%d")
                                .to_string()
                        })
                        .unwrap_or_else(|| fallback_day.clone());
                    ins_bar.execute(params![
                        row.symbol, day, open, high, low, close, volume, turnover
                    ])?;
                    synced += 1;
                }
            }
        }
        tx.commit()?;
        Ok((synced, fallback_day))
    }
}

fn tencent_ticker(symbol: &str) -> Option<String> {
    let (code, ex) = symbol.split_once('.')?;
    let prefix = match ex {
        "SH" => "sh",
        "SZ" => "sz",
        "BJ" => "bj",
        _ => return None,
    };
    Some(format!("{prefix}{code}"))
}

type DailyBarTuple = (String, f64, f64, f64, f64, f64, f64);

fn fetch_tencent_fqkline_url(
    base_url: &str,
    symbol: &str,
    days: usize,
) -> Option<Vec<DailyBarTuple>> {
    let ticker = tencent_ticker(symbol)?;
    let param = format!("{ticker},day,,,{days},qfq");
    let resp = ureq::get(base_url)
        .query("param", &param)
        .timeout(Duration::from_secs(6))
        .call()
        .ok()?;
    let parsed: Value = resp.into_json().ok()?;
    if parsed["code"].as_i64() != Some(0) {
        return None;
    }
    let node = &parsed["data"][&ticker];
    let arr = node["qfqday"]
        .as_array()
        .or_else(|| node["day"].as_array())?;
    let mut out = Vec::with_capacity(arr.len());
    for row in arr {
        let Some(f) = row.as_array() else {
            continue;
        };
        if f.len() < 6 {
            continue;
        }
        let Some(day) = f[0].as_str() else {
            continue;
        };
        let p = |v: &Value| {
            v.as_str()
                .and_then(|s| s.parse::<f64>().ok())
                .or_else(|| v.as_f64())
        };
        let (Some(open), Some(close), Some(high), Some(low), Some(lots)) =
            (p(&f[1]), p(&f[2]), p(&f[3]), p(&f[4]), p(&f[5]))
        else {
            continue;
        };
        if close > 0.0 && high >= low {
            out.push((day.to_string(), open, high, low, close, lots * 100.0, 0.0));
        }
    }
    (!out.is_empty()).then_some(out)
}

fn fetch_eastmoney_daily_klines(symbol: &str, days: usize) -> Option<Vec<DailyBarTuple>> {
    let (code, ex) = symbol.split_once('.')?;
    let market = if ex == "SH" { "1" } else { "0" };
    let secid = format!("{market}.{code}");
    let lmt = days.clamp(5, 240).to_string();
    let resp = ureq::get("https://push2his.eastmoney.com/api/qt/stock/kline/get")
        .query("secid", &secid)
        .query("fields1", "f1,f2,f3,f4,f5,f6")
        .query("fields2", "f51,f52,f53,f54,f55,f56,f57,f61")
        .query("klt", "101")
        .query("fqt", "1")
        .query("end", "20500101")
        .query("lmt", &lmt)
        .timeout(Duration::from_secs(6))
        .call()
        .ok()?;
    let parsed: Value = resp.into_json().ok()?;
    let arr = parsed["data"]["klines"].as_array()?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(line) = item.as_str() else {
            continue;
        };
        let f: Vec<&str> = line.split(',').collect();
        if f.len() < 6 {
            continue;
        }
        let Ok(open) = f[1].parse::<f64>() else {
            continue;
        };
        let Ok(close) = f[2].parse::<f64>() else {
            continue;
        };
        let Ok(high) = f[3].parse::<f64>() else {
            continue;
        };
        let Ok(low) = f[4].parse::<f64>() else {
            continue;
        };
        let Ok(lots) = f[5].parse::<f64>() else {
            continue;
        };
        let turnover = f.get(7).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
        if close > 0.0 && high >= low {
            out.push((
                f[0].to_string(),
                open,
                high,
                low,
                close,
                lots * 100.0,
                turnover,
            ));
        }
    }
    (!out.is_empty()).then_some(out)
}

fn fetch_single_tencent_klines(symbol: &str, days: usize) -> Option<Vec<DailyBarTuple>> {
    fetch_tencent_fqkline_url(
        "https://ifzq.gtimg.cn/appstock/app/fqkline/get",
        symbol,
        days,
    )
    .or_else(|| fetch_eastmoney_daily_klines(symbol, days))
    .or_else(|| {
        fetch_tencent_fqkline_url(
            "https://web.ifzq.gtimg.cn/appstock/app/fqkline/get",
            symbol,
            days,
        )
    })
}

/// Refreshes today's live intraday quote bars in `bars_1d` via Tencent batch `qt.gtimg.cn` feed.
pub fn refresh_live_quotes_batch(conn: &Connection, symbols: &[String]) -> usize {
    fetch_and_cache_quotes(conn, symbols).len()
}

fn parse_snapshot(
    line: &str,
    tickers: &std::collections::HashMap<String, String>,
) -> Option<crate::market::MarketQuote> {
    let (lhs, rhs) = line.split_once("=\"")?;
    let symbol = tickers.get(lhs.trim().strip_prefix("v_")?)?.clone();
    let fields: Vec<_> = rhs
        .trim_end_matches(['"', ';', '\r', '\n'])
        .split('~')
        .collect();
    let number = |idx: usize| {
        fields
            .get(idx)?
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
    };
    let positive = |idx| number(idx).filter(|v| *v > 0.0);
    let last = positive(3)?;
    let close_prev = positive(4)?;
    let time =
        chrono::NaiveDateTime::parse_from_str(fields.get(30)?.trim(), "%Y%m%d%H%M%S").ok()?;
    Some(crate::market::MarketQuote {
        symbol,
        name: None,
        last,
        close_prev,
        open: positive(5)?,
        high: positive(33)?,
        low: positive(34)?,
        volume: number(6)? * 100.0,
        turnover: number(38).unwrap_or(0.0),
        pct_chg: ((last - close_prev) / close_prev * 10000.0).round() / 100.0,
        time: time.format("%Y-%m-%d %H:%M:%S").to_string(),
    })
}

pub(crate) fn fetch_and_cache_quotes(
    conn: &Connection,
    symbols: &[String],
) -> Vec<crate::market::MarketQuote> {
    let mut quotes = Vec::new();
    if cfg!(test) || symbols.is_empty() {
        return quotes;
    }
    for chunk in symbols.chunks(40) {
        let tickers: std::collections::HashMap<_, _> = chunk
            .iter()
            .filter_map(|s| Some((tencent_ticker(s)?, s.clone())))
            .collect();
        if tickers.is_empty() {
            continue;
        }
        let url = format!(
            "https://qt.gtimg.cn/q={}",
            tickers.keys().cloned().collect::<Vec<_>>().join(",")
        );
        let Ok(resp) = ureq::get(&url).timeout(Duration::from_secs(4)).call() else {
            continue;
        };
        let mut bytes = Vec::new();
        if std::io::Read::read_to_end(&mut resp.into_reader(), &mut bytes).is_err() {
            continue;
        }
        quotes.extend(
            String::from_utf8_lossy(&bytes)
                .lines()
                .filter_map(|line| parse_snapshot(line, &tickers)),
        );
    }
    let Ok(tx) = conn.unchecked_transaction() else {
        return quotes;
    };
    for quote in &mut quotes {
        quote.name = tx
            .query_row(
                "SELECT name FROM instruments WHERE symbol=?1",
                [&quote.symbol],
                |r| r.get(0),
            )
            .ok();
        let _ = tx.execute(
            "INSERT INTO bars_1d (symbol, day, open, high, low, close, volume, turnover) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(symbol, day) DO UPDATE SET open=excluded.open, high=excluded.high, low=excluded.low, close=excluded.close, volume=excluded.volume, turnover=excluded.turnover",
            params![quote.symbol, &quote.time[..10], quote.open, quote.high, quote.low, quote.last, quote.volume, quote.turnover],
        );
    }
    let _ = tx.commit();
    quotes
}

pub fn resolve_instrument_symbol(conn: &Connection, raw: &str) -> Result<String> {
    let q = raw.trim();
    if q.is_empty() {
        anyhow::bail!("请输入股票名称或代码（如 四川长虹 / 600839.SH）");
    }
    let up = q.to_uppercase();
    if let Ok(sym) = conn.query_row(
        "SELECT symbol FROM instruments WHERE symbol = ?1 LIMIT 1",
        params![up],
        |r| r.get::<_, String>(0),
    ) {
        return Ok(sym);
    }
    let is_suffixed = up.len() == 9
        && up.as_bytes().get(6) == Some(&b'.')
        && up[..6].bytes().all(|b| b.is_ascii_digit())
        && matches!(&up[7..], "SH" | "SZ" | "BJ");
    if is_suffixed {
        return Ok(up);
    }
    if let Ok(sym) = conn.query_row(
        "SELECT symbol FROM instruments WHERE trim(name) = ?1 LIMIT 1",
        params![q],
        |r| r.get::<_, String>(0),
    ) {
        return Ok(sym);
    }
    if q.len() == 6 && q.bytes().all(|b| b.is_ascii_digit()) {
        if let Ok(sym) = conn.query_row(
            "SELECT symbol FROM instruments WHERE symbol LIKE ?1 LIMIT 1",
            params![format!("{q}.%")],
            |r| r.get::<_, String>(0),
        ) {
            return Ok(sym);
        }
        let ex = if q.starts_with('4') || q.starts_with('8') || q.starts_with("92") {
            "BJ"
        } else if q.starts_with('6') || q.starts_with('9') {
            "SH"
        } else {
            "SZ"
        };
        return Ok(format!("{q}.{ex}"));
    }
    if let Ok(sym) = conn.query_row(
        "SELECT symbol FROM instruments WHERE name LIKE ?1 ORDER BY length(name) ASC, symbol ASC LIMIT 1",
        params![format!("%{q}%")],
        |r| r.get::<_, String>(0),
    ) {
        return Ok(sym);
    }
    anyhow::bail!("未在行情库中找到「{q}」，请输入股票名称或 6 位代码（如 四川长虹 / 600839.SH）")
}

pub(super) fn write_tencent_bars(
    conn: &Connection,
    items: Vec<(String, Vec<DailyBarTuple>)>,
) -> usize {
    if items.is_empty() {
        return 0;
    }
    let Ok(tx) = conn.unchecked_transaction() else {
        return 0;
    };
    let mut updated = 0usize;
    {
        let Ok(mut ins_inst) = tx.prepare_cached(
            "INSERT OR IGNORE INTO instruments (symbol, name, exchange, industry, is_st, list_date)
             VALUES (?1, ?1, ?2, '', 0, '2020-01-01')",
        ) else {
            return 0;
        };
        let Ok(mut ins_bar) = tx.prepare_cached(
            "INSERT INTO bars_1d (symbol, day, open, high, low, close, volume, turnover)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(symbol, day) DO UPDATE SET
               open=excluded.open, high=excluded.high, low=excluded.low,
               close=excluded.close, volume=excluded.volume, turnover=excluded.turnover",
        ) else {
            return 0;
        };
        for (sym, bars) in items {
            if bars.is_empty() {
                continue;
            }
            let ex = sym.split('.').nth(1).unwrap_or("SH");
            let _ = ins_inst.execute(params![sym, ex]);
            for (day, open, high, low, close, vol, turnover) in bars {
                let _ = ins_bar.execute(params![sym, day, open, high, low, close, vol, turnover]);
            }
            updated += 1;
        }
    }
    let _ = tx.commit();
    updated
}

pub fn refresh_symbol_daily_from_tencent(conn: &Connection, symbol: &str, days: usize) -> usize {
    if cfg!(test) {
        return 0;
    }
    let Some(bars) = fetch_single_tencent_klines(symbol, days) else {
        return 0;
    };
    write_tencent_bars(conn, vec![(symbol.to_string(), bars)])
}

pub fn hydrate_intraday_from_tencent(conn: &Connection, symbol: &str, period: &str) -> usize {
    if cfg!(test) {
        return 0;
    }
    let (m_key, store_period) = match period {
        "1m" => ("m1", "1m"),
        "5m" | "5d" => ("m5", "5m"),
        "15m" => ("m15", "15m"),
        "60m" => ("m60", "60m"),
        _ => return 0,
    };
    let Some(ticker) = tencent_ticker(symbol) else {
        return 0;
    };
    let count = match period {
        "1m" | "5m" | "5d" | "15m" | "60m" => 800,
        _ => 120,
    };
    let param = format!("{ticker},{m_key},,{count}");
    let Ok(resp) = ureq::get("https://ifzq.gtimg.cn/appstock/app/kline/mkline")
        .query("param", &param)
        .timeout(Duration::from_secs(6))
        .call()
    else {
        return 0;
    };
    let Ok(parsed) = resp.into_json::<Value>() else {
        return 0;
    };
    if parsed["code"].as_i64() != Some(0) {
        return 0;
    }
    let Some(arr) = parsed["data"][&ticker][m_key].as_array() else {
        return 0;
    };
    let p = |v: &Value| {
        v.as_str()
            .and_then(|s| s.parse::<f64>().ok())
            .or_else(|| v.as_f64())
    };
    let mut bars = Vec::with_capacity(arr.len());
    for row in arr {
        let Some(f) = row.as_array() else {
            continue;
        };
        if f.len() < 6 {
            continue;
        }
        let Some(raw_ts) = f[0].as_str() else {
            continue;
        };
        if raw_ts.len() < 12 {
            continue;
        }
        let ts = format!(
            "{}-{}-{} {}:{}",
            &raw_ts[0..4],
            &raw_ts[4..6],
            &raw_ts[6..8],
            &raw_ts[8..10],
            &raw_ts[10..12]
        );
        let (Some(open), Some(close), Some(high), Some(low), Some(lots)) =
            (p(&f[1]), p(&f[2]), p(&f[3]), p(&f[4]), p(&f[5]))
        else {
            continue;
        };
        let turnover = f.get(7).and_then(p).unwrap_or(0.0);
        if close > 0.0 && high >= low {
            bars.push((ts, open, high, low, close, lots * 100.0, turnover));
        }
    }
    upsert_intraday_bars(conn, symbol, store_period, &bars)
}

/// Incrementally upserts intraday OHLCV bars while preserving older cached history before `min_ts`.
pub fn upsert_intraday_bars(
    conn: &Connection,
    symbol: &str,
    store_period: &str,
    bars: &[(String, f64, f64, f64, f64, f64, f64)],
) -> usize {
    let Some(min_ts) = bars.iter().map(|b| b.0.as_str()).min() else {
        return 0;
    };
    let Ok(tx) = conn.unchecked_transaction() else {
        return 0;
    };
    // Replace only within the newly fetched window so older historical days remain scrollable locally
    let _ = tx.execute(
        "DELETE FROM bars_intraday WHERE symbol = ?1 AND period = ?2 AND timestamp >= ?3",
        params![symbol, store_period, min_ts],
    );
    let mut written = 0usize;
    if let Ok(mut ins) = tx.prepare_cached(
        "INSERT OR REPLACE INTO bars_intraday (symbol, period, timestamp, open, high, low, close, volume, turnover)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    ) {
        for (ts, open, high, low, close, vol, turnover) in bars {
            if ins
                .execute(params![symbol, store_period, ts, open, high, low, close, vol, turnover])
                .is_ok()
            {
                written += 1;
            }
        }
    }
    let _ = tx.commit();
    written
}

/// Result summary of active pool incremental + backfill sync.
#[derive(Debug, Clone, Copy, Default)]
pub struct ActivePoolSyncReport {
    pub pool_size: usize,
    pub incremental_updated: usize,
    pub full_backfilled: usize,
}

fn fetch_bars_batch(conn: &Connection, symbols: &[String], days: usize) -> usize {
    if cfg!(test) || symbols.is_empty() {
        return 0;
    }
    let fetched: std::sync::Mutex<Vec<(String, Vec<DailyBarTuple>)>> =
        std::sync::Mutex::new(Vec::new());
    for chunk in symbols.chunks(12) {
        std::thread::scope(|s| {
            for sym in chunk {
                s.spawn(|| {
                    if let Some(bars) = fetch_single_tencent_klines(sym, days)
                        && let Ok(mut guard) = fetched.lock()
                    {
                        guard.push((sym.clone(), bars));
                    }
                });
            }
        });
    }
    let Ok(items) = fetched.into_inner() else {
        return 0;
    };
    write_tencent_bars(conn, items)
}

/// Ensures `bars_1d` has up to `days` (e.g. 90) of real daily OHLCV bars from Tencent for missing/short
/// symbols, while using a fast 5-day incremental slice for symbols that only lag recent days.
pub fn hydrate_bars_from_tencent(conn: &Connection, symbols: &[String], days: usize) -> usize {
    if cfg!(test) || symbols.is_empty() {
        return 0;
    }
    let global_latest: Option<String> = conn
        .query_row("SELECT MAX(day) FROM bars_1d", [], |r| r.get(0))
        .ok()
        .flatten();
    let mut needs_full = Vec::new();
    let mut needs_incremental = Vec::new();
    for sym in symbols {
        let (cnt, max_day, has_synthetic): (i64, Option<String>, i64) = conn
            .query_row(
                "SELECT count(*), MAX(day),
                        COALESCE(SUM(CASE WHEN day = '2026-10-01' OR volume IN (1100000.0, 2850000.0, 620000.0, 1350000.0) THEN 1 ELSE 0 END), 0)
                 FROM bars_1d WHERE symbol = ?1",
                params![sym],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap_or((0, None, 0));
        let stale = match (&global_latest, &max_day) {
            (Some(gl), Some(md)) => md < gl,
            _ => false,
        };
        if cnt < 30 || has_synthetic > 0 {
            needs_full.push(sym.clone());
        } else if stale {
            needs_incremental.push(sym.clone());
        }
    }
    let full_n = fetch_bars_batch(conn, &needs_full, days);
    let inc_n = fetch_bars_batch(conn, &needs_incremental, days.clamp(1, 5));
    full_n + inc_n
}

pub fn collect_active_pool_symbols(wb_conn: &Connection, mkt_conn: &Connection) -> Vec<String> {
    let mut target_syms = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for sql in [
        "SELECT DISTINCT symbol FROM watchlist_items ORDER BY sort_order ASC, id ASC LIMIT 20",
        "SELECT DISTINCT symbol FROM trades_fills ORDER BY id DESC LIMIT 10",
    ] {
        if let Ok(mut stmt) = wb_conn.prepare(sql)
            && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0))
        {
            for sym in rows.flatten() {
                if seen.insert(sym.clone()) {
                    target_syms.push(sym);
                }
            }
        }
    }
    if let Ok(mut stmt) = mkt_conn.prepare(
        "SELECT symbol FROM bars_1d
         WHERE symbol NOT IN ('600001.SH', '830001.BJ')
         GROUP BY symbol HAVING count(*) >= 10
         ORDER BY count(*) DESC LIMIT 30",
    ) && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0))
    {
        for sym in rows.flatten() {
            if seen.insert(sym.clone()) {
                target_syms.push(sym);
            }
        }
    }
    if target_syms.len() < 50
        && let Ok(mut stmt) = mkt_conn.prepare(
            "SELECT symbol FROM bars_1d
             WHERE symbol NOT IN ('600001.SH', '830001.BJ')
             ORDER BY day DESC, turnover DESC, volume DESC
             LIMIT 60",
        )
        && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0))
    {
        for sym in rows.flatten() {
            if seen.insert(sym.clone()) {
                target_syms.push(sym);
            }
            if target_syms.len() >= 50 {
                break;
            }
        }
    }
    target_syms
}

/// Incrementally syncs today's bars for the active pool, while only running full 90-day backfill
/// for symbols with missing or incomplete history (< 30 bars or synthetic rows).
pub fn sync_active_pool_incremental(
    wb_conn: &Connection,
    mkt_conn: &Connection,
    min_bars: usize,
) -> ActivePoolSyncReport {
    let target_syms = collect_active_pool_symbols(wb_conn, mkt_conn);
    if cfg!(test) || target_syms.is_empty() {
        return ActivePoolSyncReport {
            pool_size: target_syms.len(),
            incremental_updated: target_syms.len(),
            full_backfilled: 0,
        };
    }

    let mut needs_full = Vec::new();
    let mut ready_syms = Vec::new();
    for sym in &target_syms {
        let (cnt, has_synthetic): (i64, i64) = mkt_conn
            .query_row(
                "SELECT count(*),
                        COALESCE(SUM(CASE WHEN day = '2026-10-01' OR volume IN (1100000.0, 2850000.0, 620000.0, 1350000.0) THEN 1 ELSE 0 END), 0)
                 FROM bars_1d WHERE symbol = ?1",
                params![sym],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap_or((0, 0));
        if cnt < min_bars.min(30) as i64 || has_synthetic > 0 {
            needs_full.push(sym.clone());
        } else {
            ready_syms.push(sym.clone());
        }
    }

    let full_backfilled = fetch_bars_batch(mkt_conn, &needs_full, min_bars.max(90));
    let batch_updated = refresh_live_quotes_batch(mkt_conn, &ready_syms);

    // Also fill small multi-day gaps (e.g. across holidays or resumed trading) with a tiny 5-day slice
    let latest_day: Option<String> = mkt_conn
        .query_row("SELECT MAX(day) FROM bars_1d", [], |r| r.get(0))
        .ok()
        .flatten();
    let mut lagging = Vec::new();
    if let Some(gl) = &latest_day {
        for sym in &ready_syms {
            let max_d: Option<String> = mkt_conn
                .query_row(
                    "SELECT MAX(day) FROM bars_1d WHERE symbol = ?1",
                    params![sym],
                    |r| r.get(0),
                )
                .ok()
                .flatten();
            if max_d.as_deref().is_some_and(|d| d < gl.as_str()) {
                lagging.push(sym.clone());
            }
        }
    }
    let inc_slice = fetch_bars_batch(mkt_conn, &lagging, 5);

    ActivePoolSyncReport {
        pool_size: target_syms.len(),
        incremental_updated: batch_updated.max(inc_slice),
        full_backfilled,
    }
}

/// Hydrates watchlist items, open positions, and active liquid stocks with incremental updates first.
pub fn hydrate_active_pool(wb_conn: &Connection, mkt_conn: &Connection, min_bars: usize) -> usize {
    if cfg!(test) {
        return 0;
    }
    let rep = sync_active_pool_incremental(wb_conn, mkt_conn, min_bars);
    rep.incremental_updated + rep.full_backfilled
}

#[cfg(test)]
pub fn seed_offline_market_data(conn: &Connection) -> Result<()> {
    let existing: i64 = conn.query_row("SELECT count(*) FROM bars_1d", [], |r| r.get(0))?;
    if existing > 0 {
        return Ok(());
    }

    process_legacy_sample(conn, false)
}

// Older builds seeded this exact deterministic fixture in the trading database.
// Compare every field so downloaded or user-supplied replacements survive the upgrade.
fn process_legacy_sample(conn: &Connection, remove_legacy: bool) -> Result<()> {
    let sample_stocks = [
        (
            "600519.SH",
            "贵州茅台",
            "SH",
            "白酒消费",
            1520.0,
            false,
            true,
        ),
        (
            "603728.SH",
            "鸣志电器",
            "SH",
            "人形机器人",
            58.0,
            true,
            false,
        ),
        (
            "688012.SH",
            "中微公司",
            "SH",
            "半导体设备",
            156.0,
            true,
            false,
        ),
        (
            "300308.SZ",
            "中际旭创",
            "SZ",
            "AI算力CPO",
            136.0,
            true,
            false,
        ),
        ("000001.SZ", "平安银行", "SZ", "银行金融", 11.4, false, true),
        ("000858.SZ", "五粮液", "SZ", "白酒消费", 142.0, false, true),
        ("600001.SH", "云岚样本", "SH", "高端装备", 14.5, true, false),
        (
            "830001.BJ",
            "青禾样本",
            "BJ",
            "专精特新",
            23.0,
            false,
            false,
        ),
    ];

    let mut days = Vec::new();
    let mut cur = NaiveDate::from_ymd_opt(2026, 11, 25).unwrap();
    while days.len() < 90 {
        if !matches!(cur.weekday(), chrono::Weekday::Sat | chrono::Weekday::Sun) {
            days.push(cur.format("%Y-%m-%d").to_string());
        }
        cur -= ChronoDuration::days(1);
    }
    days.reverse();

    let tx = conn.unchecked_transaction()?;
    {
        let mut ins_inst = tx.prepare_cached(
            "INSERT OR IGNORE INTO instruments (symbol, name, exchange, industry, is_st, list_date)
             VALUES (?1, ?2, ?3, ?4, 0, '2020-01-01')",
        )?;
        let mut bar = tx.prepare_cached(if remove_legacy {
            "DELETE FROM bars_1d WHERE symbol=?1 AND day=?2 AND open=?3 AND high=?4 AND low=?5 AND close=?6 AND volume=?7 AND turnover=?8"
        } else {
            "INSERT OR REPLACE INTO bars_1d (symbol, day, open, high, low, close, volume, turnover)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)"
        })?;

        if remove_legacy {
            tx.execute(
                "DELETE FROM market_calendars WHERE source='offline_sample'",
                [],
            )?;
        } else {
            tx.execute(
            "INSERT OR REPLACE INTO market_calendars (source, asof, days) VALUES ('test_fixture', '2026-11-25', ?1)",
            params![serde_json::to_string(&days)?],
        )?;
        }

        for (s_idx, (sym, name, exch, ind, base_price, has_breakout_last, has_pullback_last)) in
            sample_stocks.iter().enumerate()
        {
            if !remove_legacy {
                ins_inst.execute(params![sym, name, exch, ind])?;
            }

            for (i, day) in days.iter().enumerate() {
                let is_last = i + 1 == days.len();
                let is_prev = i + 2 == days.len();
                let trend = (i as f64) * 0.0022;
                let wave = ((i as f64 * 0.35 + s_idx as f64).sin()) * 0.025;
                let mut close = base_price * (1.0 + trend + wave);
                let mut open = close * (1.0 - 0.004 + ((i % 3) as f64) * 0.002);
                let mut volume =
                    1_000_000.0 * (1.0 + (s_idx as f64) * 0.25 + ((i % 7) as f64) * 0.05);
                let mut turnover = 2.4 + ((i % 5) as f64) * 0.4;

                if *has_breakout_last {
                    // Keep prior 20 bars consolidated, then fire an unmistakable volume breakout on the last bar
                    if i + 22 >= days.len() && !is_last {
                        close = base_price * (1.16 + ((i % 4) as f64) * 0.005);
                        open = close * 0.995;
                        volume = 1_100_000.0;
                        turnover = 2.6;
                    } else if is_last {
                        close = base_price * 1.245;
                        open = base_price * 1.175;
                        volume = 2_850_000.0;
                        turnover = 6.2;
                    }
                } else if *has_pullback_last {
                    // Rising 20-day MA + quiet pullback yesterday + recovery above MA5 today
                    if i + 30 >= days.len() {
                        close = base_price * (1.08 + (i as f64 - 60.0) * 0.004);
                        open = close * 0.996;
                        if is_prev {
                            close *= 0.985;
                            open = close * 1.01;
                            volume = 620_000.0;
                            turnover = 1.6;
                        } else if is_last {
                            close *= 1.022;
                            open = close * 0.99;
                            volume = 1_350_000.0;
                            turnover = 3.1;
                        }
                    }
                }

                let high = open.max(close) * 1.012;
                let low = open.min(close) * 0.988;
                bar.execute(params![
                    sym,
                    day,
                    (open * 100.0).round() / 100.0,
                    (high * 100.0).round() / 100.0,
                    (low * 100.0).round() / 100.0,
                    (close * 100.0).round() / 100.0,
                    volume.round(),
                    (turnover * 100.0).round() / 100.0
                ])?;
            }
        }
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod provider_quote_tests {
    use super::*;

    #[test]
    fn batch_snapshot_requires_provider_time_and_returns_the_reported_price() {
        let tickers = [("sh600519".into(), "600519.SH".into())]
            .into_iter()
            .collect();
        let mut fields = vec![""; 39];
        for (i, value) in [
            (3, "110.50"),
            (4, "100"),
            (5, "101"),
            (6, "150"),
            (30, "20261126101508"),
            (33, "111"),
            (34, "100"),
        ] {
            fields[i] = value;
        }
        let reply = |f: &[&str]| format!("v_sh600519=\"{}\";", f.join("~"));
        let q = parse_snapshot(&reply(&fields), &tickers).unwrap();
        assert_eq!(q.symbol, "600519.SH");
        assert_eq!(q.time, "2026-11-26 10:15:08");
        assert_eq!((q.last, q.pct_chg), (110.5, 10.5));
        fields[30] = "";
        assert!(parse_snapshot(&reply(&fields), &tickers).is_none());
    }
}
