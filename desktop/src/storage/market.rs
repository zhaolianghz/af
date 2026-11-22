use anyhow::{Context, Result};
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
        Ok(Self { conn })
    }

    fn init_schema(conn: &Connection) -> Result<()> {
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
}
