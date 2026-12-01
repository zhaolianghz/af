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

    pub fn init_schema(conn: &Connection) -> Result<()> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS app_settings (
                key TEXT PRIMARY KEY,
                value_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS mcp_servers (
                name TEXT PRIMARY KEY,
                transport TEXT NOT NULL,
                definition_json TEXT NOT NULL,
                revision TEXT NOT NULL,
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

            CREATE TABLE IF NOT EXISTS corporate_actions (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                symbol TEXT NOT NULL,
                ex_date TEXT NOT NULL,
                cash_div_per_10 REAL DEFAULT 0.0,
                bonus_shares_per_10 REAL DEFAULT 0.0,
                note TEXT,
                created_at TEXT NOT NULL,
                UNIQUE(symbol, ex_date)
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
                account_id INTEGER REFERENCES accounts(id),
                day TEXT NOT NULL,
                symbol TEXT NOT NULL,
                plan_id INTEGER,
                fill_id INTEGER,
                content_md TEXT NOT NULL,
                tags_json TEXT,
                ai_summary_md TEXT,
                created_at TEXT NOT NULL
            );

            CREATE UNIQUE INDEX IF NOT EXISTS daily_journal ON trade_journals(account_id, day)
                WHERE symbol='' AND plan_id IS NULL AND fill_id IS NULL;

            -- Standard Skill Hub & Scheduler tables (v2.0)
            CREATE TABLE IF NOT EXISTS skills (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                active_version TEXT NOT NULL,
                category TEXT NOT NULL,
                origin TEXT NOT NULL,
                status TEXT NOT NULL CHECK(status IN ('installed', 'unverified')),
                markets_json TEXT NOT NULL,
                offline_capable INTEGER NOT NULL,
                permissions_json TEXT NOT NULL,
                default_schedule TEXT,
                summary_text TEXT NOT NULL,
                warmup_bars INTEGER NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS skill_versions (
                skill_id TEXT NOT NULL REFERENCES skills(id) ON DELETE CASCADE,
                version TEXT NOT NULL,
                skill_md TEXT NOT NULL,
                rule_dsl_json TEXT NOT NULL,
                params_schema_json TEXT NOT NULL,
                benchmark_json TEXT,
                validation_json TEXT NOT NULL,
                note TEXT NOT NULL,
                created_at TEXT NOT NULL,
                PRIMARY KEY(skill_id, version)
            );

            CREATE TABLE IF NOT EXISTS skill_schedules (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                skill_id TEXT UNIQUE NOT NULL REFERENCES skills(id) ON DELETE CASCADE,
                enabled INTEGER NOT NULL DEFAULT 0,
                run_time TEXT NOT NULL,
                last_run_at TEXT,
                last_hit_count INTEGER
            );

            CREATE TABLE IF NOT EXISTS scheduled_tasks (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                description TEXT NOT NULL DEFAULT '',
                task_kind TEXT NOT NULL DEFAULT 'premarket_recommend',
                enabled INTEGER NOT NULL DEFAULT 1,
                run_time TEXT NOT NULL,
                weekdays_only INTEGER NOT NULL DEFAULT 1,
                pool_scope TEXT NOT NULL DEFAULT 'active',
                skill_id TEXT,
                prompt TEXT NOT NULL DEFAULT '',
                is_builtin INTEGER NOT NULL DEFAULT 0,
                last_run_at TEXT,
                last_status TEXT,
                last_hit_count INTEGER,
                last_thread_id TEXT,
                last_summary TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS scheduled_task_runs (
                id TEXT PRIMARY KEY,
                task_id TEXT NOT NULL REFERENCES scheduled_tasks(id) ON DELETE CASCADE,
                task_name TEXT NOT NULL,
                task_kind TEXT NOT NULL,
                status TEXT NOT NULL,
                started_at TEXT NOT NULL,
                finished_at TEXT,
                duration_ms INTEGER,
                model_used TEXT NOT NULL DEFAULT '',
                hit_count INTEGER NOT NULL DEFAULT 0,
                thread_id TEXT,
                summary TEXT NOT NULL DEFAULT '',
                hits_json TEXT NOT NULL DEFAULT '[]',
                error_message TEXT
            );

            CREATE TABLE IF NOT EXISTS backtest_runs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                skill_id TEXT,
                label TEXT NOT NULL,
                config_json TEXT NOT NULL,
                summary_json TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS backtest_trades (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                run_id INTEGER NOT NULL REFERENCES backtest_runs(id) ON DELETE CASCADE,
                symbol TEXT NOT NULL,
                entry_date TEXT NOT NULL,
                entry_price REAL NOT NULL,
                exit_date TEXT NOT NULL,
                exit_price REAL NOT NULL,
                qty INTEGER NOT NULL,
                pnl REAL NOT NULL,
                return_pct REAL NOT NULL,
                holding_days INTEGER NOT NULL,
                exit_reason TEXT NOT NULL
            );

            -- Harness conversation & step artifacts (v2.0)
            CREATE TABLE IF NOT EXISTS harness_threads (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                pool_scope TEXT NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS harness_steps (
                id TEXT PRIMARY KEY,
                thread_id TEXT NOT NULL REFERENCES harness_threads(id) ON DELETE CASCADE,
                role TEXT NOT NULL CHECK(role IN ('user', 'assistant', 'tool')),
                mode TEXT NOT NULL,
                content TEXT NOT NULL,
                artifact_kind TEXT,
                artifact_json TEXT,
                evidence_ids_json TEXT,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS harness_industry_context (
                step_id TEXT PRIMARY KEY REFERENCES harness_steps(id) ON DELETE CASCADE,
                context_json TEXT NOT NULL
            );

            -- Legacy screening/review compatibility tables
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

            -- Market profiles & Three-tier Memory + FTS5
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

            CREATE VIRTUAL TABLE IF NOT EXISTS memory_fts USING fts5(
                kind,
                ref_key,
                title,
                body,
                tokenize='unicode61'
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

        Self::migrate_active_plan_entries(conn)?;

        // Seed dual-track accounts: paper (#1) and live_manual (#2)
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
            conn.execute(
                "INSERT INTO accounts (id, name, mode, initial_cash, cash, fee_config_json, created_at)
                 VALUES (2, '实盘手工账本', 'live_manual', 500000.0, 500000.0, ?1, ?2)",
                params![default_fee.to_string(), now],
            )?;
        }

        // Seed default watchlist & items
        let wl_count: i64 = conn.query_row("SELECT count(*) FROM watchlists", [], |r| r.get(0))?;
        if wl_count == 0 {
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO watchlists (id, name, created_at, updated_at) VALUES (1, '核心自选', ?1, ?2)",
                params![now, now],
            )?;
            for (idx, sym, note) in [
                (0, "600519.SH", "高端白酒中军 · 批价观测锚"),
                (1, "603728.SH", "人形机器人空心杯电机龙头"),
                (2, "688012.SH", "刻蚀设备国产替代核心"),
                (3, "300308.SZ", "1.6T 光模块算力主线"),
                (4, "000001.SZ", "高股息零售银行基准"),
            ] {
                conn.execute(
                    "INSERT INTO watchlist_items (watchlist_id, symbol, tags_json, note, sort_order, created_at)
                     VALUES (1, ?1, ?2, ?3, ?4, ?5)",
                    params![sym, "[\"核心跟踪\"]", note, idx, now],
                )?;
            }
        }

        // Seed market profiles
        let now = Utc::now().to_rfc3339();
        for prof in crate::market::MarketProfile::default_profiles() {
            let sessions_json = serde_json::to_string(&prof.sessions)?;
            let fee_json = serde_json::to_string(&prof.fee_template)?;
            conn.execute(
                "INSERT OR IGNORE INTO market_profiles (market_id, name, timezone, currency, lot_size, settlement_days, price_limit_pct, sessions_json, fee_template_json, is_default, updated_at)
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

        // Seed procedural memory rules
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

        // Seed semantic entities
        let entity_count: i64 =
            conn.query_row("SELECT count(*) FROM memory_entities", [], |r| r.get(0))?;
        if entity_count == 0 {
            let now = Utc::now().to_rfc3339();
            let default_entities = vec![
                (
                    "600519.SH",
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
                    "000001.SZ",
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
                    "603728.SH",
                    "鸣志电器",
                    "人形机器人",
                    "空心杯电机全球第一梯队，灵巧手供应链核心标的",
                    "Optimus 迭代发布与二期量产定点",
                    json!(["放量突破20日箱体时弹性最高", "大盘缩量退潮时切忌高位追接"]).to_string(),
                    json!({"total_trades": 6, "win_rate": 0.67, "avg_r": 2.3}).to_string(),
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

        // Seed FTS5 index if empty
        let fts_count: i64 = conn.query_row("SELECT count(*) FROM memory_fts", [], |r| r.get(0))?;
        if fts_count == 0 {
            Self::rebuild_memory_fts(conn)?;
        }

        // Seed initial Harness thread if empty
        let thread_count: i64 =
            conn.query_row("SELECT count(*) FROM harness_threads", [], |r| r.get(0))?;
        if thread_count == 0 {
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO harness_threads (id, title, pool_scope, created_at, updated_at)
                 VALUES ('thr_default', '放量突破与动量主线研究', '离线全市场样本池 (8只)', ?1, ?2)",
                params![now, now],
            )?;
            conn.execute(
                "INSERT INTO harness_steps (id, thread_id, role, mode, content, created_at)
                 VALUES ('stp_welcome', 'thr_default', 'assistant', 'harness',
                 '欢迎进入 AF 选股 Harness。您可以直接输入自然语言条件（如“筛选 20 日放量突破的 A 股，按量比从高到低排前 5 只”），或使用 @核心自选、/volume-breakout、@MCP 快速组合研究任务。所有计算均由 Rust 引擎确定性执行，探索完成后可一键固化为标准 Skill。', ?1)",
                params![now],
            )?;
        }

        Ok(())
    }

    fn migrate_active_plan_entries(conn: &Connection) -> Result<()> {
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version >= 1 {
            return Ok(());
        }
        let tx =
            rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
        let now = Utc::now().to_rfc3339();
        {
            let mut retire = tx.prepare(
                "UPDATE trade_plans SET status='invalidated', updated_at=?1
                 WHERE status='active' AND id NOT IN (
                     SELECT MAX(id) FROM trade_plans WHERE status='active'
                     GROUP BY account_id, symbol, side, ROUND(entry_high * 100)
                 ) RETURNING id",
            )?;
            let mut disable = tx.prepare(
                "UPDATE alert_rules SET state='disabled', updated_at=?1 WHERE plan_id=?2",
            )?;
            for id in retire.query_map([&now], |r| r.get::<_, i64>(0))? {
                disable.execute(params![now, id?])?;
            }
        }
        tx.execute_batch(
            "CREATE UNIQUE INDEX IF NOT EXISTS active_plan_entry
             ON trade_plans(account_id, symbol, side, ROUND(entry_high * 100))
             WHERE status='active';
             PRAGMA user_version=1;",
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn rebuild_memory_fts(conn: &Connection) -> Result<()> {
        conn.execute("DELETE FROM memory_fts", [])?;
        conn.execute_batch(
            "INSERT INTO memory_fts (kind, ref_key, title, body)
             SELECT 'rule', rule_code, title, content FROM memory_rules;
             INSERT INTO memory_fts (kind, ref_key, title, body)
             SELECT 'entity', symbol, name || ' ' || COALESCE(sector,''), COALESCE(business_logic,'') || ' ' || COALESCE(catalysts,'') || ' ' || COALESCE(historical_lessons_json,'') FROM memory_entities;
             INSERT INTO memory_fts (kind, ref_key, title, body)
             SELECT 'episode', symbol || '@' || date, trigger_event, context_summary || ' ' || decision_action || ' ' || COALESCE(review_notes,'') FROM memory_episodes;",
        )?;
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
