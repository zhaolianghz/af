use super::*;
use crate::backtest::engine::{BacktestConfig, BacktestEngine};
use crate::memory::MemoryService;
use crate::skills::SkillService;
use crate::skills::registry::load_market_universe;
use crate::trade::{LedgerService, PlanService, RiskConfig, RiskGate, TakeProfitTarget, TradePlan};
use tempfile::tempdir;

fn active_buy_plan() -> TradePlan {
    TradePlan {
        id: 0,
        account_id: 1,
        symbol: "600839.SH".into(),
        side: "BUY".into(),
        entry_low: 6.82,
        entry_high: 6.92,
        stop_loss: 6.44,
        take_profits: vec![TakeProfitTarget {
            target_price: 7.96,
            close_ratio: 1.0,
        }],
        max_risk_amt: 1000.0,
        planned_qty: 100,
        status: "active".into(),
        thesis: None,
        created_at: String::new(),
        updated_at: String::new(),
    }
}

#[test]
fn active_plan_rejects_duplicate_entry_without_rearming_alerts() {
    let dir = tempdir().unwrap();
    let db = WorkbenchDb::open(dir.path()).unwrap();
    let svc = PlanService::new(&db.conn);
    let plan = active_buy_plan();
    let id = svc.save_plan(&plan).unwrap();
    db.conn
        .execute(
            "UPDATE alert_rules SET state='cooldown' WHERE plan_id=?1",
            [id],
        )
        .unwrap();
    assert!(svc.save_plan(&plan).is_err());
    assert!(
        svc.save_plan(&TradePlan {
            entry_high: 6.9201,
            ..plan.clone()
        })
        .is_err()
    );
    assert_eq!(svc.list_plans(None, Some("active")).unwrap().len(), 1);
    let counts: (i64, i64) = db
        .conn
        .query_row(
            "SELECT COUNT(*), SUM(state='cooldown') FROM alert_rules",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(counts, (3, 3));

    let draft = svc
        .save_plan(&TradePlan {
            status: "draft".into(),
            ..plan.clone()
        })
        .unwrap();
    assert!(
        svc.save_plan(&TradePlan {
            id: draft,
            ..plan.clone()
        })
        .is_err()
    );
    for distinct in [
        TradePlan {
            entry_high: 6.93,
            ..plan.clone()
        },
        TradePlan {
            account_id: 2,
            ..plan.clone()
        },
        TradePlan {
            symbol: "000001.SZ".into(),
            ..plan.clone()
        },
        TradePlan {
            side: "SELL".into(),
            ..plan.clone()
        },
    ] {
        svc.save_plan(&distinct).unwrap();
    }
    svc.save_plan(&TradePlan {
        id,
        status: "invalidated".into(),
        ..plan.clone()
    })
    .unwrap();
    assert_eq!(
        svc.save_plan(&TradePlan { id: draft, ..plan }).unwrap(),
        draft
    );
}

#[test]
fn active_plan_upgrade_retires_old_duplicates_and_their_alerts() {
    let dir = tempdir().unwrap();
    let db = WorkbenchDb::open(dir.path()).unwrap();
    db.conn
        .execute_batch("DROP INDEX IF EXISTS active_plan_entry; PRAGMA user_version=0;")
        .unwrap();
    let svc = PlanService::new(&db.conn);
    let plan = active_buy_plan();
    let old = svc.save_plan(&plan).unwrap();
    let latest = svc.save_plan(&plan).unwrap();
    db.conn
        .execute(
            "UPDATE alert_rules SET state='cooldown' WHERE plan_id=?1",
            [latest],
        )
        .unwrap();
    drop(db);

    for _ in 0..2 {
        let db = WorkbenchDb::open(dir.path()).unwrap();
        let svc = PlanService::new(&db.conn);
        let active = svc.list_plans(None, Some("active")).unwrap();
        assert_eq!(active.iter().map(|p| p.id).collect::<Vec<_>>(), [latest]);
        assert_eq!(
            svc.list_plans(None, Some("invalidated")).unwrap()[0].id,
            old
        );
        for (id, state) in [(old, "disabled"), (latest, "cooldown")] {
            let count: i64 = db
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM alert_rules WHERE plan_id=?1 AND state=?2",
                    rusqlite::params![id, state],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(count, 3);
        }
    }
}

#[test]
fn encrypted_backup_roundtrip_fts_backtest_and_t_plus_1_work() {
    let dir = tempdir().unwrap();
    let (wb, mkt) = init_databases(dir.path()).unwrap();

    seed_offline_market_data(&mkt.conn).unwrap();

    // 1. Memory FTS5 & rule creation
    let mem = MemoryService::new(&wb.conn);
    mem.create_rule(
        "RULE_TEST_FTS",
        "不追一字开板",
        "开板放量分歧未确认前不接盘",
        "entry",
    )
    .unwrap();
    let found = mem.search_memory("一字开板").unwrap();
    assert!(!found.matched_rules.is_empty());

    // 2. Skill -> Portfolio BacktestEngine::run_skill
    let svc = SkillService::new(&wb.conn);
    let (_, validated) = svc.get_validated_skill("af/volume-breakout", None).unwrap();
    let (universe, _) = load_market_universe(&mkt.conn, None).unwrap();
    let mut days = std::collections::BTreeSet::new();
    for item in &universe {
        for bar in &item.bars {
            days.insert(bar.date.clone());
        }
    }
    let cal: Vec<String> = days.into_iter().collect();
    let bt = BacktestEngine::new(BacktestConfig::default())
        .run_skill(&validated, &universe, &cal)
        .unwrap();
    assert!(!bt.daily_nav.is_empty());

    // 3. TradePlan + RiskGate + T+1 Ledger
    let ledger = LedgerService::new(&wb.conn);
    let fill = ledger
        .insert_fill(1, "603728.SH", "BUY", 200, 60.0, None, None, None, None)
        .unwrap();
    assert_eq!(fill.qty, 200);
    // Selling same day must be blocked by A-share T+1
    assert!(
        ledger
            .insert_fill(1, "603728.SH", "SELL", 100, 62.0, None, None, None, None)
            .is_err()
    );
    let plan_id = PlanService::new(&wb.conn)
        .save_plan(&TradePlan {
            id: 0,
            account_id: 1,
            symbol: "603728.SH".into(),
            side: "BUY".into(),
            entry_low: 58.0,
            entry_high: 60.5,
            stop_loss: 55.0,
            take_profits: vec![TakeProfitTarget {
                target_price: 70.0,
                close_ratio: 1.0,
            }],
            max_risk_amt: 5000.0,
            planned_qty: 500,
            status: "active".into(),
            thesis: Some("突破确认".into()),
            created_at: String::new(),
            updated_at: String::new(),
        })
        .unwrap();
    assert!(plan_id > 0);
    assert!(
        !RiskGate::new(RiskConfig::default())
            .evaluate_plan(
                "603728.SH",
                60.0,
                62.0,
                100,
                1000.0,
                1_000_000.0,
                1_000_000.0,
                &[]
            )
            .passed
    );

    // 4. Encrypted backup export & wrong-password rejection + valid restore
    let enc = export_encrypted_backup(dir.path(), &wb.conn, "secret123").unwrap();
    assert!(restore_encrypted_backup(dir.path(), &enc, "wrongpw").is_err());
    drop(wb);
    restore_encrypted_backup(dir.path(), &enc, "secret123").unwrap();
    let reopened = WorkbenchDb::open(dir.path()).unwrap();
    let check_mem = MemoryService::new(&reopened.conn);
    assert!(
        check_mem
            .list_rules()
            .unwrap()
            .iter()
            .any(|r| r.rule_code == "RULE_TEST_FTS")
    );
}

#[test]
fn chart_series_5m_keeps_all_history_while_5d_keeps_five_days() {
    use crate::market::QuoteHub;
    use crate::storage::market::upsert_intraday_bars;

    let dir = tempdir().unwrap();
    let (_wb, mkt) = init_databases(dir.path()).unwrap();
    let mut seed_days = Vec::new();
    for day in [
        "2026-11-20",
        "2026-11-23",
        "2026-11-24",
        "2026-11-25",
        "2026-11-26",
        "2026-11-27",
    ] {
        for hm in ["09:35", "15:00"] {
            seed_days.push((format!("{day} {hm}"), 6.0, 6.2, 5.9, 6.1, 100000.0, 1.0));
        }
    }
    assert_eq!(
        upsert_intraday_bars(&mkt.conn, "600839.SH", "5m", &seed_days),
        12
    );

    // Later incremental refresh for 11-26..11-27 must preserve older 11-20..11-25 bars
    let latest_only = vec![
        (
            "2026-11-26 15:00".to_string(),
            6.1,
            6.3,
            6.0,
            6.2,
            120000.0,
            1.2,
        ),
        (
            "2026-11-27 09:35".to_string(),
            6.2,
            6.5,
            6.1,
            6.4,
            150000.0,
            1.5,
        ),
        (
            "2026-11-27 15:00".to_string(),
            6.4,
            6.63,
            6.3,
            6.63,
            200000.0,
            2.0,
        ),
    ];
    upsert_intraday_bars(&mkt.conn, "600839.SH", "5m", &latest_only);

    let c_5m = QuoteHub::chart_series(&mkt.conn, "600839.SH", "5m").unwrap();
    assert_eq!(c_5m.candles.len(), 12);
    assert!(c_5m.candles.first().unwrap().time.starts_with("2026-11-20"));
    assert!(c_5m.candles.last().unwrap().time.starts_with("2026-11-27"));

    let c_5d = QuoteHub::chart_series(&mkt.conn, "600839.SH", "5d").unwrap();
    assert_eq!(c_5d.candles.len(), 10);
    assert!(c_5d.candles.first().unwrap().time.starts_with("2026-11-23"));
    assert!(c_5d.candles.last().unwrap().time.starts_with("2026-11-27"));
}

#[test]
fn incremental_bar_write_preserves_older_history_without_wiping_90d() {
    use rusqlite::params;

    let dir = tempdir().unwrap();
    let (_wb, mkt) = init_databases(dir.path()).unwrap();

    // Seed 90 days of real history for a custom symbol
    let mut full_90 = Vec::new();
    let start = chrono::NaiveDate::from_ymd_opt(2026, 7, 1).unwrap();
    for i in 0..90 {
        let day = (start + chrono::Duration::days(i)).to_string();
        full_90.push((day, 10.0, 10.5, 9.8, 10.2, 500_000.0, 2.0));
    }
    let written_full =
        super::market::write_tencent_bars(&mkt.conn, vec![("600999.SH".to_string(), full_90)]);
    assert_eq!(written_full, 1);

    // Apply a 3-day incremental update slice (< 30 bars)
    let inc_3 = vec![
        (
            "2026-09-28".to_string(),
            10.2,
            10.9,
            10.1,
            10.8,
            600_000.0,
            2.5,
        ),
        (
            "2026-11-26".to_string(),
            11.0,
            11.4,
            10.9,
            11.3,
            700_000.0,
            3.0,
        ),
        (
            "2026-11-27".to_string(),
            11.3,
            11.8,
            11.2,
            11.6,
            800_000.0,
            3.4,
        ),
    ];
    let written_inc =
        super::market::write_tencent_bars(&mkt.conn, vec![("600999.SH".to_string(), inc_3)]);
    assert_eq!(written_inc, 1);

    let (cnt, min_day, max_day): (i64, String, String) = mkt
        .conn
        .query_row(
            "SELECT count(*), MIN(day), MAX(day) FROM bars_1d WHERE symbol = '600999.SH'",
            params![],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(min_day, "2026-07-01");
    assert_eq!(max_day, "2026-11-27");
    assert_eq!(cnt, 92);
}

#[test]
fn cold_start_and_cached_daily_quotes_do_not_create_intraday_prices() {
    use crate::market::QuoteHub;
    let dir = tempdir().unwrap();
    let mkt = MarketDb::open(dir.path()).unwrap();
    let symbols = vec!["600519.SH".to_owned()];
    let (provider, rows) = QuoteHub::refresh_watchlist_quotes(&mkt.conn, &symbols).unwrap();
    assert!(provider.is_empty() && rows.is_empty());
    let empty = QuoteHub::chart_series(&mkt.conn, &symbols[0], "5m").unwrap();
    assert!(empty.price_as_of.is_none() && empty.candles.is_empty());

    mkt.save_bars_1d(
        &symbols[0],
        &[("2026-11-26".into(), 80., 82., 77., 81., 1000., 1.)],
    )
    .unwrap();
    let (provider, rows) = QuoteHub::refresh_watchlist_quotes(&mkt.conn, &symbols).unwrap();
    assert!(provider.is_empty());
    assert_eq!(rows[0]["time"], "2026-11-26");
    assert_eq!(rows[0]["source"], "cache");
    assert!(rows[0]["volume_ratio"].is_null());
    let chart = QuoteHub::chart_series(&mkt.conn, &symbols[0], "5m").unwrap();
    assert_eq!(chart.latest_price, 81.);
    assert_eq!(chart.price_as_of.as_deref(), Some("2026-11-26"));
    assert!(chart.candles.is_empty());
}

#[test]
fn upgrade_removes_exact_legacy_sample_bars_preserving_replaced_rows() {
    let dir = tempdir().unwrap();
    let mkt = MarketDb::open(dir.path()).unwrap();
    seed_offline_market_data(&mkt.conn).unwrap();
    mkt.conn
        .execute(
            "UPDATE market_calendars SET source='offline_sample' WHERE source='test_fixture'",
            [],
        )
        .unwrap();
    mkt.conn
        .execute(
            "UPDATE bars_1d SET close = 321.7 WHERE symbol='600519.SH' AND day='2026-11-25'",
            [],
        )
        .unwrap();
    drop(mkt);
    let mkt = MarketDb::open(dir.path()).unwrap();
    let (count, close): (usize, f64) = mkt
        .conn
        .query_row("SELECT COUNT(*), MAX(close) FROM bars_1d", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!((count, close), (1, 321.7));
}
