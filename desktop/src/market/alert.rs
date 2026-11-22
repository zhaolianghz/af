use super::provider::MarketQuote;
use anyhow::Result;
use chrono::Utc;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlertRule {
    pub id: i64,
    pub symbol: String,
    pub rule_type: String,
    pub params: Value,
    pub state: String, // "armed", "triggered", "cooldown", "disabled"
    pub cooldown_sec: i64,
    pub plan_id: Option<i64>,
    pub last_triggered_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlertEvent {
    pub id: i64,
    pub rule_id: Option<i64>,
    pub symbol: String,
    pub triggered_at: String,
    pub message: String,
    pub snapshot: Value,
}

pub struct AlertEngine<'a> {
    conn: &'a Connection,
}

impl<'a> AlertEngine<'a> {
    pub fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }

    pub fn create_rule(
        &self,
        symbol: &str,
        rule_type: &str,
        params: Value,
        plan_id: Option<i64>,
    ) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO alert_rules (symbol, rule_type, params_json, state, cooldown_sec, plan_id, created_at, updated_at)
             VALUES (?1, ?2, ?3, 'armed', 300, ?4, ?5, ?5)",
            rusqlite::params![symbol, rule_type, params.to_string(), plan_id, now],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn list_rules(&self, symbol: Option<&str>) -> Result<Vec<AlertRule>> {
        let sql = match symbol {
            Some(sym) => format!(
                "SELECT id, symbol, rule_type, params_json, state, cooldown_sec, plan_id, last_triggered_at
                 FROM alert_rules WHERE symbol = '{sym}' ORDER BY id DESC"
            ),
            None => "SELECT id, symbol, rule_type, params_json, state, cooldown_sec, plan_id, last_triggered_at
                     FROM alert_rules ORDER BY id DESC".to_string(),
        };

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], |r| {
            let p_raw: String = r.get(3)?;
            let params = serde_json::from_str(&p_raw).unwrap_or(Value::Null);
            Ok(AlertRule {
                id: r.get(0)?,
                symbol: r.get(1)?,
                rule_type: r.get(2)?,
                params,
                state: r.get(4)?,
                cooldown_sec: r.get(5)?,
                plan_id: r.get(6)?,
                last_triggered_at: r.get(7)?,
            })
        })?;

        let mut rules = Vec::new();
        for r in rows {
            rules.push(r?);
        }
        Ok(rules)
    }

    pub fn list_events(&self, limit: i64) -> Result<Vec<AlertEvent>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, rule_id, symbol, triggered_at, snapshot_json, message
             FROM alert_events ORDER BY triggered_at DESC, id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit], |r| {
            let snap_raw: String = r.get(4)?;
            let snapshot = serde_json::from_str(&snap_raw).unwrap_or(Value::Null);
            Ok(AlertEvent {
                id: r.get(0)?,
                rule_id: r.get(1)?,
                symbol: r.get(2)?,
                triggered_at: r.get(3)?,
                snapshot,
                message: r.get(5)?,
            })
        })?;
        let mut events = Vec::new();
        for r in rows {
            events.push(r?);
        }
        Ok(events)
    }

    pub fn evaluate_quotes(&self, quotes: &[MarketQuote]) -> Result<Vec<AlertEvent>> {
        let now_dt = Utc::now();
        let now_str = now_dt.to_rfc3339();
        let now_sec = now_dt.timestamp();

        let rules = self.list_rules(None)?;
        let mut triggered_events = Vec::new();

        for rule in rules {
            if rule.state != "armed" && rule.state != "cooldown" {
                continue;
            }

            // Cooldown check
            if rule.state == "cooldown" {
                if let Some(ref last_time) = rule.last_triggered_at {
                    if let Ok(last_dt) = chrono::DateTime::parse_from_rfc3339(last_time) {
                        if now_sec - last_dt.timestamp() < rule.cooldown_sec {
                            continue; // Still cooling down
                        }
                    }
                }
            }

            // Find matching quote
            let quote = match quotes.iter().find(|q| q.symbol == rule.symbol) {
                Some(q) => q,
                None => continue,
            };

            let mut triggered = false;
            let mut message = String::new();

            match rule.rule_type.as_str() {
                "price_entry" | "price_stop_loss" | "price_take_profit" => {
                    let target = rule.params["target_price"].as_f64().unwrap_or(0.0);
                    let cond = rule.params["condition"].as_str().unwrap_or("gte");
                    let desc = rule.params["desc"].as_str().unwrap_or("价格触发");

                    if cond == "gte" && quote.last >= target {
                        triggered = true;
                        message = format!(
                            "【{}】{}: 现价 {:.2} >= 目标 {:.2}",
                            rule.symbol, desc, quote.last, target
                        );
                    } else if cond == "lte" && quote.last <= target {
                        triggered = true;
                        message = format!(
                            "【{}】{}: 现价 {:.2} <= 目标 {:.2}",
                            rule.symbol, desc, quote.last, target
                        );
                    }
                }
                "pct_chg" => {
                    let threshold = rule.params["threshold_pct"].as_f64().unwrap_or(5.0);
                    if quote.pct_chg.abs() >= threshold {
                        triggered = true;
                        message = format!(
                            "【{}】涨跌幅异动: 当日涨跌幅达到 {:.2}%",
                            rule.symbol, quote.pct_chg
                        );
                    }
                }
                "volume_surge" => {
                    let threshold = rule.params["threshold_ratio"].as_f64().unwrap_or(2.0);
                    let ratio = rule.params["volume_ratio"].as_f64().unwrap_or(1.0);
                    if ratio >= threshold {
                        triggered = true;
                        message = format!("【{}】量能突增: 量比达到 {:.2}", rule.symbol, ratio);
                    }
                }
                _ => {}
            }

            if triggered {
                let snapshot = json!({
                    "symbol": quote.symbol,
                    "last": quote.last,
                    "pct_chg": quote.pct_chg,
                    "volume": quote.volume,
                    "time": quote.time
                });

                self.conn.execute(
                    "INSERT INTO alert_events (rule_id, symbol, triggered_at, snapshot_json, message)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![rule.id, rule.symbol, now_str, snapshot.to_string(), message],
                )?;
                let event_id = self.conn.last_insert_rowid();

                self.conn.execute(
                    "UPDATE alert_rules SET state = 'cooldown', last_triggered_at = ?1, updated_at = ?1 WHERE id = ?2",
                    params![now_str, rule.id],
                )?;

                // macOS Native Notification dispatch (best effort)
                let msg_clone = message.clone();
                let sym_clone = rule.symbol.clone();
                std::thread::spawn(move || {
                    let script = format!(
                        "display notification \"{}\" with title \"AF Selector 交易预警 · {}\"",
                        msg_clone.replace('"', "\\\""),
                        sym_clone
                    );
                    let _ = Command::new("osascript").arg("-e").arg(script).output();
                });

                triggered_events.push(AlertEvent {
                    id: event_id,
                    rule_id: Some(rule.id),
                    symbol: rule.symbol,
                    triggered_at: now_str.clone(),
                    message,
                    snapshot,
                });
            }
        }

        Ok(triggered_events)
    }

    pub fn evaluate_quotes_with_watcher(
        &self,
        quotes: &[MarketQuote],
    ) -> Result<Vec<(AlertEvent, Option<crate::ai::WatcherAlertCard>)>> {
        let events = self.evaluate_quotes(quotes)?;
        let mut results = Vec::new();
        let watcher = crate::ai::WatcherAgent::new(self.conn);
        let mut gateway = crate::ai::LlmGateway::new(crate::ai::LlmConfig::default());

        for ev in events {
            let last_price = ev.snapshot["last"].as_f64().unwrap_or(0.0);
            let watcher_card = watcher
                .on_alert_triggered(
                    &ev.symbol,
                    "plan_entry",
                    last_price,
                    &ev.snapshot,
                    &mut gateway,
                )
                .ok()
                .map(|r| r.card);
            results.push((ev, watcher_card));
        }

        Ok(results)
    }
}
