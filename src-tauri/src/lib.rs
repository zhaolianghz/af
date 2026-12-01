#![allow(dead_code, clippy::too_many_arguments)]

pub mod agent;
pub mod ai;
pub mod ai_pick;
pub mod automation;
pub mod backtest;
pub mod ipc;
pub mod lab;
pub mod market;
pub mod market_mcp;
pub mod mcp_client;
pub mod memory;
pub mod model;
pub mod providers;
pub mod skills;
pub mod source;
pub mod storage;
pub mod store;
pub mod trade;

use ipc::{bus::EventBus as BusImpl, commands, protocol::ServerEvent};

pub fn market_profiles(
    dir: &std::path::Path,
    body: &serde_json::Value,
    offline: bool,
) -> anyhow::Result<serde_json::Value> {
    commands::market_profiles_op(dir, body, offline)
}
use market::SubscriptionManager;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tauri::{
    Manager,
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
};

pub fn run() {
    let dir = store::home().expect("无法定位应用数据目录");
    let init_error = match storage::init_databases(&dir) {
        Ok(_) => None,
        Err(e) => {
            let msg = format!("{e:#}");
            eprintln!("[AF Selector] 数据库初始化异常: {msg}");
            storage::append_diag_log(
                &dir,
                "ERROR",
                "boot",
                &format!("init_databases 失败: {msg}"),
            );
            Some(msg)
        }
    };
    let bg_dir = dir.clone();
    let sched_dir = dir.clone();
    let rt_dir = dir.clone();

    let event_bus = Arc::new(BusImpl::new(512));
    let event_router = Arc::new(ai::EventRouter::new(120));
    let sub_manager = Arc::new(Mutex::new(SubscriptionManager::new()));
    let stream_channels: Arc<Mutex<HashMap<String, tauri::ipc::Channel<Vec<ServerEvent>>>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let db_rw_lock = Arc::new(RwLock::new(()));
    let restore_paused = Arc::new(AtomicBool::new(false));
    let cancel_tokens: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>> =
        Arc::new(Mutex::new(HashMap::new()));

    let app_state = commands::AppState {
        data_dir: dir,
        init_error,
        event_bus: event_bus.clone(),
        event_router: event_router.clone(),
        sub_manager: sub_manager.clone(),
        stream_channels: stream_channels.clone(),
        db_rw_lock: db_rw_lock.clone(),
        restore_paused: restore_paused.clone(),
        cancel_tokens,
    };

    tauri::Builder::default()
        .manage(app_state)
        .setup(move |app| {
            // 150ms batched Channel flusher (v2.0 Section 7.1)
            let bus_for_task = event_bus.clone();
            let channels_for_task = stream_channels.clone();
            tauri::async_runtime::spawn(async move {
                let mut ticker = tokio::time::interval(Duration::from_millis(150));
                loop {
                    ticker.tick().await;
                    let batch = bus_for_task.flush_batch();
                    if !batch.is_empty()
                        && let Ok(mut map) = channels_for_task.lock()
                    {
                        map.retain(|_, ch| ch.send(batch.clone()).is_ok());
                    }
                }
            });

            // macOS System Tray integration (v2.0 Section 8)
            if let (Ok(show_item), Ok(quit_item)) = (
                MenuItem::with_id(app, "show", "打开 AF Selector", true, None::<&str>),
                MenuItem::with_id(app, "quit", "退出工作台", true, None::<&str>),
            ) && let Ok(menu) = Menu::with_items(app, &[&show_item, &quit_item])
            {
                let mut builder = TrayIconBuilder::new()
                    .menu(&menu)
                    .tooltip("AF Selector · AI 原生本地炒股工作台")
                    .on_menu_event(|app_handle, event| match event.id.as_ref() {
                        "show" => {
                            if let Some(win) = app_handle.get_webview_window("main") {
                                let _ = win.show();
                                let _ = win.set_focus();
                            }
                        }
                        "quit" => app_handle.exit(0),
                        _ => {}
                    });
                if let Some(icon) = app.default_window_icon() {
                    builder = builder.icon(icon.clone());
                }
                let _ = builder.build(app);
            }

            // Warm active market pool 90d K-lines silently in background on startup
            let bg_lock = db_rw_lock.clone();
            let bg_paused = restore_paused.clone();
            std::thread::spawn(move || {
                if bg_paused.load(Ordering::Acquire) {
                    return;
                }
                if let Ok(_guard) = bg_lock.try_read()
                    && let Ok((wb, mkt)) = crate::storage::init_databases(&bg_dir)
                {
                    let _ = crate::storage::hydrate_active_pool(&wb.conn, &mkt.conn, 90);
                }
            });

            // 3-second tiered real-time market stream (3s ActiveChart / 10s Positions+Alerts / 30s Watchlist / 15s Macro+Crypto)
            let rt_bus = event_bus.clone();
            let rt_router = event_router.clone();
            let rt_sub = sub_manager.clone();
            let rt_lock = db_rw_lock.clone();
            let rt_paused = restore_paused.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_secs(2)).await;
                let mut ticker = tokio::time::interval(Duration::from_secs(3));
                let mut tick_idx = 0u64;
                loop {
                    ticker.tick().await;
                    if rt_paused.load(Ordering::Acquire) {
                        continue;
                    }
                    let dir_tick = rt_dir.clone();
                    let bus_tick = rt_bus.clone();
                    let router_tick = rt_router.clone();
                    let sub_tick = rt_sub.clone();
                    let lock_tick = rt_lock.clone();
                    let paused_tick = rt_paused.clone();
                    let cur_idx = tick_idx;
                    tick_idx = tick_idx.wrapping_add(1);
                    let _ = tokio::task::spawn_blocking(move || {
                        if paused_tick.load(Ordering::Acquire) {
                            return;
                        }
                        if let Ok(_guard) = lock_tick.try_read() {
                            let _ = crate::market::realtime_tick_step(
                                &dir_tick,
                                &sub_tick,
                                &bus_tick,
                                &router_tick,
                                chrono::Utc::now(),
                                cur_idx,
                            );
                        }
                    })
                    .await;
                }
            });

            // 30-second background scheduler for pre-market stock picks, skill evals & market sync
            let sched_bus = event_bus.clone();
            let sched_lock = db_rw_lock.clone();
            let sched_paused = restore_paused.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_secs(5)).await;
                let mut ticker = tokio::time::interval(Duration::from_secs(30));
                loop {
                    ticker.tick().await;
                    if sched_paused.load(Ordering::Acquire) {
                        continue;
                    }
                    let dir_tick = sched_dir.clone();
                    let bus_tick = sched_bus.clone();
                    let lock_tick = sched_lock.clone();
                    let paused_tick = sched_paused.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        if paused_tick.load(Ordering::Acquire) {
                            return;
                        }
                        if let Ok(_guard) = lock_tick.try_read() {
                            let _ = crate::automation::run_due_tasks_tick(&dir_tick, &bus_tick);
                        }
                    })
                    .await;
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::subscribe_stream,
            commands::desk_bootstrap,
            commands::desk_macro_indices,
            commands::desk_sector_momentum,
            commands::desk_watchlist_refresh,
            commands::desk_chart,
            commands::desk_search_symbols,
            commands::desk_watchlist_add,
            commands::desk_watchlist_remove,
            commands::desk_plan_calculate,
            commands::desk_plan_save,
            commands::desk_plan_draft_ai,
            commands::desk_simulate_tick,
            commands::desk_paper_order_preview,
            commands::desk_paper_order_submit,
            commands::harness_list_threads,
            commands::harness_legacy_research,
            commands::harness_get_thread,
            commands::harness_delete_thread,
            commands::harness_run,
            commands::harness_crystallize_skill,
            commands::harness_ai_pick_call,
            commands::harness_run_backtest_ab,
            commands::skills_list,
            commands::skills_get,
            commands::skills_run,
            commands::skills_fork,
            commands::skills_save_params,
            commands::skills_save_schedule,
            commands::skills_import_zip,
            commands::skills_trial_and_install,
            commands::skills_export_zip,
            commands::portfolio_overview,
            commands::portfolio_set_risk_binding,
            commands::portfolio_import_csv,
            commands::portfolio_manual_fill,
            commands::portfolio_backtest_run,
            commands::review_get_day,
            commands::review_save_day,
            commands::review_ai_draft,
            commands::memory_overview,
            commands::memory_search,
            commands::memory_rule_create,
            commands::memory_rule_toggle,
            commands::memory_rule_delete,
            commands::memory_entity_save,
            commands::memory_proposal_resolve,
            commands::settings_overview,
            commands::settings_save_llm,
            commands::settings_test_llm,
            commands::settings_test_jev,
            commands::settings_save_risk,
            commands::settings_save_market_source,
            commands::settings_test_market_source,
            commands::settings_mcp_profiles,
            commands::settings_mcp_action,
            commands::settings_dataset_call,
            commands::settings_purge_cache,
            commands::settings_export_backup,
            commands::settings_restore_backup,
            commands::settings_save_preferences,
            commands::settings_export_diagnostics,
            commands::cancel_task,
            commands::automation_overview,
            commands::automation_upsert_task,
            commands::automation_toggle_task,
            commands::automation_delete_task,
            commands::automation_restore_builtins,
            commands::automation_run_now,
            commands::ai_command_palette,
        ])
        .run(tauri::generate_context!())
        .expect("error while running AF Selector");
}
