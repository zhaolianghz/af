use crate::{
    backtest::engine::{BacktestConfig, BacktestEngine},
    lab::dsl::{BarData, CmpOp, Condition, Expr},
    market::{
        alert::{AlertEngine, AlertRule},
        feed::{SubscriptionManager, SubscriptionTier, TradingSession, current_session},
        indicator::{aggregate_bars, atr, boll, ema, macd, sma, volume_ratio},
        provider::{IntradayBar, MarketQuote},
    },
    storage::WorkbenchDb,
    trade::{
        broker::{BrokerAdapter, OrderRequest, PaperBroker},
        ledger::{FeeConfig, LedgerService, calculate_fees},
        plan::{PlanService, TradePlan, calculate_position_size},
        risk::{RiskConfig, RiskGate},
        watchlist::WatchlistService,
    },
};
use chrono::Utc;
use serde_json::json;
use std::collections::HashMap;
use tempfile::tempdir;

#[test]
fn test_ashare_position_calculator() {
    let total_assets = 1_000_000.0;
    let max_risk = 10_000.0; // 1% risk
    let entry = 100.0;
    let stop_loss = 95.0; // 5 yuan risk per share
    let target = 115.0; // 15 yuan reward per share

    let res =
        calculate_position_size(total_assets, max_risk, entry, stop_loss, Some(target)).unwrap();
    // 10000 / 5 = 2000 shares (multiple of 100)
    assert_eq!(res.planned_qty, 2000);
    assert_eq!(res.planned_capital, 200_000.0);
    assert_eq!(res.capital_ratio, 0.20);
    assert_eq!(res.risk_reward_ratio, 3.0); // 15 / 5 = 3.0
    assert_eq!(res.total_risk_amt, 10_000.0);
}

#[test]
fn test_ashare_fees_and_t_plus_one_ledger() {
    let d = tempdir().unwrap();
    let wb = WorkbenchDb::open(d.path()).unwrap();
    let svc = LedgerService::new(&wb.conn);

    // Default paper account has 1,000,000 cash
    let acc = svc.get_account(1).unwrap();
    assert_eq!(acc.cash, 1_000_000.0);

    // Fee calculation test
    let fee_cfg = FeeConfig::default();
    // Buy 1000 shares @ 100 = 100,000 amount
    // Commission = 100,000 * 0.00025 = 25.0
    // Transfer = 100,000 * 0.00001 = 1.0
    // Stamp = 0
    let (comm, stamp, trans) = calculate_fees("BUY", 100.0, 1000, &fee_cfg);
    assert_eq!(comm, 25.0);
    assert_eq!(stamp, 0.0);
    assert_eq!(trans, 1.0);

    // Sell 1000 shares @ 100
    // Stamp = 100,000 * 0.0005 = 50.0
    let (s_comm, s_stamp, s_trans) = calculate_fees("SELL", 100.0, 1000, &fee_cfg);
    assert_eq!(s_comm, 25.0);
    assert_eq!(s_stamp, 50.0);
    assert_eq!(s_trans, 1.0);

    // Execute Buy
    let fill = svc
        .record_fill(1, "600519.SH", "BUY", 1000, 100.0, None, None, None, None)
        .unwrap();
    assert_eq!(fill.qty, 1000);

    let summary = svc.get_account_summary(1).unwrap();
    assert_eq!(summary.positions.len(), 1);
    let pos = &summary.positions[0];
    assert_eq!(pos.symbol, "600519.SH");
    assert_eq!(pos.total_qty, 1000);
    // A-Share T+1 rule: today's buy CANNOT be sold today!
    assert_eq!(pos.sellable_qty, 0);

    // Trying to sell today must fail
    let sell_res = svc.record_fill(1, "600519.SH", "SELL", 500, 105.0, None, None, None, None);
    assert!(sell_res.is_err());
    assert!(sell_res.unwrap_err().to_string().contains("T+1 规则限制"));
}

#[test]
fn test_risk_gate_limits() {
    let gate = RiskGate::new(RiskConfig {
        max_single_stock_ratio: 0.20,
        max_total_position_ratio: 0.95,
        min_cash_reserve_ratio: 0.05,
        max_drawdown_limit: 0.15,
        block_st_stocks: true,
    });

    // 1. Single stock ratio exceeded: buying 300,000 out of 1,000,000 total assets (30% > 20%)
    let res = gate.evaluate_order(
        "600519.SH",
        "BUY",
        3000,
        100.0,
        1_000_000.0,
        1_000_000.0,
        0.0,
        0.0,
        false,
        false,
    );
    assert!(!res.passed);
    assert!(res.errors[0].contains("单票持仓集中度超限"));

    // 2. ST stock blocked
    let res_st = gate.evaluate_order(
        "*ST测试",
        "BUY",
        100,
        10.0,
        1_000_000.0,
        1_000_000.0,
        0.0,
        0.0,
        true,
        false,
    );
    assert!(!res_st.passed);
    assert!(res_st.errors[0].contains("ST/风险警示股"));

    // 3. Limit-up stock blocked
    let res_up = gate.evaluate_order(
        "000001.SZ",
        "BUY",
        100,
        10.0,
        1_000_000.0,
        1_000_000.0,
        0.0,
        0.0,
        false,
        true,
    );
    assert!(!res_up.passed);
    assert!(res_up.errors[0].contains("涨停板"));
}

#[test]
fn test_paper_broker_integration() {
    let d = tempdir().unwrap();
    let wb = WorkbenchDb::open(d.path()).unwrap();
    let ledger = LedgerService::new(&wb.conn);
    let broker = PaperBroker::new(ledger, None);

    let req = OrderRequest {
        account_id: 1,
        symbol: "600519.SH".into(),
        side: "BUY".into(),
        price: 100.0,
        qty: 1000,
        plan_id: None,
        source_run_id: None,
    };

    let preview = broker.preview_order(&req).unwrap();
    assert!(preview.risk_check.passed);
    assert_eq!(preview.total_amount, 100_000.0);
    assert_eq!(preview.total_fee, 26.0);

    let receipt = broker.submit_order(&req, &preview.confirm_token).unwrap();
    assert_eq!(receipt.symbol, "600519.SH");
    assert_eq!(receipt.qty, 1000);
    let replay = broker.submit_order(&req, &preview.confirm_token).unwrap();
    assert_eq!(replay.fill_id, receipt.fill_id);
    assert_eq!(broker.ledger.list_fills(1, 10).unwrap().len(), 1);
    let mut edited = req;
    edited.price = 99.0;
    assert!(
        broker
            .submit_order(&edited, &preview.confirm_token)
            .is_err()
    );
}

#[test]
fn test_market_indicators_and_aggregation() {
    let prices = vec![10.0, 11.0, 12.0, 13.0, 14.0, 15.0];
    let ma3 = sma(&prices, 3);
    assert_eq!(ma3[0], None);
    assert_eq!(ma3[1], None);
    assert_eq!(ma3[2], Some(11.0)); // (10+11+12)/3
    assert_eq!(ma3[3], Some(12.0)); // (11+12+13)/3

    let ema3 = ema(&prices, 3);
    assert!(ema3[2].is_some());

    let (dif, dea, macd_bar) = &macd(&prices, 2, 4, 2)[3];
    assert!(dif.is_some());

    let bars_1m = vec![
        IntradayBar {
            timestamp: "09:31".into(),
            open: 10.0,
            high: 11.0,
            low: 9.9,
            close: 10.5,
            volume: 100.0,
            turnover: 1000.0,
        },
        IntradayBar {
            timestamp: "09:32".into(),
            open: 10.5,
            high: 12.0,
            low: 10.4,
            close: 11.8,
            volume: 200.0,
            turnover: 2300.0,
        },
    ];
    let bars_2m = aggregate_bars(&bars_1m, 2);
    assert_eq!(bars_2m.len(), 1);
    assert_eq!(bars_2m[0].open, 10.0);
    assert_eq!(bars_2m[0].close, 11.8);
    assert_eq!(bars_2m[0].high, 12.0);
    assert_eq!(bars_2m[0].low, 9.9);
    assert_eq!(bars_2m[0].volume, 300.0);
}

#[test]
fn test_strategy_dsl_ast() {
    let bars = vec![
        BarData {
            date: "2026-01-01".into(),
            open: 10.0,
            high: 11.0,
            low: 9.0,
            close: 10.0,
            volume: 100.0,
        },
        BarData {
            date: "2026-01-02".into(),
            open: 10.0,
            high: 11.0,
            low: 9.0,
            close: 12.0,
            volume: 200.0,
        },
        BarData {
            date: "2026-01-03".into(),
            open: 12.0,
            high: 14.0,
            low: 11.5,
            close: 13.5,
            volume: 300.0,
        },
    ];

    // Condition: Close > Sma(Close, 2)
    let cond = Condition::Compare {
        left: Expr::Close,
        cmp: CmpOp::Gt,
        right: Expr::Sma(Box::new(Expr::Close), 2),
    };

    let signals = cond.evaluate(&bars);
    assert_eq!(signals.len(), 3);
    assert_eq!(signals[0], false); // MA window not ready
    assert_eq!(signals[1], true); // 12 > (10+12)/2 = 11
    assert_eq!(signals[2], true); // 13.5 > (12+13.5)/2 = 12.75
}

#[test]
fn test_portfolio_backtest_with_ashare_rules() {
    let mut bars_map = HashMap::new();
    let mut calendar = Vec::new();

    let sym = "600519.SH".to_string();
    let mut bars = Vec::new();

    for i in 1..=30 {
        let date = format!("2026-01-{:02}", i);
        calendar.push(date.clone());
        let close = 100.0 + (i as f64) * 2.0;
        bars.push(BarData {
            date,
            open: close - 1.0,
            high: close + 2.0,
            low: close - 2.0,
            close,
            volume: 100_000.0,
        });
    }
    bars_map.insert(sym.clone(), bars);

    let entry_cond = Condition::Compare {
        left: Expr::Close,
        cmp: CmpOp::Gt,
        right: Expr::Sma(Box::new(Expr::Close), 5),
    };

    let engine = BacktestEngine::new(BacktestConfig {
        initial_cash: 1_000_000.0,
        max_positions: 5,
        stop_loss_pct: Some(0.05),
        take_profit_pct: Some(0.15),
        max_hold_days: Some(10),
        commission_rate: 0.00025,
        stamp_duty_rate: 0.0005,
        min_commission: 5.0,
        transfer_rate: 0.00001,
    });

    let res = engine
        .run(&[sym], &bars_map, &calendar, &entry_cond, None)
        .unwrap();
    assert!(res.total_return_pct > 0.0);
    assert!(res.daily_nav.len() == 30);
    assert!(!res.trades.is_empty());
}

#[test]
fn test_market_profiles_and_multi_market() {
    use crate::market::MarketProfile;

    let cna = MarketProfile::cn_a();
    assert_eq!(cna.market_id, "CN_A");
    assert_eq!(cna.lot_size, 100);
    assert_eq!(cna.settlement_days, 1);
    assert_eq!(cna.price_limit_pct, Some(0.10));

    let us = MarketProfile::us();
    assert_eq!(us.market_id, "US");
    assert_eq!(us.lot_size, 1);
    assert_eq!(us.settlement_days, 0);
    assert_eq!(us.price_limit_pct, None);

    let hk = MarketProfile::hk();
    assert_eq!(hk.market_id, "HK");
    assert_eq!(hk.currency, "HKD");

    let jp = MarketProfile::jp();
    assert_eq!(jp.market_id, "JP");
    assert_eq!(jp.currency, "JPY");
    assert_eq!(jp.lot_size, 100);

    let kr = MarketProfile::kr();
    assert_eq!(kr.market_id, "KR");
    assert_eq!(kr.currency, "KRW");
    assert_eq!(kr.price_limit_pct, Some(0.30));

    let crypto = MarketProfile::crypto();
    assert_eq!(crypto.market_id, "CRYPTO");
    assert_eq!(crypto.currency, "USDT");
    assert_eq!(crypto.settlement_days, 0);

    let defaults = MarketProfile::default_profiles();
    assert_eq!(defaults.len(), 6);
    let ids: Vec<&str> = defaults.iter().map(|p| p.market_id.as_str()).collect();
    assert!(ids.contains(&"CN_A"));
    assert!(ids.contains(&"HK"));
    assert!(ids.contains(&"US"));
    assert!(ids.contains(&"JP"));
    assert!(ids.contains(&"KR"));
    assert!(ids.contains(&"CRYPTO"));
}

#[test]
fn test_macro_indices_generation() {
    use crate::market::generate_macro_indices;

    let quotes = generate_macro_indices();
    assert!(quotes.len() >= 10);

    // Verify presence of all major markets and crypto
    let categories: Vec<&str> = quotes.iter().map(|q| q.category.as_str()).collect();
    assert!(categories.contains(&"CN_A"));
    assert!(categories.contains(&"HK"));
    assert!(categories.contains(&"US"));
    assert!(categories.contains(&"APAC"));
    assert!(categories.contains(&"CRYPTO"));

    // Verify symbols
    let symbols: Vec<&str> = quotes.iter().map(|q| q.symbol.as_str()).collect();
    assert!(symbols.contains(&"000001.SH"));
    assert!(symbols.contains(&"HSI"));
    assert!(symbols.contains(&"IXIC"));
    assert!(symbols.contains(&"N225"));
    assert!(symbols.contains(&"KOSPI"));
    assert!(symbols.contains(&"BTCUSDT"));
    assert!(symbols.contains(&"ETHUSDT"));

    // Check crypto 24/7 flag and positive prices
    for q in &quotes {
        assert!(q.price > 0.0);
        assert!(!q.session_desc.is_empty());
        if q.category == "CRYPTO" {
            assert!(q.is_crypto);
            assert_eq!(q.session_desc, "24/7 交易中");
            assert!(q.is_active);
        }
    }
}

#[test]
fn test_sector_momentum_and_market_rumors() {
    use crate::market::{generate_market_rumors, generate_sector_momentum};

    let sectors = generate_sector_momentum();
    assert!(sectors.len() >= 6);

    let gainers: Vec<_> = sectors.iter().filter(|s| s.direction == "gain").collect();
    let losers: Vec<_> = sectors.iter().filter(|s| s.direction == "loss").collect();
    assert!(!gainers.is_empty(), "必须包含领涨题材");
    assert!(!losers.is_empty(), "必须包含领跌题材");

    // 验证领涨题材包含推荐龙头标的
    for g in &gainers {
        assert!(g.chg_5d > 0.0);
        assert!(!g.key_stock.symbol.is_empty());
        assert!(!g.key_stock.name.is_empty());
        assert!(g.key_stock.price > 0.0);
        assert!(g.key_stock.role_tag.contains("推荐龙头"));
    }

    // 验证领跌题材包含跌幅最大标的
    for l in &losers {
        assert!(l.chg_5d < 0.0);
        assert!(!l.key_stock.symbol.is_empty());
        assert!(!l.key_stock.name.is_empty());
        assert!(l.key_stock.price > 0.0);
        assert!(l.key_stock.role_tag.contains("跌幅最大"));
    }

    // 验证小作文包含可靠度与风险提示
    let rumors = generate_market_rumors();
    assert!(rumors.len() >= 3);
    for r in &rumors {
        assert!(!r.title.is_empty());
        assert!(!r.reliability.is_empty());
        assert!(!r.ai_risk_alert.is_empty());
        assert!(!r.related_symbols.is_empty());
    }
}

#[test]
fn test_three_tier_memory_service() {
    use crate::memory::{EpisodicSnapshot, MemoryService, SemanticEntity};

    let d = tempdir().unwrap();
    let wb = WorkbenchDb::open(d.path()).unwrap();
    let mem = MemoryService::new(&wb.conn);

    // 1. Procedural Rules
    let rules = mem.list_rules().unwrap();
    assert!(!rules.is_empty()); // Seeding worked

    // Verify system rule cannot be deleted
    let sys_rule = rules.iter().find(|r| r.is_system).unwrap();
    assert!(mem.delete_rule(sys_rule.id).is_err());

    // Create custom rule & toggle
    let custom = mem
        .create_rule("RULE_CUSTOM_01", "测试自定义纪律", "测试内容", "custom")
        .unwrap();
    assert_eq!(custom.title, "测试自定义纪律");
    mem.toggle_rule(custom.id, false).unwrap();
    let active_rules = mem.get_active_rules(Some("custom")).unwrap();
    assert!(active_rules.is_empty());

    // 2. Semantic Entities
    let ent = mem.get_entity("600519").unwrap().unwrap();
    assert_eq!(ent.name, "贵州茅台");
    assert!(!ent.historical_lessons.is_empty());

    // 3. Episodic Snapshots
    let ep_id = mem
        .create_episode(&EpisodicSnapshot {
            id: 0,
            date: "2026-11-22".to_string(),
            symbol: "600519".to_string(),
            session_phase: "intra_day".to_string(),
            trigger_event: "突破20日高点".to_string(),
            context_summary: "放量突破".to_string(),
            decision_action: "买入500股".to_string(),
            actual_outcome: Some("日内浮盈+2.3%".to_string()),
            review_notes: Some("严格执行计划".to_string()),
            tags: vec!["突破".to_string(), "茅台".to_string()],
            created_at: String::new(),
        })
        .unwrap();
    assert!(ep_id > 0);
    let ep_list = mem.list_episodes(Some("600519"), 10).unwrap();
    assert_eq!(ep_list.len(), 1);

    // 4. Memory Proposals
    let prop_id = mem
        .create_proposal(
            "new_rule",
            Some("RULE_TEST"),
            "提议新纪律",
            "测试理由",
            &json!({"rule_code": "RULE_AUTO_99", "title": "提议新纪律", "content": "自动生成的纪律", "category": "risk"}),
        )
        .unwrap();
    let props = mem.list_proposals(Some("pending")).unwrap();
    assert_eq!(props.len(), 1);

    // Accept proposal
    mem.resolve_proposal(prop_id, "accept").unwrap();
    let accepted_rule = mem
        .list_rules()
        .unwrap()
        .into_iter()
        .find(|r| r.rule_code == "RULE_AUTO_99");
    assert!(accepted_rule.is_some());

    // 5. Search
    let search_res = mem.search_memory("茅台").unwrap();
    assert!(!search_res.matched_entities.is_empty());
}

#[test]
fn test_risk_gate_with_memory_rules() {
    use crate::memory::MemoryService;

    let d = tempdir().unwrap();
    let wb = WorkbenchDb::open(d.path()).unwrap();
    let mem = MemoryService::new(&wb.conn);
    let active_rules = mem.get_active_rules(Some("risk")).unwrap();

    let gate = RiskGate::new(RiskConfig::default());

    // Total assets 1,000,000. Risk 25,000 > 2.0% -> violates RULE_RISK_001
    let check = gate.evaluate_plan(
        "600519",
        100.0,
        95.0,
        5000,
        25_000.0,
        1_000_000.0,
        1_000_000.0,
        &active_rules,
    );
    assert!(!check.passed);
    assert!(check.errors.iter().any(|e| e.contains("触发纪律硬约束")));
}

#[test]
fn test_multi_agent_orchestrator_and_palette() {
    use crate::ai::{AgentOrchestrator, LlmConfig};

    let d = tempdir().unwrap();
    let wb = WorkbenchDb::open(d.path()).unwrap();

    let mut orch = AgentOrchestrator::new(&wb.conn, LlmConfig::default());

    // Test Scanner
    let scan_res = orch
        .run_agent("scanner", &json!({"query": "放量突破"}))
        .unwrap();
    assert_eq!(scan_res["status"], "success");
    assert!(scan_res["candidates"].as_array().unwrap().len() >= 3);

    // Test Planner
    let plan_res = orch
        .run_agent("planner", &json!({"symbol": "600519", "account_id": 1}))
        .unwrap();
    assert_eq!(plan_res["status"], "success");
    assert_eq!(plan_res["draft"]["symbol"], "600519");
    assert!(plan_res["draft"]["planned_qty"].as_i64().unwrap() >= 100);

    // Test Watcher
    let watch_res = orch
        .run_agent(
            "watcher",
            &json!({"symbol": "600519", "rule_type": "plan_entry", "trigger_price": 100.5}),
        )
        .unwrap();
    assert_eq!(watch_res["status"], "success");
    assert!(
        watch_res["card"]["trigger_fact"]
            .as_str()
            .unwrap()
            .contains("600519")
    );

    // Test Reviewer
    let rev_res = orch
        .run_agent("reviewer", &json!({"account_id": 1}))
        .unwrap();
    assert_eq!(rev_res["status"], "success");
    assert_eq!(rev_res["report"]["fill_count"], 0);
    assert!(rev_res["report"]["discipline_adherence_rate"].is_null());
    assert_eq!(rev_res["report"]["proposed_rules"], json!([]));

    // Test Command Palette (Cmd+K)
    let pal_res = orch.command_palette("为贵州茅台起草买入计划").unwrap();
    assert_eq!(pal_res["role"], "planner");

    let pal_rev = orch.command_palette("今日收盘复盘").unwrap();
    assert_eq!(pal_rev["role"], "reviewer");
}

#[test]
fn test_alert_engine_watcher_integration() {
    let d = tempdir().unwrap();
    let wb = WorkbenchDb::open(d.path()).unwrap();
    let engine = AlertEngine::new(&wb.conn);

    let _ = engine
        .create_rule(
            "600519",
            "price_entry",
            json!({
                "target_price": 100.0,
                "condition": "lte",
                "desc": "到达入场带"
            }),
            None,
        )
        .unwrap();

    let quotes = vec![MarketQuote {
        symbol: "600519".to_string(),
        name: Some("贵州茅台".to_string()),
        last: 99.5,
        open: 100.0,
        high: 100.5,
        low: 99.0,
        close_prev: 100.0,
        pct_chg: -0.5,
        volume: 50000.0,
        turnover: 5000000.0,
        time: Utc::now().to_rfc3339(),
    }];

    let results = engine.evaluate_quotes_with_watcher(&quotes).unwrap();
    assert_eq!(results.len(), 1);
    let (ev, card_opt) = &results[0];
    assert_eq!(ev.symbol, "600519");
    assert!(card_opt.is_some());
    let card = card_opt.as_ref().unwrap();
    assert_eq!(card.trigger_price, 99.5);
    assert!(!card.evidence_ids.is_empty());
}

#[test]
fn daily_review_uses_shanghai_dates_and_preserves_concurrent_note_edits() {
    let dir = tempdir().unwrap();
    let wb = WorkbenchDb::open(dir.path()).unwrap();
    let ledger = LedgerService::new(&wb.conn);
    for time in [
        "2026-11-21T15:59:00Z",
        "2026-11-21T16:01:00Z",
        "2026-11-22 09:30:00",
    ] {
        ledger
            .record_fill(
                1,
                "600519.SH",
                "BUY",
                100,
                20.,
                Some(time),
                None,
                None,
                None,
            )
            .unwrap();
    }
    let day = "2026-11-22";
    let review = crate::trade::review::DayExecution::load(&wb.conn, 1, day.into()).unwrap();
    assert_eq!(review.fills.len(), 2);
    assert_eq!(review.linked_count, 0);
    let second = WorkbenchDb::open(dir.path()).unwrap();
    wb.save_daily_note(1, day, "第一版", "").unwrap();
    second.save_daily_note(1, day, "第二版", "第一版").unwrap();
    assert!(wb.save_daily_note(1, day, "过期草稿", "第一版").is_err());
    wb.save_daily_note(1, day, "第二版", "第一版").unwrap();
    assert_eq!(wb.daily_note(1, day).unwrap(), "第二版");
    assert!(wb.daily_note(1, "2026-11-21").unwrap().is_empty());
    assert_eq!(
        wb.conn
            .query_row("SELECT count(*) FROM trade_journals", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
}
