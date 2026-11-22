use anyhow::{Context, Result};
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::{fs, path::Path, time::Duration};

pub struct WorkbenchDb {
    pub conn: Connection,
}

impl WorkbenchDb {
    pub fn open(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir)?;
        let db_path = dir.join("workbench.sqlite");
        let conn = Connection::open(&db_path)
            .with_context(|| format!("无法打开 workbench.sqlite: {}", db_path.display()))?;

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
            "CREATE TABLE IF NOT EXISTS app_settings (
                key TEXT PRIMARY KEY,
                value_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS watchlists (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS watchlist_items (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                watchlist_id INTEGER NOT NULL REFERENCES watchlists(id) ON DELETE CASCADE,
                symbol TEXT NOT NULL,
                source_run_id INTEGER,
                tags_json TEXT,
                note TEXT,
                sort_order INTEGER DEFAULT 0,
                created_at TEXT NOT NULL,
                UNIQUE(watchlist_id, symbol)
            );

            CREATE TABLE IF NOT EXISTS trade_plans (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                account_id INTEGER NOT NULL,
                symbol TEXT NOT NULL,
                side TEXT NOT NULL CHECK(side IN ('BUY', 'SELL')),
                entry_low REAL NOT NULL,
                entry_high REAL NOT NULL,
                stop_loss REAL NOT NULL,
                take_profits_json TEXT NOT NULL,
                max_risk_amt REAL NOT NULL,
                planned_qty INTEGER NOT NULL,
                status TEXT NOT NULL CHECK(status IN ('draft', 'active', 'executed', 'invalidated')),
                thesis TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS alert_rules (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                symbol TEXT NOT NULL,
                rule_type TEXT NOT NULL,
                params_json TEXT NOT NULL,
                state TEXT NOT NULL CHECK(state IN ('armed', 'triggered', 'cooldown', 'disabled')),
                cooldown_sec INTEGER DEFAULT 300,
                plan_id INTEGER,
                last_triggered_at TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS alert_events (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                rule_id INTEGER REFERENCES alert_rules(id) ON DELETE SET NULL,
                symbol TEXT NOT NULL,
                triggered_at TEXT NOT NULL,
                snapshot_json TEXT NOT NULL,
                message TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS accounts (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                mode TEXT NOT NULL CHECK(mode IN ('paper', 'live_manual', 'live_broker')),
                initial_cash REAL NOT NULL,
                cash REAL NOT NULL,
                fee_config_json TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS trades_fills (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                account_id INTEGER NOT NULL REFERENCES accounts(id),
                symbol TEXT NOT NULL,
                side TEXT NOT NULL CHECK(side IN ('BUY', 'SELL')),
                qty INTEGER NOT NULL,
                price REAL NOT NULL,
                fee_commission REAL NOT NULL,
                fee_stamp REAL NOT NULL,
                fee_transfer REAL NOT NULL,
                trade_time TEXT NOT NULL,
                broker_ref TEXT,
                plan_id INTEGER,
                source_run_id INTEGER
            );

            CREATE TABLE IF NOT EXISTS position_snapshots (
                account_id INTEGER NOT NULL,
                day TEXT NOT NULL,
                symbol TEXT NOT NULL,
                total_qty INTEGER NOT NULL,
                sellable_qty INTEGER NOT NULL,
                avg_cost REAL NOT NULL,
                close_price REAL NOT NULL,
                unrealized_pnl REAL NOT NULL,
                PRIMARY KEY(account_id, day, symbol)
            );

            CREATE TABLE IF NOT EXISTS trade_journals (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                day TEXT NOT NULL,
                symbol TEXT NOT NULL,
                plan_id INTEGER,
                fill_id INTEGER,
                content_md TEXT NOT NULL,
                tags_json TEXT,
                ai_summary_md TEXT,
                created_at TEXT NOT NULL
            );

            -- Legacy compatibility tables
            CREATE TABLE IF NOT EXISTS settings (
                id INTEGER PRIMARY KEY CHECK(id=1),
                config TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS status (
                id INTEGER PRIMARY KEY CHECK(id=1),
                msg TEXT NOT NULL,
                updated TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS calendar (
                source TEXT PRIMARY KEY,
                asof TEXT NOT NULL,
                days TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS bars (
                source TEXT,
                symbol TEXT,
                day TEXT,
                high REAL,
                close REAL,
                volume REAL,
                PRIMARY KEY(source, symbol, day)
            );
            CREATE TABLE IF NOT EXISTS reviews (
                run_id INTEGER PRIMARY KEY,
                snapshot TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS runs (
                id INTEGER PRIMARY KEY,
                scope TEXT NOT NULL,
                day TEXT NOT NULL,
                report TEXT NOT NULL,
                UNIQUE(scope, day)
            );",
        )?;

        // Ensure default account exists
        let account_count: i64 =
            conn.query_row("SELECT count(*) FROM accounts", [], |r| r.get(0))?;
        if account_count == 0 {
            let now = Utc::now().to_rfc3339();
            let default_fee = json!({
                "commission_rate": 0.00025,
                "min_commission": 5.0,
                "transfer_rate": 0.00001,
                "stamp_rate": 0.0005
            });
            conn.execute(
                "INSERT INTO accounts (id, name, mode, initial_cash, cash, fee_config_json, created_at)
                 VALUES (1, '模拟盘账户', 'paper', 1000000.0, 1000000.0, ?1, ?2)",
                params![default_fee.to_string(), now],
            )?;
        }

        // Ensure default watchlist exists
        let wl_count: i64 = conn.query_row("SELECT count(*) FROM watchlists", [], |r| r.get(0))?;
        if wl_count == 0 {
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO watchlists (id, name, created_at, updated_at) VALUES (1, '核心自选', ?1, ?2)",
                params![now, now],
            )?;
        }

        Ok(())
    }

    // App Settings helpers
    pub fn get_setting(&self, key: &str) -> Result<Option<Value>> {
        let val: Option<String> = self
            .conn
            .query_row(
                "SELECT value_json FROM app_settings WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?;
        val.map(|v| Ok(serde_json::from_str(&v)?)).transpose()
    }

    pub fn set_setting(&self, key: &str, value: &Value) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO app_settings (key, value_json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value_json=excluded.value_json, updated_at=excluded.updated_at",
            params![key, value.to_string(), now],
        )?;
        Ok(())
    }
}
