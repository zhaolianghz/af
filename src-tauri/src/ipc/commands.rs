use crate::ai::{AgentRuntime, EventRouter, LlmConfig};
use crate::ai_pick;
use crate::automation::{self, ScheduledTaskUpsert};
use crate::backtest::engine::{BacktestConfig, BacktestEngine};
use crate::ipc::bus::EventBus;
use crate::ipc::protocol::ServerEvent;
use crate::lab;
use crate::market::{
    AlertEngine, MarketQuote, QuoteHub, SubscriptionManager, SubscriptionTier, current_session,
    fetch_live_macro_indices, load_desk_intelligence, process_quotes_and_alerts,
    sync_subscriptions_from_db,
};
use crate::market_mcp;
use crate::memory::{MemoryService, SemanticEntity};
use crate::model::Config;
use crate::skills::registry::load_market_universe;
use crate::skills::{SkillService, import_skill_zip};
use crate::source::Source;
use crate::storage::{
    MarketDb, WorkbenchDb, append_diag_log, db_stats, export_encrypted_backup,
    export_redacted_diagnostics, restore_encrypted_backup,
};
use crate::store::Store;
use crate::trade::{
    AccountSummary, LedgerService, PlanService, RiskConfig, RiskGate, RiskSkillBinding, TradePlan,
    WatchlistService,
    broker::{BrokerAdapter, OrderRequest, PaperBroker},
    calculate_position_size, resolve_risk_config,
    review::DayExecution,
    save_risk_binding, sync_risk_config_to_redline_skill,
};
use anyhow::Context;
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use chrono::Utc;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use tauri::{State, WebviewWindow, ipc::Channel};

pub struct AppState {
    pub data_dir: PathBuf,
    pub init_error: Option<String>,
    pub event_bus: Arc<EventBus>,
    pub event_router: Arc<EventRouter>,
    pub sub_manager: Arc<Mutex<SubscriptionManager>>,
    pub stream_channels: Arc<Mutex<HashMap<String, Channel<Vec<ServerEvent>>>>>,
    pub db_rw_lock: Arc<RwLock<()>>,
    pub restore_paused: Arc<AtomicBool>,
    pub cancel_tokens: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppPreferences {
    pub default_market: String,
    pub offline_demo_mode: bool,
    pub disclaimer_accepted_at: Option<String>,
    pub onboarding_completed: bool,
}

impl Default for AppPreferences {
    fn default() -> Self {
        Self {
            default_market: "CN_A".to_string(),
            offline_demo_mode: false,
            disclaimer_accepted_at: None,
            onboarding_completed: false,
        }
    }
}

fn load_app_preferences(wb: &WorkbenchDb) -> AppPreferences {
    wb.get_setting("app_preferences")
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value::<AppPreferences>(v).ok())
        .unwrap_or_default()
}

struct RestorePauseGuard(Arc<AtomicBool>);
impl Drop for RestorePauseGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

struct CancelTokenGuard {
    map: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    key: String,
}
impl Drop for CancelTokenGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.map.lock() {
            guard.remove(&self.key);
        }
    }
}

fn ensure_not_restoring(flag: &AtomicBool) -> Result<(), String> {
    if flag.load(Ordering::Acquire) {
        return Err("数据库备份恢复正在进行，请稍候再试".to_string());
    }
    Ok(())
}

async fn spawn_blocking_db<F>(state: &State<'_, AppState>, f: F) -> Result<Value, String>
where
    F: FnOnce(&Path) -> Result<Value, String> + Send + 'static,
{
    ensure_not_restoring(&state.restore_paused)?;
    let dir = state.data_dir.clone();
    let lock = state.db_rw_lock.clone();
    tokio::task::spawn_blocking(move || {
        let _guard = lock
            .read()
            .map_err(|_| "数据库读写锁状态异常，请重启应用".to_string())?;
        f(&dir)
    })
    .await
    .map_err(|e| format!("异步任务执行异常: {e}"))?
}

fn register_cancel_token(
    tokens: &Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    key: &str,
) -> (Arc<AtomicBool>, CancelTokenGuard) {
    let flag = Arc::new(AtomicBool::new(false));
    if let Ok(mut map) = tokens.lock() {
        if let Some(prev) = map.get(key) {
            prev.store(true, Ordering::Relaxed);
        }
        map.insert(key.to_string(), flag.clone());
    }
    let guard = CancelTokenGuard {
        map: tokens.clone(),
        key: key.to_string(),
    };
    (flag, guard)
}

#[tauri::command]
pub fn cancel_task(state: State<'_, AppState>, task_key: String) -> Result<Value, String> {
    let cancelled = if let Ok(map) = state.cancel_tokens.lock()
        && let Some(flag) = map.get(&task_key)
    {
        flag.store(true, Ordering::Relaxed);
        true
    } else {
        false
    };
    Ok(json!({ "cancelled": cancelled, "task_key": task_key }))
}

fn err_str(e: anyhow::Error) -> String {
    format!("{e:#}")
}

fn load_llm_config(wb: &WorkbenchDb) -> LlmConfig {
    wb.get_setting("llm_gateway_config")
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value::<LlmConfig>(v).ok())
        .unwrap_or_default()
        .with_key_status()
}

fn load_risk_config(wb: &WorkbenchDb) -> RiskConfig {
    resolve_risk_config(&wb.conn).0
}

fn enrich_account_summary_with_market(
    mkt_conn: &rusqlite::Connection,
    summary: &mut AccountSummary,
    refresh_live: bool,
) {
    let pos_syms: Vec<String> = summary.positions.iter().map(|p| p.symbol.clone()).collect();
    if pos_syms.is_empty() {
        return;
    }
    if refresh_live && !cfg!(test) {
        let _ = crate::storage::refresh_live_quotes_batch(mkt_conn, &pos_syms);
    }
    if let Ok(quotes) = QuoteHub::snapshots_from_cache(mkt_conn, &pos_syms) {
        let map: std::collections::HashMap<String, (Option<String>, f64)> = quotes
            .into_iter()
            .map(|q| (q.symbol, (q.name, q.last)))
            .collect();
        LedgerService::apply_market_prices(summary, &map);
    }
}

#[tauri::command]
pub fn subscribe_stream(
    window: WebviewWindow,
    state: State<'_, AppState>,
    channel: Channel<Vec<ServerEvent>>,
) -> Result<(), String> {
    if let Ok(mut map) = state.stream_channels.lock() {
        map.insert(window.label().to_string(), channel);
    }
    Ok(())
}

// ============================================================================
// Page 1: 今日盯盘 (Desk)
// ============================================================================

#[tauri::command]
pub async fn desk_bootstrap(
    state: State<'_, AppState>,
    account_id: Option<i64>,
) -> Result<Value, String> {
    ensure_not_restoring(&state.restore_paused)?;
    let dir = state.data_dir.clone();
    let lock = state.db_rw_lock.clone();
    let sub_mgr = state.sub_manager.clone();
    let init_err = state.init_error.clone();
    tokio::task::spawn_blocking(move || {
        let _guard = lock
            .read()
            .map_err(|_| "数据库读写锁状态异常，请重启应用".to_string())?;
        let wb = WorkbenchDb::open(&dir).map_err(err_str)?;
        let mkt = MarketDb::open(&dir).map_err(err_str)?;
        let aid = account_id.unwrap_or(1);

        let session = current_session(Utc::now());
        let macro_indices = fetch_live_macro_indices();
        let (sectors, rumors, offline_demo_mode) = load_desk_intelligence(&wb.conn);
        let preferences = load_app_preferences(&wb);

        let wl_svc = WatchlistService::new(&wb.conn);
        let mut watchlists = wl_svc.list_watchlists().map_err(err_str)?;
        if watchlists.is_empty() {
            let wl = wl_svc.create_watchlist("默认自选").map_err(err_str)?;
            watchlists.push(wl);
        }
        let active_wl_id = watchlists.first().map(|w| w.id).unwrap_or(1);
        let mut wl_items = wl_svc.get_items(active_wl_id).map_err(err_str)?;

        // Auto-seed watchlist from source config symbols (when custom) or representative stocks on first boot
        if wl_items.is_empty() {
            let seed_symbols = Store::open(&dir)
                .ok()
                .and_then(|s| s.config().ok().flatten())
                .map(|c| c.symbols)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    vec![
                        "600519.SH".to_string(),
                        "603728.SH".to_string(),
                        "688012.SH".to_string(),
                        "300308.SZ".to_string(),
                        "000001.SZ".to_string(),
                    ]
                });
            for sym in &seed_symbols {
                let _ = wl_svc.add_item(active_wl_id, sym, None, &["自选".into()], None);
            }
            wl_items = wl_svc.get_items(active_wl_id).map_err(err_str)?;
        }

        for item in &mut wl_items {
            if let Ok(resolved) = crate::storage::resolve_instrument_symbol(&mkt.conn, &item.symbol)
                && resolved != item.symbol
            {
                let _ = wb.conn.execute(
                    "UPDATE OR IGNORE watchlist_items SET symbol = ?1 WHERE id = ?2",
                    rusqlite::params![resolved, item.id],
                );
                item.symbol = resolved;
            }
        }

        let symbols: Vec<String> = wl_items.iter().map(|i| i.symbol.clone()).collect();
        if !symbols.is_empty() {
            let _ = crate::storage::hydrate_bars_from_tencent(&mkt.conn, &symbols, 90);
        }
        let active_symbol = symbols
            .first()
            .cloned()
            .unwrap_or_else(|| "603728.SH".to_string());
        let _ = crate::storage::refresh_symbol_daily_from_tencent(&mkt.conn, &active_symbol, 90);
        let _ = crate::storage::hydrate_intraday_from_tencent(&mkt.conn, &active_symbol, "5m");
        let (_, quotes) =
            QuoteHub::refresh_watchlist_quotes(&mkt.conn, &symbols).map_err(err_str)?;
        let chart = QuoteHub::chart_series(&mkt.conn, &active_symbol, "5m").map_err(err_str)?;
        sync_subscriptions_from_db(&wb.conn, &sub_mgr);
        if let Ok(mut mgr) = sub_mgr.lock() {
            mgr.set_active_chart(Some(&active_symbol));
        }

        let plans = PlanService::new(&wb.conn)
            .list_plans_filtered(Some(aid), Some("active"), None)
            .map_err(err_str)?;
        let alerts = AlertEngine::new(&wb.conn)
            .list_events(30)
            .map_err(err_str)?;
        let alert_rules = AlertEngine::new(&wb.conn)
            .list_rules(None)
            .map_err(err_str)?;
        let mut account = LedgerService::new(&wb.conn)
            .get_account_summary(aid)
            .map_err(err_str)?;
        enrich_account_summary_with_market(&mkt.conn, &mut account, false);
        let entity = MemoryService::new(&wb.conn)
            .get_entity(&active_symbol)
            .map_err(err_str)?;

        Ok(json!({
            "session": {
                "name": format!("{:?}", session),
                "description": session.description(),
                "is_active": session.is_active(),
            },
            "macro_indices": macro_indices,
            "sectors": sectors,
            "sector_snapshot": crate::market::sector::momentum::cached(&mkt.conn).ok().flatten(),
            "rumors": rumors,
            "offline_demo_mode": offline_demo_mode,
            "preferences": preferences,
            "init_error": init_err,
            "watchlists": watchlists,
            "watchlist_items": wl_items,
            "quotes": quotes,
            "chart": chart,
            "plans": plans,
            "alerts": alerts,
            "alert_rules": alert_rules,
            "account": account,
            "entity": entity,
        }))
    })
    .await
    .map_err(|e| format!("启动加载异常: {e}"))?
}

#[tauri::command]
pub async fn desk_chart(
    state: State<'_, AppState>,
    symbol: String,
    period: String,
) -> Result<Value, String> {
    ensure_not_restoring(&state.restore_paused)?;
    let dir = state.data_dir.clone();
    let lock = state.db_rw_lock.clone();
    let sub_mgr = state.sub_manager.clone();
    tokio::task::spawn_blocking(move || {
        let _guard = lock
            .read()
            .map_err(|_| "数据库读写锁状态异常，请重启应用".to_string())?;
        let wb = WorkbenchDb::open(&dir).map_err(err_str)?;
        let mkt = MarketDb::open(&dir).map_err(err_str)?;
        let resolved = crate::storage::resolve_instrument_symbol(&mkt.conn, &symbol)
            .unwrap_or_else(|_| symbol.trim().to_uppercase());
        if let Ok(mut mgr) = sub_mgr.lock() {
            mgr.set_active_chart(Some(&resolved));
        }
        sync_subscriptions_from_db(&wb.conn, &sub_mgr);
        let _ = crate::storage::refresh_symbol_daily_from_tencent(&mkt.conn, &resolved, 90);
        if matches!(period.as_str(), "1m" | "5m" | "5d" | "15m" | "60m") {
            let _ = crate::storage::hydrate_intraday_from_tencent(&mkt.conn, &resolved, &period);
        }
        let chart = QuoteHub::chart_series(&mkt.conn, &resolved, &period).map_err(err_str)?;
        let entity = MemoryService::new(&wb.conn)
            .get_entity(&resolved)
            .map_err(err_str)?;
        let plans = PlanService::new(&wb.conn)
            .list_plans_filtered(None, Some("active"), Some(&resolved))
            .map_err(err_str)?;
        Ok(json!({
            "chart": chart,
            "entity": entity,
            "plans": plans,
        }))
    })
    .await
    .map_err(|e| format!("K线加载异常: {e}"))?
}

#[tauri::command]
pub async fn desk_sector_momentum(state: State<'_, AppState>) -> Result<Value, String> {
    spawn_blocking_db(&state, |dir| {
        let market = MarketDb::open(dir).map_err(err_str)?;
        match crate::market::sector::momentum::refresh(&market.conn) {
            Ok(snapshot) => Ok(json!({ "snapshot": snapshot })),
            Err(error) => Ok(json!({
                "snapshot": crate::market::sector::momentum::cached(&market.conn).map_err(err_str)?,
                "error": format!("{error:#}"),
            })),
        }
    })
    .await
}

#[tauri::command]
pub async fn desk_macro_indices() -> Result<Value, String> {
    tokio::task::spawn_blocking(|| Ok(json!({ "macro_indices": fetch_live_macro_indices() })))
        .await
        .map_err(|e| format!("大盘指数刷新异常: {e}"))?
}

#[tauri::command]
pub async fn desk_watchlist_refresh(state: State<'_, AppState>) -> Result<Value, String> {
    spawn_blocking_db(&state, |dir| {
        let wb = WorkbenchDb::open(dir).map_err(err_str)?;
        let mkt = MarketDb::open(dir).map_err(err_str)?;
        let wl_svc = WatchlistService::new(&wb.conn);
        let watchlists = wl_svc.list_watchlists().map_err(err_str)?;
        let active_wl_id = watchlists.first().map(|w| w.id).unwrap_or(1);
        let wl_items = wl_svc.get_items(active_wl_id).map_err(err_str)?;
        let symbols: Vec<String> = wl_items.iter().map(|i| i.symbol.clone()).collect();
        if !symbols.is_empty() {
            let _ = crate::storage::hydrate_bars_from_tencent(&mkt.conn, &symbols, 90);
        }
        let (_, quotes) =
            QuoteHub::refresh_watchlist_quotes(&mkt.conn, &symbols).map_err(err_str)?;
        Ok(json!({ "quotes": quotes }))
    })
    .await
}

#[tauri::command]
pub fn desk_search_symbols(state: State<'_, AppState>, query: String) -> Result<Value, String> {
    let mkt = MarketDb::open(&state.data_dir).map_err(err_str)?;
    let items = mkt.search_instruments(&query, 10).map_err(err_str)?;
    Ok(json!({ "items": items }))
}

#[tauri::command]
pub async fn desk_watchlist_add(
    state: State<'_, AppState>,
    watchlist_id: Option<i64>,
    symbol: String,
    note: Option<String>,
) -> Result<Value, String> {
    ensure_not_restoring(&state.restore_paused)?;
    let dir = state.data_dir.clone();
    let lock = state.db_rw_lock.clone();
    let sub_mgr = state.sub_manager.clone();
    tokio::task::spawn_blocking(move || {
        let _guard = lock
            .read()
            .map_err(|_| "数据库读写锁状态异常，请重启应用".to_string())?;
        let wb = WorkbenchDb::open(&dir).map_err(err_str)?;
        let mkt = MarketDb::open(&dir).map_err(err_str)?;
        let norm =
            crate::storage::resolve_instrument_symbol(&mkt.conn, &symbol).map_err(err_str)?;
        let _ =
            crate::storage::hydrate_bars_from_tencent(&mkt.conn, std::slice::from_ref(&norm), 90);
        let _ = crate::storage::refresh_symbol_daily_from_tencent(&mkt.conn, &norm, 90);
        let item = WatchlistService::new(&wb.conn)
            .add_item(
                watchlist_id.unwrap_or(1),
                &norm,
                None,
                &["自选".into()],
                note.as_deref(),
            )
            .map_err(err_str)?;
        if let Ok(mut mgr) = sub_mgr.lock() {
            mgr.subscribe(&norm, SubscriptionTier::Watchlist);
        }
        let (_, quotes) =
            QuoteHub::refresh_watchlist_quotes(&mkt.conn, &[norm]).map_err(err_str)?;
        Ok(json!({"item": item, "quote": quotes.into_iter().next()}))
    })
    .await
    .map_err(|e| format!("自选添加异常: {e}"))?
}

#[tauri::command]
pub fn desk_watchlist_remove(
    state: State<'_, AppState>,
    watchlist_id: Option<i64>,
    symbol: String,
) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    WatchlistService::new(&wb.conn)
        .remove_item(watchlist_id.unwrap_or(1), &symbol)
        .map_err(err_str)?;
    if let Ok(mut mgr) = state.sub_manager.lock() {
        mgr.unsubscribe(&symbol);
    }
    sync_subscriptions_from_db(&wb.conn, &state.sub_manager);
    Ok(json!({"removed": symbol}))
}

#[tauri::command]
pub fn desk_plan_calculate(
    state: State<'_, AppState>,
    account_id: Option<i64>,
    symbol: String,
    entry_price: f64,
    stop_loss: f64,
    target_price: Option<f64>,
    max_risk_amt: f64,
) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    let aid = account_id.unwrap_or(1);
    let summary = LedgerService::new(&wb.conn)
        .get_account_summary(aid)
        .map_err(err_str)?;
    let sizing = calculate_position_size(
        summary.total_asset,
        max_risk_amt,
        entry_price,
        stop_loss,
        target_price,
    )
    .map_err(err_str)?;
    let rules = MemoryService::new(&wb.conn)
        .get_active_rules(Some("risk"))
        .map_err(err_str)?;
    let risk_cfg = load_risk_config(&wb);
    let risk = RiskGate::new(risk_cfg).evaluate_plan(
        &symbol,
        entry_price,
        stop_loss,
        sizing.planned_qty,
        max_risk_amt,
        summary.total_asset,
        summary.account.cash,
        &rules,
    );
    Ok(json!({"sizing": sizing, "risk": risk}))
}

#[tauri::command]
pub fn desk_plan_save(state: State<'_, AppState>, plan: TradePlan) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    let svc = PlanService::new(&wb.conn);
    let id = svc.save_plan(&plan).map_err(err_str)?;
    let plans = svc
        .list_plans_filtered(Some(plan.account_id), Some("active"), None)
        .map_err(err_str)?;
    let rules = AlertEngine::new(&wb.conn)
        .list_rules(None)
        .map_err(err_str)?;
    sync_subscriptions_from_db(&wb.conn, &state.sub_manager);
    Ok(json!({"id": id, "plans": plans, "alert_rules": rules}))
}

#[tauri::command]
pub async fn desk_plan_draft_ai(
    state: State<'_, AppState>,
    symbol: String,
    account_id: Option<i64>,
    max_risk_amt: Option<f64>,
) -> Result<Value, String> {
    spawn_blocking_db(&state, move |dir| {
        let wb = WorkbenchDb::open(dir).map_err(err_str)?;
        let mkt = MarketDb::open(dir).map_err(err_str)?;
        let cfg = load_llm_config(&wb);
        let mut rt = AgentRuntime::new(&wb.conn, &mkt.conn, dir, cfg);
        rt.run_planner(&symbol, account_id.unwrap_or(1), max_risk_amt)
            .map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn desk_simulate_tick(
    state: State<'_, AppState>,
    symbol: String,
    price: f64,
) -> Result<Value, String> {
    ensure_not_restoring(&state.restore_paused)?;
    let dir = state.data_dir.clone();
    let lock = state.db_rw_lock.clone();
    let bus = state.event_bus.clone();
    let router = state.event_router.clone();
    tokio::task::spawn_blocking(move || {
        let _guard = lock
            .read()
            .map_err(|_| "数据库读写锁状态异常，请重启应用".to_string())?;
        let wb = WorkbenchDb::open(&dir).map_err(err_str)?;
        let mkt = MarketDb::open(&dir).map_err(err_str)?;
        let mut cached = QuoteHub::snapshots_from_cache(&mkt.conn, std::slice::from_ref(&symbol))
            .map_err(err_str)?
            .into_iter()
            .next()
            .unwrap_or(MarketQuote {
                symbol: symbol.clone(),
                name: None,
                last: price,
                open: price,
                high: price,
                low: price,
                close_prev: price,
                volume: 1_500_000.0,
                turnover: 4.0,
                pct_chg: 0.0,
                time: Utc::now().to_rfc3339(),
            });
        cached.last = price;
        cached.high = cached.high.max(price);
        cached.low = cached.low.min(price);
        if cached.close_prev > 0.0 {
            cached.pct_chg =
                ((price - cached.close_prev) / cached.close_prev * 10000.0).round() / 100.0;
        }

        cached.time = Utc::now()
            .with_timezone(&crate::model::shanghai())
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        let mut quote_val = serde_json::to_value(&cached).map_err(|e| e.to_string())?;
        quote_val["source"] = json!("demo");
        let (events, routed_cards) = process_quotes_and_alerts(
            &wb.conn,
            &mkt.conn,
            &dir,
            &bus,
            &router,
            std::slice::from_ref(&quote_val),
            std::slice::from_ref(&cached),
        )
        .map_err(err_str)?;

        Ok(json!({
            "quote": quote_val,
            "triggered_events": events,
            "watcher_cards": routed_cards,
        }))
    })
    .await
    .map_err(|e| format!("模拟行情异常: {e}"))?
}

#[tauri::command]
pub fn desk_paper_order_preview(
    state: State<'_, AppState>,
    req: OrderRequest,
) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    let risk_cfg = load_risk_config(&wb);
    let broker = PaperBroker::new(LedgerService::new(&wb.conn), Some(risk_cfg));
    let preview = broker.preview_order(&req).map_err(err_str)?;
    serde_json::to_value(preview).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn desk_paper_order_submit(
    state: State<'_, AppState>,
    req: OrderRequest,
    confirm_token: Option<String>,
) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    let risk_cfg = load_risk_config(&wb);
    let broker = PaperBroker::new(LedgerService::new(&wb.conn), Some(risk_cfg));
    let receipt = broker
        .submit_order(&req, confirm_token.as_deref().unwrap_or("manual_confirm"))
        .map_err(err_str)?;
    let mut account = LedgerService::new(&wb.conn)
        .get_account_summary(req.account_id)
        .map_err(err_str)?;
    if let Ok(mkt) = MarketDb::open(&state.data_dir) {
        enrich_account_summary_with_market(&mkt.conn, &mut account, false);
    }
    sync_subscriptions_from_db(&wb.conn, &state.sub_manager);
    Ok(json!({"receipt": receipt, "account": account}))
}

// ============================================================================
// Page 2: 选股 Harness (Harness + Whole-Market AI Pick + A/B Backtest)
// ============================================================================

#[tauri::command]
pub async fn harness_legacy_research(
    state: State<'_, AppState>,
    request: crate::lab::legacy::Request,
) -> Result<Value, String> {
    spawn_blocking_db(&state, move |dir| {
        crate::lab::legacy::query(dir, request).map_err(err_str)
    })
    .await
}

#[tauri::command]
pub fn harness_list_threads(state: State<'_, AppState>) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    let mut stmt = wb
        .conn
        .prepare("SELECT id, title, pool_scope, created_at, updated_at FROM harness_threads ORDER BY updated_at DESC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok(json!({
                "id": r.get::<_, String>(0)?,
                "title": r.get::<_, String>(1)?,
                "pool_scope": r.get::<_, String>(2)?,
                "created_at": r.get::<_, String>(3)?,
                "updated_at": r.get::<_, String>(4)?,
            }))
        })
        .map_err(|e| e.to_string())?;
    let threads: Vec<Value> = rows.filter_map(Result::ok).collect();
    Ok(json!({"threads": threads}))
}

#[tauri::command]
pub fn harness_get_thread(state: State<'_, AppState>, thread_id: String) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    let mut stmt = wb
        .conn
        .prepare(
            "SELECT id, role, mode, content, artifact_kind, artifact_json, evidence_ids_json, created_at
             FROM harness_steps WHERE thread_id = ?1 ORDER BY rowid ASC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![thread_id], |r| {
            let art_raw: Option<String> = r.get(5)?;
            let evi_raw: Option<String> = r.get(6)?;
            Ok(json!({
                "id": r.get::<_, String>(0)?,
                "role": r.get::<_, String>(1)?,
                "mode": r.get::<_, String>(2)?,
                "content": r.get::<_, String>(3)?,
                "artifact_kind": r.get::<_, Option<String>>(4)?,
                "artifacts": art_raw.and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or(json!([])),
                "evidence_ids": evi_raw.and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or(json!([])),
                "created_at": r.get::<_, String>(7)?,
            }))
        })
        .map_err(|e| e.to_string())?;
    let steps: Vec<Value> = rows.filter_map(Result::ok).collect();
    Ok(json!({"thread_id": thread_id, "steps": steps}))
}

#[tauri::command]
pub fn harness_delete_thread(
    state: State<'_, AppState>,
    thread_id: String,
) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    wb.conn
        .execute(
            "DELETE FROM harness_steps WHERE thread_id = ?1",
            params![thread_id],
        )
        .map_err(|e| e.to_string())?;
    wb.conn
        .execute(
            "DELETE FROM harness_threads WHERE id = ?1",
            params![thread_id],
        )
        .map_err(|e| e.to_string())?;
    Ok(json!({ "deleted": true, "thread_id": thread_id }))
}

#[tauri::command]
pub async fn harness_run(
    state: State<'_, AppState>,
    thread_id: String,
    prompt: String,
    skill_id: Option<String>,
    pool_symbols: Option<Vec<String>>,
    whole_market: Option<bool>,
) -> Result<Value, String> {
    ensure_not_restoring(&state.restore_paused)?;
    let dir = state.data_dir.clone();
    let bus = state.event_bus.clone();
    let lock = state.db_rw_lock.clone();
    tokio::task::spawn_blocking(move || {
        let _guard = lock
            .read()
            .map_err(|_| "数据库读写锁状态异常，请重启应用".to_string())?;
        let wb = WorkbenchDb::open(&dir).map_err(err_str)?;
        let mkt = MarketDb::open(&dir).map_err(err_str)?;
        let cfg = load_llm_config(&wb);
        let mut rt = AgentRuntime::new(&wb.conn, &mkt.conn, &dir, cfg);
        let tid = thread_id.clone();
        let bus_trace = bus.clone();
        let cb = move |trace: &crate::ai::ToolCallResult| {
            bus_trace.publish(
                "harness.step",
                json!({
                    "thread_id": tid,
                    "trace": trace,
                }),
            );
        };
        let tid_phase = thread_id.clone();
        let phase_cb = move |phase: &crate::ai::HarnessPhaseEvent| {
            bus.publish(
                "harness.phase",
                json!({
                    "thread_id": tid_phase,
                    "phase": phase,
                }),
            );
        };
        let reply = rt
            .run_harness_with_phases(
                &thread_id,
                &prompt,
                skill_id.as_deref(),
                pool_symbols.as_deref(),
                whole_market.unwrap_or(false),
                Some(&cb),
                Some(&phase_cb),
            )
            .map_err(err_str)?;
        serde_json::to_value(reply).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("异步执行异常: {e}"))?
}

#[tauri::command]
pub fn harness_crystallize_skill(
    state: State<'_, AppState>,
    slug: String,
    name: String,
    category: Option<String>,
    logic_md: String,
    base_skill_id: Option<String>,
) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    let svc = SkillService::new(&wb.conn);
    let base = svc
        .get_skill(base_skill_id.as_deref().unwrap_or("af/volume-breakout"))
        .map_err(err_str)?;
    let detail = svc
        .crystallize_skill(
            &slug,
            &name,
            category.as_deref().unwrap_or(&base.record.category),
            &logic_md,
            &serde_json::to_string_pretty(&base.rule_dsl).map_err(|e| e.to_string())?,
            &serde_json::to_string_pretty(&base.params_schema).map_err(|e| e.to_string())?,
            base.benchmark.as_ref().map(|b| b.to_string()).as_deref(),
        )
        .map_err(err_str)?;
    serde_json::to_value(detail).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn harness_ai_pick_call(
    state: State<'_, AppState>,
    body: Value,
) -> Result<Value, String> {
    spawn_blocking_db(&state, move |dir| {
        ai_pick::call(dir, &body, false).map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn harness_run_backtest_ab(
    state: State<'_, AppState>,
    skill_a: String,
    skill_b: String,
    symbols: Option<Vec<String>>,
    config: Option<BacktestConfig>,
) -> Result<Value, String> {
    ensure_not_restoring(&state.restore_paused)?;
    let dir = state.data_dir.clone();
    let lock = state.db_rw_lock.clone();
    let bus = state.event_bus.clone();
    let (cancel_flag, _cancel_guard) = register_cancel_token(&state.cancel_tokens, "backtest_ab");
    tokio::task::spawn_blocking(move || {
        let _guard = lock
            .read()
            .map_err(|_| "数据库读写锁状态异常，请重启应用".to_string())?;
        let wb = WorkbenchDb::open(&dir).map_err(err_str)?;
        let mkt = MarketDb::open(&dir).map_err(err_str)?;
        let cfg = config.unwrap_or_default();
        let svc = SkillService::new(&wb.conn);
        let (rec_a, val_a) = svc.get_validated_skill(&skill_a, None).map_err(err_str)?;
        let (rec_b, val_b) = svc.get_validated_skill(&skill_b, None).map_err(err_str)?;
        let (universe, _) = load_market_universe(&mkt.conn, symbols.as_deref()).map_err(err_str)?;
        let mut cal_set = std::collections::BTreeSet::new();
        for item in &universe {
            for bar in &item.bars {
                cal_set.insert(bar.date.clone());
            }
        }
        let calendar: Vec<String> = cal_set.into_iter().collect();
        let engine = BacktestEngine::new(cfg);
        let bus_a = bus.clone();
        let cb_a = move |cur: usize, total: usize, day: &str| {
            bus_a.publish(
                "task.progress",
                json!({
                    "task_key": "backtest_ab",
                    "current": cur,
                    "total": total,
                    "message": format!("A 组回测进度 {cur}/{total} ({day})"),
                }),
            );
        };
        let res_a = engine
            .run_skill_with_control(
                &val_a,
                &universe,
                &calendar,
                Some(&cancel_flag),
                Some(&cb_a),
            )
            .map_err(err_str)?;
        let cb_b = move |cur: usize, total: usize, day: &str| {
            bus.publish(
                "task.progress",
                json!({
                    "task_key": "backtest_ab",
                    "current": cur,
                    "total": total,
                    "message": format!("B 组回测进度 {cur}/{total} ({day})"),
                }),
            );
        };
        let res_b = engine
            .run_skill_with_control(
                &val_b,
                &universe,
                &calendar,
                Some(&cancel_flag),
                Some(&cb_b),
            )
            .map_err(err_str)?;
        Ok(json!({
            "a_label": rec_a.name,
            "a": res_a,
            "b_label": rec_b.name,
            "b": res_b,
        }))
    })
    .await
    .map_err(|e| format!("A/B 回测异常: {e}"))?
}

// ============================================================================
// Page 3: 技能市场 (Skills Hub)
// ============================================================================

#[tauri::command]
pub fn skills_list(state: State<'_, AppState>) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    let svc = SkillService::new(&wb.conn);
    let _ = svc.seed_builtins();
    let skills = svc.list_skills().map_err(err_str)?;
    Ok(json!({"skills": skills}))
}

#[tauri::command]
pub fn skills_get(state: State<'_, AppState>, skill_id: String) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    let detail = SkillService::new(&wb.conn)
        .get_skill(&skill_id)
        .map_err(err_str)?;
    serde_json::to_value(detail).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn skills_run(
    state: State<'_, AppState>,
    skill_id: String,
    param_overrides: Option<BTreeMap<String, Value>>,
    target_date: Option<String>,
    symbols: Option<Vec<String>>,
) -> Result<Value, String> {
    spawn_blocking_db(&state, move |dir| {
        let wb = WorkbenchDb::open(dir).map_err(err_str)?;
        let mkt = MarketDb::open(dir).map_err(err_str)?;
        let eval = SkillService::new(&wb.conn)
            .run_skill(
                &mkt.conn,
                &skill_id,
                param_overrides.as_ref(),
                target_date.as_deref(),
                symbols.as_deref(),
            )
            .map_err(err_str)?;
        serde_json::to_value(eval).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub fn skills_fork(
    state: State<'_, AppState>,
    source_id: String,
    new_slug: String,
    new_name: String,
    param_overrides: Option<BTreeMap<String, Value>>,
) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    let detail = SkillService::new(&wb.conn)
        .fork_skill(&source_id, &new_slug, &new_name, param_overrides.as_ref())
        .map_err(err_str)?;
    serde_json::to_value(detail).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn skills_save_params(
    state: State<'_, AppState>,
    skill_id: String,
    param_overrides: BTreeMap<String, Value>,
) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    let detail = SkillService::new(&wb.conn)
        .save_skill_params(&skill_id, &param_overrides)
        .map_err(err_str)?;
    serde_json::to_value(detail).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn skills_save_schedule(
    state: State<'_, AppState>,
    skill_id: String,
    enabled: bool,
    run_time: String,
) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    let sched = SkillService::new(&wb.conn)
        .save_schedule(&skill_id, enabled, &run_time)
        .map_err(err_str)?;
    serde_json::to_value(sched).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn skills_import_zip(
    state: State<'_, AppState>,
    bytes_base64: String,
) -> Result<Value, String> {
    let raw = B64
        .decode(bytes_base64.trim())
        .context("无效 Base64 数据")
        .map_err(err_str)?;
    let _ = import_skill_zip(&raw).map_err(err_str)?;
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    let detail = SkillService::new(&wb.conn)
        .import_zip_bytes(&raw)
        .map_err(err_str)?;
    serde_json::to_value(detail).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn skills_trial_and_install(
    state: State<'_, AppState>,
    skill_id: String,
    param_overrides: Option<BTreeMap<String, Value>>,
) -> Result<Value, String> {
    spawn_blocking_db(&state, move |dir| {
        let wb = WorkbenchDb::open(dir).map_err(err_str)?;
        let mkt = MarketDb::open(dir).map_err(err_str)?;
        let res = SkillService::new(&wb.conn)
            .trial_and_install(&mkt.conn, &skill_id, param_overrides.as_ref(), None)
            .map_err(err_str)?;
        serde_json::to_value(res).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub fn skills_export_zip(state: State<'_, AppState>, skill_id: String) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    let (filename, bytes) = SkillService::new(&wb.conn)
        .export_zip_bytes(&skill_id)
        .map_err(err_str)?;
    Ok(json!({
        "filename": filename,
        "bytes_base64": B64.encode(bytes),
    }))
}

// ============================================================================
// Page 4: 账本与风控 (Portfolio & Risk & Backtest)
// ============================================================================

#[tauri::command]
pub async fn portfolio_overview(
    state: State<'_, AppState>,
    account_id: Option<i64>,
) -> Result<Value, String> {
    spawn_blocking_db(&state, move |dir| {
        let wb = WorkbenchDb::open(dir).map_err(err_str)?;
        let mkt = MarketDb::open(dir).map_err(err_str)?;
        let ledger = LedgerService::new(&wb.conn);
        let accounts = ledger.list_accounts().map_err(err_str)?;
        let aid = account_id.unwrap_or_else(|| accounts.first().map_or(1, |a| a.id));
        let mut summary = ledger.get_account_summary(aid).map_err(err_str)?;
        enrich_account_summary_with_market(&mkt.conn, &mut summary, true);
        let fills = ledger.list_fills(aid, 80).map_err(err_str)?;
        let plans = PlanService::new(&wb.conn)
            .list_plans(Some(aid), None)
            .map_err(err_str)?;
        let (risk_cfg, risk_binding) = resolve_risk_config(&wb.conn);
        let active_rules: Vec<_> = MemoryService::new(&wb.conn)
            .list_rules()
            .map_err(err_str)?
            .into_iter()
            .filter(|r| r.category == "risk")
            .collect();

        Ok(json!({
            "accounts": accounts,
            "summary": summary,
            "fills": fills,
            "plans": plans,
            "risk_config": risk_cfg,
            "risk_binding": risk_binding,
            "active_risk_rules": active_rules,
        }))
    })
    .await
}

#[tauri::command]
pub fn portfolio_set_risk_binding(
    state: State<'_, AppState>,
    binding: RiskSkillBinding,
) -> Result<Value, String> {
    ensure_not_restoring(&state.restore_paused)?;
    let _guard = state
        .db_rw_lock
        .read()
        .map_err(|_| "数据库读写锁状态异常，请重启应用".to_string())?;
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    save_risk_binding(&wb.conn, &binding).map_err(err_str)?;
    let (risk_cfg, saved_binding) = resolve_risk_config(&wb.conn);
    Ok(json!({
        "risk_binding": saved_binding,
        "risk_config": risk_cfg,
    }))
}

#[tauri::command]
pub async fn portfolio_import_csv(
    state: State<'_, AppState>,
    account_id: i64,
    csv: String,
) -> Result<Value, String> {
    ensure_not_restoring(&state.restore_paused)?;
    let dir = state.data_dir.clone();
    let lock = state.db_rw_lock.clone();
    let sub_mgr = state.sub_manager.clone();
    tokio::task::spawn_blocking(move || {
        let _guard = lock
            .read()
            .map_err(|_| "数据库读写锁状态异常，请重启应用".to_string())?;
        let wb = WorkbenchDb::open(&dir).map_err(err_str)?;
        let imported = LedgerService::new(&wb.conn)
            .import_csv(account_id, &csv)
            .map_err(err_str)?;
        sync_subscriptions_from_db(&wb.conn, &sub_mgr);
        Ok(json!({"imported_count": imported}))
    })
    .await
    .map_err(|e| format!("交割单导入异常: {e}"))?
}

#[tauri::command]
pub async fn portfolio_manual_fill(
    state: State<'_, AppState>,
    account_id: i64,
    symbol: String,
    side: String,
    qty: i64,
    price: f64,
    trade_time: Option<String>,
) -> Result<Value, String> {
    ensure_not_restoring(&state.restore_paused)?;
    let dir = state.data_dir.clone();
    let lock = state.db_rw_lock.clone();
    let sub_mgr = state.sub_manager.clone();
    tokio::task::spawn_blocking(move || {
        let _guard = lock
            .read()
            .map_err(|_| "数据库读写锁状态异常，请重启应用".to_string())?;
        let wb = WorkbenchDb::open(&dir).map_err(err_str)?;
        let mkt = MarketDb::open(&dir).map_err(err_str)?;
        let norm =
            crate::storage::resolve_instrument_symbol(&mkt.conn, &symbol).map_err(err_str)?;
        if !cfg!(test) {
            let _ = crate::storage::hydrate_bars_from_tencent(
                &mkt.conn,
                std::slice::from_ref(&norm),
                90,
            );
            let _ =
                crate::storage::refresh_live_quotes_batch(&mkt.conn, std::slice::from_ref(&norm));
        }
        let fill = LedgerService::new(&wb.conn)
            .record_fill(
                account_id,
                &norm,
                side.trim(),
                qty,
                price,
                trade_time.as_deref(),
                None,
                None,
                None,
            )
            .map_err(err_str)?;
        sync_subscriptions_from_db(&wb.conn, &sub_mgr);
        serde_json::to_value(fill).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("手工记账异常: {e}"))?
}

#[tauri::command]
pub async fn portfolio_backtest_run(
    state: State<'_, AppState>,
    skill_id: String,
    symbols: Option<Vec<String>>,
    config: Option<BacktestConfig>,
) -> Result<Value, String> {
    ensure_not_restoring(&state.restore_paused)?;
    let dir = state.data_dir.clone();
    let lock = state.db_rw_lock.clone();
    let bus = state.event_bus.clone();
    let (cancel_flag, _cancel_guard) =
        register_cancel_token(&state.cancel_tokens, "portfolio_backtest");
    tokio::task::spawn_blocking(move || {
        let _guard = lock
            .read()
            .map_err(|_| "数据库读写锁状态异常，请重启应用".to_string())?;
        let wb = WorkbenchDb::open(&dir).map_err(err_str)?;
        let mkt = MarketDb::open(&dir).map_err(err_str)?;
        let cfg = config.unwrap_or_default();
        let (rec, validated) = SkillService::new(&wb.conn)
            .get_validated_skill(&skill_id, None)
            .map_err(err_str)?;
        let (universe, _) = load_market_universe(&mkt.conn, symbols.as_deref()).map_err(err_str)?;
        let mut cal_set = std::collections::BTreeSet::new();
        for item in &universe {
            for b in &item.bars {
                cal_set.insert(b.date.clone());
            }
        }
        let calendar: Vec<String> = cal_set.into_iter().collect();
        let cb = move |cur: usize, total: usize, day: &str| {
            bus.publish(
                "task.progress",
                json!({
                    "task_key": "portfolio_backtest",
                    "current": cur,
                    "total": total,
                    "message": format!("组合回测 {cur}/{total} ({day})"),
                }),
            );
        };
        let result = BacktestEngine::new(cfg.clone())
            .run_skill_with_control(
                &validated,
                &universe,
                &calendar,
                Some(&cancel_flag),
                Some(&cb),
            )
            .map_err(err_str)?;

        let _ = wb.conn.execute(
            "INSERT INTO backtest_runs (skill_id, label, config_json, summary_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                skill_id,
                rec.name,
                serde_json::to_string(&cfg).unwrap_or_default(),
                json!({
                    "total_return_pct": result.total_return_pct,
                    "max_drawdown_pct": result.max_drawdown_pct,
                    "win_rate_pct": result.win_rate_pct,
                    "total_trades": result.total_trades,
                })
                .to_string(),
                Utc::now().to_rfc3339()
            ],
        );
        serde_json::to_value(result).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("组合回测执行异常: {e}"))?
}

// ============================================================================
// Page 5: 复盘与记忆 (Review & Three-Tier Memory + FTS5)
// ============================================================================

#[tauri::command]
pub fn review_get_day(
    state: State<'_, AppState>,
    account_id: Option<i64>,
    day: Option<String>,
) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    let aid = account_id.unwrap_or(1);
    let target_day = day.unwrap_or_else(|| {
        Utc::now()
            .with_timezone(&crate::model::shanghai())
            .date_naive()
            .to_string()
    });
    let execution = DayExecution::load(&wb.conn, aid, target_day.clone()).map_err(err_str)?;
    let content = wb.daily_note(aid, &target_day).map_err(err_str)?;
    Ok(json!({
        "day": target_day,
        "execution": execution,
        "content": content,
    }))
}

#[tauri::command]
pub fn review_save_day(
    state: State<'_, AppState>,
    account_id: Option<i64>,
    day: String,
    content: String,
    previous: String,
) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    wb.save_daily_note(account_id.unwrap_or(1), &day, &content, &previous)
        .map_err(err_str)?;
    Ok(json!({"day": day, "saved": true}))
}

#[tauri::command]
pub async fn review_ai_draft(
    state: State<'_, AppState>,
    account_id: Option<i64>,
    day: Option<String>,
) -> Result<Value, String> {
    spawn_blocking_db(&state, move |dir| {
        let wb = WorkbenchDb::open(dir).map_err(err_str)?;
        let mkt = MarketDb::open(dir).map_err(err_str)?;
        let cfg = load_llm_config(&wb);
        let mut rt = AgentRuntime::new(&wb.conn, &mkt.conn, dir, cfg);
        rt.run_reviewer(account_id.unwrap_or(1), day.as_deref())
            .map_err(err_str)
    })
    .await
}

#[tauri::command]
pub fn memory_overview(state: State<'_, AppState>) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    let mem = MemoryService::new(&wb.conn);
    Ok(json!({
        "rules": mem.list_rules().map_err(err_str)?,
        "entities": mem.list_entities().map_err(err_str)?,
        "episodes": mem.list_episodes(None, 30).map_err(err_str)?,
        "proposals": mem.list_proposals(Some("pending")).map_err(err_str)?,
    }))
}

#[tauri::command]
pub fn memory_search(state: State<'_, AppState>, query: String) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    let res = MemoryService::new(&wb.conn)
        .search_memory(&query)
        .map_err(err_str)?;
    serde_json::to_value(res).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn memory_rule_create(
    state: State<'_, AppState>,
    rule_code: String,
    title: String,
    content: String,
    category: String,
) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    let rule = MemoryService::new(&wb.conn)
        .create_rule(&rule_code, &title, &content, &category)
        .map_err(err_str)?;
    serde_json::to_value(rule).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn memory_rule_toggle(
    state: State<'_, AppState>,
    id: i64,
    is_active: bool,
) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    MemoryService::new(&wb.conn)
        .toggle_rule(id, is_active)
        .map_err(err_str)?;
    Ok(json!({"id": id, "is_active": is_active}))
}

#[tauri::command]
pub fn memory_rule_delete(state: State<'_, AppState>, id: i64) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    MemoryService::new(&wb.conn)
        .delete_rule(id)
        .map_err(err_str)?;
    Ok(json!({"deleted": id}))
}

#[tauri::command]
pub fn memory_entity_save(
    state: State<'_, AppState>,
    entity: SemanticEntity,
) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    MemoryService::new(&wb.conn)
        .save_entity(&entity)
        .map_err(err_str)?;
    Ok(json!({"saved": entity.symbol}))
}

#[tauri::command]
pub fn memory_proposal_resolve(
    state: State<'_, AppState>,
    id: i64,
    action: String,
) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    MemoryService::new(&wb.conn)
        .resolve_proposal(id, &action)
        .map_err(err_str)?;
    Ok(json!({"resolved": id, "action": action}))
}

// ============================================================================
// Page 6: 系统设置 (Market Profiles, MCP, LLM Gateway, Risk, Backup)
// ============================================================================

#[tauri::command]
pub async fn settings_overview(state: State<'_, AppState>) -> Result<Value, String> {
    spawn_blocking_db(&state, |dir| {
        let wb = WorkbenchDb::open(dir).map_err(err_str)?;
        let mkt = MarketDb::open(dir).map_err(err_str)?;
        let store_view = Store::open(dir).map_err(err_str)?.view().map_err(err_str)?;
        let llm_config = load_llm_config(&wb);
        let risk_config = load_risk_config(&wb);
        let preferences = load_app_preferences(&wb);
        let stats = db_stats(dir, &wb.conn, &mkt.conn).map_err(err_str)?;

        let mut stmt = wb
            .conn
            .prepare("SELECT market_id, name, timezone, currency, lot_size, settlement_days, price_limit_pct, sessions_json, fee_template_json, is_default FROM market_profiles ORDER BY is_default DESC, market_id ASC")
            .map_err(|e| e.to_string())?;
        let profiles: Vec<Value> = stmt
            .query_map([], |r| {
                Ok(json!({
                    "market_id": r.get::<_, String>(0)?,
                    "name": r.get::<_, String>(1)?,
                    "timezone": r.get::<_, String>(2)?,
                    "currency": r.get::<_, String>(3)?,
                    "lot_size": r.get::<_, i64>(4)?,
                    "settlement_days": r.get::<_, i64>(5)?,
                    "price_limit_pct": r.get::<_, Option<f64>>(6)?,
                    "is_default": r.get::<_, i64>(9)? != 0,
                }))
            })
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .collect();

        Ok(json!({
            "market_profiles": profiles,
            "source_view": store_view,
            "llm_config": llm_config,
            "risk_config": risk_config,
            "preferences": preferences,
            "db_stats": stats,
        }))
    })
    .await
}

#[tauri::command]
pub fn settings_save_llm(
    state: State<'_, AppState>,
    config: LlmConfig,
    api_key: Option<String>,
    jev_api_key: Option<String>,
) -> Result<Value, String> {
    ensure_not_restoring(&state.restore_paused)?;
    let _guard = state
        .db_rw_lock
        .read()
        .map_err(|_| "数据库读写锁状态异常，请重启应用".to_string())?;
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    if let Some(k) = api_key.as_deref()
        && !k.trim().is_empty()
    {
        crate::ai::gateway::save_api_key(&config.provider, k).map_err(err_str)?;
    }
    if let Some(jk) = jev_api_key.as_deref()
        && !jk.trim().is_empty()
    {
        crate::ai::gateway::save_jev_api_key(jk).map_err(err_str)?;
    }
    let val = serde_json::to_value(&config).map_err(|e| e.to_string())?;
    wb.set_setting("llm_gateway_config", &val)
        .map_err(err_str)?;
    Ok(json!({"saved": true, "config": config.with_key_status()}))
}

#[tauri::command]
pub async fn settings_test_llm(
    state: State<'_, AppState>,
    config: Option<LlmConfig>,
    api_key: Option<String>,
) -> Result<Value, String> {
    spawn_blocking_db(&state, move |dir| {
        let wb = WorkbenchDb::open(dir).map_err(err_str)?;
        let cfg = config.unwrap_or_else(|| load_llm_config(&wb));
        let gw = crate::ai::LlmGateway::new(cfg);
        let (models, latency_ms) = gw.list_models(api_key.as_deref()).map_err(err_str)?;
        Ok(json!({
            "ok": true,
            "latency_ms": latency_ms,
            "models": models,
        }))
    })
    .await
}

#[tauri::command]
pub async fn settings_test_jev(
    state: State<'_, AppState>,
    config: Option<LlmConfig>,
    jev_api_key: Option<String>,
) -> Result<Value, String> {
    spawn_blocking_db(&state, move |dir| {
        let wb = WorkbenchDb::open(dir).map_err(err_str)?;
        let mut cfg = config.unwrap_or_else(|| load_llm_config(&wb));
        cfg.jev.enabled = true;
        let key = jev_api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(crate::ai::gateway::load_jev_api_key);
        if key.is_none() && !crate::ai::jev::is_loopback_url(&cfg.jev.base_url) {
            return Err("请先输入或保存 JEV API Key".into());
        }

        let mut qs = std::collections::BTreeMap::new();
        qs.insert(
            "probe_signal".into(),
            crate::ai::JevQuestion::Choice {
                instructions: "Classify the probe trading state.".into(),
                criteria: json!(["bullish_breakout", "neutral_consolidation", "risk_off"]),
            },
        );
        qs.insert(
            "is_actionable".into(),
            crate::ai::JevQuestion::Noul {
                instructions: "Does the state indicate a clear price breakout?".into(),
            },
        );
        let sample_state = json!({
            "symbol": "600519.SH",
            "note": "Connectivity probe: price broke above 20d high with 1.8x volume."
        });
        let resp = crate::ai::jev::call_systemone(
            &cfg.jev,
            key.as_deref(),
            cfg.timeout_sec.min(15),
            &sample_state,
            &qs,
        )
        .map_err(err_str)?;

        Ok(json!({
            "ok": true,
            "model": resp.model,
            "latency_ms": resp.latency_ms,
            "tokens_used": resp.tokens_used,
            "answers": resp.answers,
        }))
    })
    .await
}

#[tauri::command]
pub fn settings_save_risk(state: State<'_, AppState>, config: RiskConfig) -> Result<Value, String> {
    ensure_not_restoring(&state.restore_paused)?;
    let _guard = state
        .db_rw_lock
        .read()
        .map_err(|_| "数据库读写锁状态异常，请重启应用".to_string())?;
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    wb.set_setting(
        "global_risk_config",
        &serde_json::to_value(&config).map_err(|e| e.to_string())?,
    )
    .map_err(err_str)?;
    let _ = sync_risk_config_to_redline_skill(&wb.conn, &config);
    let resolved = load_risk_config(&wb);
    Ok(json!({"saved": true, "config": resolved}))
}

#[tauri::command]
pub fn settings_save_market_source(
    state: State<'_, AppState>,
    config: Option<Config>,
    key: Option<String>,
    source_id: Option<i64>,
    enabled: Option<bool>,
    make_primary: Option<bool>,
) -> Result<Value, String> {
    ensure_not_restoring(&state.restore_paused)?;
    let _guard = state
        .db_rw_lock
        .read()
        .map_err(|_| "数据库读写锁状态异常，请重启应用".to_string())?;
    let store = Store::open(&state.data_dir).map_err(err_str)?;
    let id = store
        .save_source(
            source_id,
            config,
            key.as_deref().unwrap_or(""),
            enabled.unwrap_or(true),
            make_primary.unwrap_or(true),
        )
        .map_err(err_str)?;
    let mut view = store.view().map_err(err_str)?;
    view["savedSourceId"] = json!(id);
    Ok(view)
}

#[tauri::command]
pub async fn settings_test_market_source(
    state: State<'_, AppState>,
    config: Option<Config>,
) -> Result<Value, String> {
    spawn_blocking_db(&state, move |dir| {
        let store = Store::open(dir).map_err(err_str)?;
        let cfg = match config {
            Some(expected) => store.checked_source(expected).map_err(err_str)?,
            None => store.config().map_err(err_str)?.context("请先保存行情源").map_err(err_str)?,
        };
        let src = Source::new_at(&cfg, dir).map_err(err_str)?;

        if cfg.symbols.is_empty() {
            let universe = src.ai_universe(false, &|_, _| Ok(())).map_err(err_str)?;
            let mkt = MarketDb::open(dir).map_err(err_str)?;
            let (synced, day) = mkt.upsert_universe_snapshot(&universe).map_err(err_str)?;
            return Ok(json!({
                "message": format!(
                    "连接成功 · 全市场 A 股已同步 {synced}/{} 只（目录总数 {}，基准日 {day}）",
                    universe.rows.len(),
                    universe.total
                )
            }));
        }

        let today = Utc::now()
            .with_timezone(&crate::model::shanghai())
            .date_naive();
        let cal = src.calendar(today).map_err(err_str)?;
        let days = crate::model::window(&cal, Utc::now(), cfg.time).map_err(err_str)?;
        let res = src
            .bars(days[0], days[crate::model::LOOKBACK])
            .map_err(err_str)?;
        let day = days[crate::model::LOOKBACK];
        let available = cfg
            .symbols
            .iter()
            .filter(|s| res.series.get(*s).is_some_and(|b| b.contains_key(&day)))
            .count();
        Ok(json!({
            "message": format!("连接成功 · {day} 日线覆盖 {available}/{} 只，停牌 {} 只", cfg.symbols.len(), res.suspended.len())
        }))
    })
    .await
}

pub fn market_profiles_op(dir: &Path, body: &Value, offline: bool) -> anyhow::Result<Value> {
    let op = body["op"].as_str().unwrap_or_default();
    match op {
        "list" => market_mcp::list(dir),
        "import" => market_mcp::import(dir, &body["config"]),
        "discover" | "askTdx" => {
            let kind = match body["kind"].as_str() {
                Some("tdx_mcp") => crate::model::Kind::TdxMcp,
                Some("mcp") => crate::model::Kind::Mcp,
                Some("hithink_mcp") => crate::model::Kind::HithinkMcp,
                _ => anyhow::bail!("请选择行情 MCP 服务类型"),
            };
            let cfg = Config {
                kind,
                mcp_profile: body["name"].as_str().unwrap_or_default().to_owned(),
                symbols: Vec::new(),
                ..Config::default()
            };
            anyhow::ensure!(
                !offline,
                "离线窗口可以管理配置，请在常规窗口连接实际 MCP 服务"
            );
            anyhow::ensure!(
                cfg.kind != crate::model::Kind::Mcp || !cfg.mcp_profile.is_empty(),
                "请选择已导入的 MCP 服务"
            );
            let rev = if cfg.mcp_profile.is_empty() {
                None
            } else {
                Some(
                    body["revision"]
                        .as_str()
                        .filter(|r| !r.is_empty())
                        .context("行情 MCP 配置已更新，请重新发现服务工具")?,
                )
            };
            let src = Source::new_at_checked(&cfg, dir, rev)?;
            if op == "discover" {
                return src.mcp_catalog();
            }
            let question = body["question"].as_str().unwrap_or_default().trim();
            anyhow::ensure!(
                !question.is_empty() && question.chars().count() <= 500,
                "请输入 1 至 500 字的单只证券行情问题"
            );
            src.mcp_call(
                "tdx_wenda_quotes",
                &json!({"question": question, "range": "AG", "page": 1, "size": 10}),
            )
        }
        _ => anyhow::bail!("未知的行情 MCP 配置操作"),
    }
}

#[tauri::command]
pub async fn settings_mcp_profiles(
    state: State<'_, AppState>,
    body: Value,
) -> Result<Value, String> {
    spawn_blocking_db(&state, move |dir| {
        market_profiles_op(dir, &body, false).map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn settings_mcp_action(
    state: State<'_, AppState>,
    action: String,
    config: Option<Config>,
    body: Option<Value>,
) -> Result<Value, String> {
    spawn_blocking_db(&state, move |dir| {
        let b = body.unwrap_or(Value::Null);
        if action == "mcpDiscover" && b["publicPreset"] == true {
            return crate::source::official_public_catalog().map_err(err_str);
        }
        let store = Store::open(dir).map_err(err_str)?;
        let expected = config.ok_or_else(|| "请重新载入已保存的 MCP 行情设置".to_string())?;
        let cfg = store.checked_source(expected).map_err(err_str)?;
        if !cfg.kind.is_mcp() {
            return Err("已保存的行情源未使用 MCP".into());
        }
        let rev = if cfg.mcp_profile.is_empty() {
            None
        } else {
            Some(
                b["revision"]
                    .as_str()
                    .filter(|r| !r.is_empty())
                    .ok_or_else(|| "行情 MCP 配置已更新，请重新发现服务工具".to_string())?,
            )
        };
        let src = Source::new_at_checked(&cfg, dir, rev).map_err(err_str)?;
        match action.as_str() {
            "mcpDiscover" => src.mcp_catalog().map_err(err_str),
            "mcpSnapshot" => src.mcp_snapshot().map_err(err_str),
            "mcpCall" => {
                let tool = b["tool"]
                    .as_str()
                    .ok_or_else(|| "请选择已发现的 MCP 工具".to_string())?;
                let result = src.mcp_call(tool, &b["arguments"]).map_err(err_str)?;
                Ok(json!({"tool": tool, "result": result}))
            }
            "mcpStudy" => lab::capture_mcp_study(dir, &cfg, &src, Utc::now()).map_err(err_str),
            _ => Err("未知 MCP 操作".into()),
        }
    })
    .await
}

#[tauri::command]
pub async fn settings_dataset_call(
    state: State<'_, AppState>,
    op: String,
    args: Value,
) -> Result<Value, String> {
    spawn_blocking_db(&state, move |dir| {
        lab::dispatch(dir, &op, &args).map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn settings_purge_cache(state: State<'_, AppState>) -> Result<Value, String> {
    spawn_blocking_db(&state, |dir| {
        let wb = WorkbenchDb::open(dir).map_err(err_str)?;
        let mkt = MarketDb::open(dir).map_err(err_str)?;
        let deleted = mkt.purge_intraday_before(3).map_err(err_str)?;
        let stats = db_stats(dir, &wb.conn, &mkt.conn).map_err(err_str)?;
        Ok(json!({"deleted_intraday_rows": deleted, "db_stats": stats}))
    })
    .await
}

#[tauri::command]
pub async fn settings_export_backup(
    state: State<'_, AppState>,
    password: String,
) -> Result<Value, String> {
    spawn_blocking_db(&state, move |dir| {
        let wb = WorkbenchDb::open(dir).map_err(err_str)?;
        let bytes = export_encrypted_backup(dir, &wb.conn, &password).map_err(err_str)?;
        append_diag_log(dir, "INFO", "backup", "导出加密备份快照 (.afbak)");
        Ok(json!({
            "filename": format!("af-workbench-{}.afbak", Utc::now().format("%Y%m%d-%H%M")),
            "bytes_base64": B64.encode(bytes),
        }))
    })
    .await
}

#[tauri::command]
pub async fn settings_restore_backup(
    state: State<'_, AppState>,
    bytes_base64: String,
    password: String,
) -> Result<Value, String> {
    let raw = B64
        .decode(bytes_base64.trim())
        .context("无效 Base64 备份内容")
        .map_err(err_str)?;
    let dir = state.data_dir.clone();
    let lock = state.db_rw_lock.clone();
    let pause_flag = state.restore_paused.clone();
    let sub_mgr = state.sub_manager.clone();
    let bus = state.event_bus.clone();

    pause_flag.store(true, Ordering::Release);
    let _pause_guard = RestorePauseGuard(pause_flag);

    tokio::task::spawn_blocking(move || {
        let _exclusive = lock
            .write()
            .map_err(|_| "无法获取数据库独占维护锁，请重试".to_string())?;
        append_diag_log(&dir, "WARN", "backup", "开始执行独占备份恢复替换");
        restore_encrypted_backup(&dir, &raw, &password).map_err(err_str)?;
        let wb = WorkbenchDb::open(&dir).map_err(err_str)?;
        sync_subscriptions_from_db(&wb.conn, &sub_mgr);
        append_diag_log(&dir, "INFO", "backup", "备份恢复完成并已重置订阅列表");
        bus.publish("app.restored", json!({ "restored": true }));
        Ok(json!({ "restored": true, "reload_required": true }))
    })
    .await
    .map_err(|e| format!("恢复备份异常: {e}"))?
}

#[tauri::command]
pub fn settings_save_preferences(
    state: State<'_, AppState>,
    preferences: AppPreferences,
) -> Result<Value, String> {
    ensure_not_restoring(&state.restore_paused)?;
    let _guard = state
        .db_rw_lock
        .read()
        .map_err(|_| "数据库读写锁状态异常，请重启应用".to_string())?;
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    let val = serde_json::to_value(&preferences).map_err(|e| e.to_string())?;
    wb.set_setting("app_preferences", &val).map_err(err_str)?;
    Ok(json!({ "saved": true, "preferences": preferences }))
}

#[tauri::command]
pub async fn settings_export_diagnostics(state: State<'_, AppState>) -> Result<Value, String> {
    spawn_blocking_db(&state, |dir| {
        let wb = WorkbenchDb::open(dir).map_err(err_str)?;
        let mkt = MarketDb::open(dir).map_err(err_str)?;
        let report = export_redacted_diagnostics(dir, &wb.conn, &mkt.conn).map_err(err_str)?;
        Ok(json!({
            "filename": format!("af-diagnostics-{}.log", Utc::now().format("%Y%m%d-%H%M")),
            "content": report,
        }))
    })
    .await
}

// ============================================================================
// Page 7: 定时任务与盘前推荐 (Scheduled Automation)
// ============================================================================

#[tauri::command]
pub fn automation_overview(
    state: State<'_, AppState>,
    run_limit: Option<usize>,
) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    let overview = automation::list_overview(&wb, run_limit.unwrap_or(30)).map_err(err_str)?;
    serde_json::to_value(overview).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn automation_upsert_task(
    state: State<'_, AppState>,
    input: ScheduledTaskUpsert,
) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    let task = automation::upsert_task(&wb, input).map_err(err_str)?;
    serde_json::to_value(task).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn automation_toggle_task(
    state: State<'_, AppState>,
    task_id: String,
    enabled: bool,
) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    let task = automation::toggle_task(&wb, &task_id, enabled).map_err(err_str)?;
    serde_json::to_value(task).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn automation_delete_task(
    state: State<'_, AppState>,
    task_id: String,
) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    automation::delete_task(&wb, &task_id).map_err(err_str)?;
    Ok(json!({ "deleted": true }))
}

#[tauri::command]
pub fn automation_restore_builtins(state: State<'_, AppState>) -> Result<Value, String> {
    let wb = WorkbenchDb::open(&state.data_dir).map_err(err_str)?;
    automation::seed_default_tasks(&wb, true).map_err(err_str)?;
    let overview = automation::list_overview(&wb, 30).map_err(err_str)?;
    serde_json::to_value(overview).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn automation_run_now(
    state: State<'_, AppState>,
    task_id: String,
) -> Result<Value, String> {
    ensure_not_restoring(&state.restore_paused)?;
    let dir = state.data_dir.clone();
    let bus = state.event_bus.clone();
    let lock = state.db_rw_lock.clone();
    tokio::task::spawn_blocking(move || {
        let _guard = lock
            .read()
            .map_err(|_| "数据库读写锁状态异常，请重启应用".to_string())?;
        let run = automation::execute_task_now(&dir, Some(&bus), &task_id).map_err(err_str)?;
        serde_json::to_value(run).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("定时任务执行异常: {e}"))?
}

// ============================================================================
// Global Cmd+K Command Palette
// ============================================================================

#[tauri::command]
pub async fn ai_command_palette(state: State<'_, AppState>, text: String) -> Result<Value, String> {
    spawn_blocking_db(&state, move |dir| {
        let wb = WorkbenchDb::open(dir).map_err(err_str)?;
        let mkt = MarketDb::open(dir).map_err(err_str)?;
        let cfg = load_llm_config(&wb);
        let mut rt = AgentRuntime::new(&wb.conn, &mkt.conn, dir, cfg);

        let t = text.trim();
        match rt.classify_command_intent(t).as_str() {
            "reviewer" => rt.run_reviewer(1, None).map_err(err_str),
            "planner" => {
                let code = t
                    .split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
                    .find(|word| {
                        let (digits, _) = word.split_once('.').unwrap_or((word, ""));
                        digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_digit())
                    })
                    .unwrap_or("600519.SH");
                rt.run_planner(code, 1, None).map_err(err_str)
            }
            _ => {
                let reply = rt
                    .run_harness("thr_default", t, None, None, false, None)
                    .map_err(err_str)?;
                serde_json::to_value(reply).map_err(|e| e.to_string())
            }
        }
    })
    .await
}
