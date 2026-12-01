//! 分级后台实时行情推送与预警联动引擎。
//!
//! 基于 `SubscriptionManager` 的三级采样周期（活跃主图 3s / 持仓与预警 10s / 自选池 30s），
//! 在 A 股交易时段自动同步最新行情并发布 `quote.tick`，同时触发 `AlertEngine` 与
//! `EventRouter` 推送预警卡片；并全天候每 15 秒推送全球大盘与加密货币指数 `macro.tick`。

use super::{
    AlertEngine, AlertEvent, MarketQuote, QuoteHub, SubscriptionManager, SubscriptionTier,
    current_session, fetch_live_macro_indices,
};
use crate::ai::{EventRouter, LlmConfig};
use crate::ipc::EventBus;
use crate::storage::{MarketDb, WorkbenchDb};
use crate::trade::LedgerService;
use anyhow::Result;
use chrono::{DateTime, Utc};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

static REALTIME_TICK_RUNNING: AtomicBool = AtomicBool::new(false);

fn load_llm_config(wb_conn: &Connection) -> LlmConfig {
    wb_conn
        .query_row(
            "SELECT value_json FROM app_settings WHERE key = 'llm_gateway_config'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|raw| serde_json::from_str::<LlmConfig>(&raw).ok())
        .unwrap_or_default()
        .with_key_status()
}

/// Synchronize watchlist, open position, and armed alert symbols into `SubscriptionManager`.
pub fn sync_subscriptions_from_db(wb_conn: &Connection, sub_mgr: &Arc<Mutex<SubscriptionManager>>) {
    let mut watchlist_syms: HashSet<String> = HashSet::new();
    let mut priority_syms: HashSet<String> = HashSet::new();

    if let Ok(mut stmt) = wb_conn.prepare("SELECT DISTINCT symbol FROM watchlist_items")
        && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0))
    {
        for sym in rows.flatten() {
            watchlist_syms.insert(sym);
        }
    }

    let ledger = LedgerService::new(wb_conn);
    if let Ok(accounts) = ledger.list_accounts() {
        for acc in accounts {
            if let Ok(positions) = ledger.get_positions(acc.id) {
                for pos in positions {
                    priority_syms.insert(pos.symbol);
                }
            }
        }
    }

    if let Ok(mut stmt) =
        wb_conn.prepare("SELECT DISTINCT symbol FROM alert_rules WHERE state = 'armed'")
        && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0))
    {
        for sym in rows.flatten() {
            priority_syms.insert(sym);
        }
    }

    if let Ok(mut mgr) = sub_mgr.lock() {
        for sym in watchlist_syms {
            mgr.ensure_minimum_tier(&sym, SubscriptionTier::Watchlist);
        }
        for sym in priority_syms {
            mgr.ensure_minimum_tier(&sym, SubscriptionTier::PositionsAlerts);
        }
    }
}

/// Publish `quote.tick` events, evaluate price alerts, and route triggered watcher cards.
pub fn process_quotes_and_alerts(
    wb_conn: &Connection,
    mkt_conn: &Connection,
    data_dir: &Path,
    event_bus: &EventBus,
    event_router: &EventRouter,
    quotes_json: &[Value],
    raw_quotes: &[MarketQuote],
) -> Result<(Vec<AlertEvent>, Vec<Value>)> {
    for qv in quotes_json {
        event_bus.publish("quote.tick", qv.clone());
    }

    let events = AlertEngine::new(wb_conn).evaluate_quotes(raw_quotes)?;
    if events.is_empty() {
        return Ok((events, Vec::new()));
    }

    let cfg = load_llm_config(wb_conn);

    let mut routed_cards = Vec::new();
    for ev in &events {
        event_bus.publish("alert.triggered", serde_json::to_value(ev)?);
        let trigger_price = raw_quotes
            .iter()
            .find(|q| q.symbol == ev.symbol)
            .map_or(0.0, |q| q.last);
        let routed = event_router.route_alert(
            wb_conn,
            mkt_conn,
            data_dir,
            cfg.clone(),
            ev,
            trigger_price,
            "price_trigger",
        )?;
        if routed.routed
            && let Some(card) = routed.card
        {
            event_bus.publish("watcher.card", card.clone());
            routed_cards.push(card);
        }
    }
    Ok((events, routed_cards))
}

/// Execute one 3-second real-time tick step for subscriptions, alerts, session state, and macro indices.
pub fn realtime_tick_step(
    data_dir: &Path,
    sub_mgr: &Arc<Mutex<SubscriptionManager>>,
    event_bus: &EventBus,
    event_router: &EventRouter,
    now: DateTime<Utc>,
    tick_index: u64,
) -> Result<usize> {
    if REALTIME_TICK_RUNNING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Ok(0);
    }
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            REALTIME_TICK_RUNNING.store(false, Ordering::SeqCst);
        }
    }
    let _guard = Guard;

    let session = current_session(now);

    // Every ~30s (or on tick 0): refresh subscription list from SQLite & broadcast current session status
    if tick_index.is_multiple_of(10) {
        if let Ok(wb) = WorkbenchDb::open(data_dir) {
            sync_subscriptions_from_db(&wb.conn, sub_mgr);
        }
        event_bus.publish(
            "session.status",
            json!({
                "name": format!("{:?}", session),
                "description": session.description(),
                "is_active": session.is_active(),
            }),
        );
    }

    // Every ~15s (non-test): refresh global macro indices & 24/7 crypto feeds across all tabs
    if tick_index.is_multiple_of(5) && !cfg!(test) {
        let indices = fetch_live_macro_indices();
        if !indices.is_empty() {
            event_bus.publish("macro.tick", json!({ "macro_indices": indices }));
        }
    }

    if !session.is_active() {
        return Ok(0);
    }

    let due_syms = if let Ok(mut mgr) = sub_mgr.lock() {
        mgr.get_due_symbols(now.timestamp())
    } else {
        Vec::new()
    };

    if due_syms.is_empty() {
        return Ok(0);
    }

    let wb = WorkbenchDb::open(data_dir)?;
    let mkt = MarketDb::open(data_dir)?;
    let (mut raw_quotes, quotes_json) = QuoteHub::refresh_watchlist_quotes(&mkt.conn, &due_syms)?;
    let local_now = now.with_timezone(&crate::model::shanghai()).naive_local();
    raw_quotes.retain(|q| {
        chrono::NaiveDateTime::parse_from_str(&q.time, "%Y-%m-%d %H:%M:%S")
            .is_ok_and(|time| (0..=120).contains(&(local_now - time).num_seconds()))
    });

    let _ = process_quotes_and_alerts(
        &wb.conn,
        &mkt.conn,
        data_dir,
        event_bus,
        event_router,
        &quotes_json,
        &raw_quotes,
    )?;

    Ok(due_syms.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::shanghai;
    use chrono::TimeZone;
    use tempfile::tempdir;

    #[test]
    fn syncs_tiers_and_emits_quote_tick_only_when_session_active() {
        let tmp = tempdir().unwrap();
        let (wb, mkt) = crate::storage::init_databases(tmp.path()).unwrap();
        let wl = crate::trade::WatchlistService::new(&wb.conn)
            .create_watchlist("默认自选")
            .unwrap();
        crate::trade::WatchlistService::new(&wb.conn)
            .add_item(wl.id, "600519.SH", None, &[], None)
            .unwrap();
        mkt.conn
            .execute(
                "INSERT OR REPLACE INTO bars_1d (symbol, day, open, high, low, close, volume, turnover)
                 VALUES ('600519.SH', '2026-11-27', 1500.0, 1520.0, 1490.0, 1510.0, 100000.0, 1.5)",
                [],
            )
            .unwrap();
        AlertEngine::new(&wb.conn)
            .create_rule(
                "600519.SH",
                "price_entry",
                json!({"target_price": 100.0, "condition": "gte", "desc": "触发测试"}),
                None,
            )
            .unwrap();
        drop(wb);
        drop(mkt);

        let sub_mgr = Arc::new(Mutex::new(SubscriptionManager::new()));
        let bus = EventBus::new(64);
        let router = EventRouter::new(60);

        // Closed hour (16:25 Shanghai on Fri 2026-11-27) -> syncs subscriptions, publishes session.status, 0 stock ticks
        let closed_dt = shanghai()
            .with_ymd_and_hms(2026, 11, 27, 16, 25, 0)
            .unwrap()
            .with_timezone(&Utc);
        let n_closed =
            realtime_tick_step(tmp.path(), &sub_mgr, &bus, &router, closed_dt, 0).unwrap();
        assert_eq!(n_closed, 0);

        // During trading hours offline cache can be shown, but it cannot trigger a price alert.
        let open_dt = shanghai()
            .with_ymd_and_hms(2026, 11, 27, 10, 0, 0)
            .unwrap()
            .with_timezone(&Utc);
        let n_open = realtime_tick_step(tmp.path(), &sub_mgr, &bus, &router, open_dt, 0).unwrap();
        assert!(n_open >= 1);

        let batch = bus.flush_batch();
        assert!(batch.iter().any(|e| e.topic == "quote.tick"));
        assert!(!batch.iter().any(|e| e.topic == "alert.triggered"));
        let tick = batch.iter().find(|e| e.topic == "quote.tick").unwrap();
        assert_eq!(tick.data["source"], "cache");
        assert_eq!(tick.data["time"], "2026-11-27");

        // 12 seconds later: only the armed-alert symbol (10s tier) is due; regular 30s watchlist symbols wait
        let open_12s = open_dt + chrono::Duration::seconds(12);
        let n_12s = realtime_tick_step(tmp.path(), &sub_mgr, &bus, &router, open_12s, 4).unwrap();
        assert_eq!(n_12s, 1);
    }
}
