use crate::ai::gateway::LlmConfig;
use crate::ai::runtime::AgentRuntime;
use crate::market::AlertEvent;
use anyhow::Result;
use chrono::{DateTime, Utc};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutedWatcherResult {
    pub routed: bool,
    pub reason: Option<String>,
    pub card: Option<Value>,
}

/// Lightweight Event Router (v2.0 Section 3 & 4.2):
/// Cooldown debounce + stale in-flight cancellation + monthly budget fuse -> single-hop watcher.
pub struct EventRouter {
    cooldown_sec: i64,
    last_routed_at: Mutex<HashMap<String, DateTime<Utc>>>,
    inflight_tokens: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl EventRouter {
    pub fn new(cooldown_sec: i64) -> Self {
        Self {
            cooldown_sec,
            last_routed_at: Mutex::new(HashMap::new()),
            inflight_tokens: Mutex::new(HashMap::new()),
        }
    }

    pub fn route_alert(
        &self,
        wb_conn: &Connection,
        mkt_conn: &Connection,
        data_dir: &Path,
        config: LlmConfig,
        event: &AlertEvent,
        trigger_price: f64,
        rule_type: &str,
    ) -> Result<RoutedWatcherResult> {
        let now = Utc::now();
        let key = format!("{}:{}", event.symbol, rule_type);

        // 1. Cooldown debounce
        {
            let mut last_map = self.last_routed_at.lock().unwrap();
            if let Some(prev) = last_map.get(&key)
                && (now - *prev).num_seconds() < self.cooldown_sec
            {
                return Ok(RoutedWatcherResult {
                    routed: false,
                    reason: Some(format!("事件处于 {} 秒冷却防抖窗口内", self.cooldown_sec)),
                    card: None,
                });
            }
            last_map.insert(key.clone(), now);
        }

        // 2. Cancel any stale in-flight watcher task for this symbol
        let cancel_flag = Arc::new(AtomicBool::new(false));
        {
            let mut inflight = self.inflight_tokens.lock().unwrap();
            if let Some(old) = inflight.insert(event.symbol.clone(), cancel_flag.clone()) {
                old.store(true, Ordering::Relaxed);
            }
        }

        // 3. Single-hop watcher invocation with monthly budget awareness
        let mut rt =
            AgentRuntime::new(wb_conn, mkt_conn, data_dir, config).with_cancel(cancel_flag);
        let card = rt.run_watcher_single_hop(&event.symbol, rule_type, trigger_price)?;

        {
            let mut inflight = self.inflight_tokens.lock().unwrap();
            inflight.remove(&event.symbol);
        }

        Ok(RoutedWatcherResult {
            routed: true,
            reason: None,
            card: Some(card),
        })
    }
}
