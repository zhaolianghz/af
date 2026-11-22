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

            CREATE INDEX IF NOT EXISTS fills_by_reference ON trades_fills(account_id, broker_ref);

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
            );

            -- AI Native Trading Workbench Tables
            CREATE TABLE IF NOT EXISTS market_profiles (
                market_id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                timezone TEXT NOT NULL,
                currency TEXT NOT NULL,
                lot_size INTEGER NOT NULL,
                settlement_days INTEGER NOT NULL,
                price_limit_pct REAL,
                sessions_json TEXT NOT NULL,
                fee_template_json TEXT NOT NULL,
                is_default INTEGER DEFAULT 0,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS memory_rules (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                rule_code TEXT UNIQUE NOT NULL,
                title TEXT NOT NULL,
                content TEXT NOT NULL,
                category TEXT NOT NULL CHECK(category IN ('risk', 'entry', 'exit', 'timing', 'custom')),
                is_active INTEGER DEFAULT 1,
                is_system INTEGER DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS memory_entities (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                symbol TEXT UNIQUE NOT NULL,
                name TEXT NOT NULL,
                sector TEXT,
                business_logic TEXT,
                catalysts TEXT,
                historical_lessons_json TEXT,
                win_rate_stats_json TEXT,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS memory_episodes (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                date TEXT NOT NULL,
                symbol TEXT NOT NULL,
                session_phase TEXT NOT NULL CHECK(session_phase IN ('pre_market', 'intra_day', 'post_market')),
                trigger_event TEXT NOT NULL,
                context_summary TEXT NOT NULL,
                decision_action TEXT NOT NULL,
                actual_outcome TEXT,
                review_notes TEXT,
                tags_json TEXT,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS memory_proposals (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                proposal_type TEXT NOT NULL CHECK(proposal_type IN ('new_rule', 'update_rule', 'entity_note')),
                target_key TEXT,
                title TEXT NOT NULL,
                reasoning TEXT NOT NULL,
                proposed_content_json TEXT NOT NULL,
                status TEXT NOT NULL CHECK(status IN ('pending', 'accepted', 'rejected')),
                created_at TEXT NOT NULL,
                resolved_at TEXT
            );

            CREATE TABLE IF NOT EXISTS agent_sessions (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                session_id TEXT UNIQUE NOT NULL,
                agent_role TEXT NOT NULL,
                title TEXT NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS agent_runs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                session_id TEXT NOT NULL REFERENCES agent_sessions(session_id) ON DELETE CASCADE,
                agent_role TEXT NOT NULL,
                prompt TEXT NOT NULL,
                model_used TEXT NOT NULL,
                total_tokens INTEGER DEFAULT 0,
                status TEXT NOT NULL,
                result_json TEXT,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS agent_steps (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                run_id INTEGER NOT NULL REFERENCES agent_runs(id) ON DELETE CASCADE,
                step_type TEXT NOT NULL CHECK(step_type IN ('thought', 'tool_call', 'tool_result', 'final_answer')),
                tool_name TEXT,
                tool_input_json TEXT,
                tool_output_json TEXT,
                evidence_id TEXT,
                content TEXT,
                created_at TEXT NOT NULL
            );",
        )?;

        if conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 0 {
            let tx = rusqlite::Transaction::new_unchecked(
                conn,
                rusqlite::TransactionBehavior::Immediate,
            )?;
            if tx.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 0 {
                tx.execute_batch(
                    "ALTER TABLE trade_journals ADD COLUMN account_id INTEGER REFERENCES accounts(id);
                     CREATE UNIQUE INDEX daily_journal ON trade_journals(account_id, day)
                        WHERE symbol='' AND plan_id IS NULL AND fill_id IS NULL;
                     PRAGMA user_version=1;"
                )?;
            }
            tx.commit()?;
        }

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

        // Ensure default market profiles exist
        let profile_count: i64 =
            conn.query_row("SELECT count(*) FROM market_profiles", [], |r| r.get(0))?;
        if profile_count == 0 {
            let now = Utc::now().to_rfc3339();
            for prof in crate::market::MarketProfile::default_profiles() {
                let sessions_json = serde_json::to_string(&prof.sessions)?;
                let fee_json = serde_json::to_string(&prof.fee_template)?;
                conn.execute(
                    "INSERT INTO market_profiles (market_id, name, timezone, currency, lot_size, settlement_days, price_limit_pct, sessions_json, fee_template_json, is_default, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                    params![
                        prof.market_id,
                        prof.name,
                        prof.timezone,
                        prof.currency,
                        prof.lot_size,
                        prof.settlement_days,
                        prof.price_limit_pct,
                        sessions_json,
                        fee_json,
                        if prof.is_default { 1 } else { 0 },
                        now
                    ],
                )?;
            }
        }

        // Ensure default procedural memory rules exist
        let rule_count: i64 =
            conn.query_row("SELECT count(*) FROM memory_rules", [], |r| r.get(0))?;
        if rule_count == 0 {
            let now = Utc::now().to_rfc3339();
            let default_rules = vec![
                (
                    "RULE_RISK_001",
                    "单票最大亏损限制",
                    "单笔交易预估最大风险亏损额严禁超过总可用资金的 2.0%",
                    "risk",
                    1,
                    1,
                ),
                (
                    "RULE_TREND_002",
                    "均线顺势原则",
                    "不参与股价运行在 20 日均线之下的弱势标的",
                    "entry",
                    1,
                    1,
                ),
                (
                    "RULE_VOL_003",
                    "放量突破确认",
                    "突破买入必须伴随量比 >= 1.8 且日换手率 >= 3.0%",
                    "entry",
                    1,
                    0,
                ),
                (
                    "RULE_EXIT_004",
                    "铁律止损执行",
                    "一旦盘中跌破计划预设止损位，次日开盘坚决执行卖出，严禁抱侥幸心理补仓",
                    "exit",
                    1,
                    1,
                ),
            ];
            for (code, title, content, cat, active, sys) in default_rules {
                conn.execute(
                    "INSERT INTO memory_rules (rule_code, title, content, category, is_active, is_system, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![code, title, content, cat, active, sys, now, now],
                )?;
            }
        }

        // Ensure default semantic memory entities exist
        let entity_count: i64 =
            conn.query_row("SELECT count(*) FROM memory_entities", [], |r| r.get(0))?;
        if entity_count == 0 {
            let now = Utc::now().to_rfc3339();
            let default_entities = vec![
                (
                    "600519",
                    "贵州茅台",
                    "白酒龙头",
                    "高端白酒绝对垄断壁垒，批价为核心风向标",
                    "商务需求恢复、提价预期",
                    json!([
                        "在消费淡季回踩半年线时分批低吸，历史胜率80%",
                        "避开反腐或行业降速政策期追高"
                    ])
                    .to_string(),
                    json!({"total_trades": 8, "win_rate": 0.75, "avg_r": 2.4}).to_string(),
                ),
                (
                    "000001",
                    "平安银行",
                    "银行金融",
                    "零售银行标杆，资产质量与宏观利率周期强相关",
                    "降息降准、社融回暖、房地产风险出清",
                    json!([
                        "破净资产时左侧建仓需控制总仓位在10%以内",
                        "注意息差缩窄压制反弹幅度"
                    ])
                    .to_string(),
                    json!({"total_trades": 5, "win_rate": 0.60, "avg_r": 1.6}).to_string(),
                ),
                (
                    "000858",
                    "五粮液",
                    "白酒龙头",
                    "浓香型白酒龙头，与茅台形成高端双寡头格局",
                    "中秋国庆旺季动销、渠道库存去化",
                    json!(["双底形成伴随量能放大时进场", "突破前高若量能不济及时止盈"]).to_string(),
                    json!({"total_trades": 6, "win_rate": 0.67, "avg_r": 2.1}).to_string(),
                ),
            ];
            for (sym, name, sector, biz, cat, lessons, stats) in default_entities {
                conn.execute(
                    "INSERT INTO memory_entities (symbol, name, sector, business_logic, catalysts, historical_lessons_json, win_rate_stats_json, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![sym, name, sector, biz, cat, lessons, stats, now],
                )?;
            }
        }

        Ok(())
    }

    pub fn daily_note(&self, account: i64, day: &str) -> Result<String> {
        Ok(self
            .conn
            .query_row(
                "SELECT content_md FROM trade_journals WHERE account_id=?1 AND day=?2
             AND symbol='' AND plan_id IS NULL AND fill_id IS NULL",
                params![account, day],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_default())
    }

    pub fn save_daily_note(
        &self,
        account: i64,
        day: &str,
        content: &str,
        previous: &str,
    ) -> Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let current = self.daily_note(account, day)?;
        anyhow::ensure!(
            current == previous || current == content,
            "笔记已被其他窗口更新，请重新载入后再保存"
        );
        tx.execute(
            "INSERT INTO trade_journals(account_id, day, symbol, content_md, created_at)
             VALUES (?1, ?2, '', ?3, ?4)
             ON CONFLICT(account_id, day) WHERE symbol='' AND plan_id IS NULL AND fill_id IS NULL
             DO UPDATE SET content_md=excluded.content_md",
            params![account, day, content, Utc::now().to_rfc3339()],
        )?;
        tx.commit()?;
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
