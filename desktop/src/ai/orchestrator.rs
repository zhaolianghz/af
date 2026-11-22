use crate::ai::agents::{
    PlannerAgent, PlannerResult, ReviewerAgent, ReviewerResult, ScannerAgent, ScannerResult,
    WatcherAgent, WatcherResult,
};
use crate::ai::gateway::{LlmConfig, LlmGateway};
use anyhow::{Context, Result, bail};
use chrono::Utc;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub struct AgentOrchestrator<'a> {
    pub conn: &'a Connection,
    pub gateway: LlmGateway,
}

impl<'a> AgentOrchestrator<'a> {
    pub fn new(conn: &'a Connection, config: LlmConfig) -> Self {
        Self {
            conn,
            gateway: LlmGateway::new(config),
        }
    }

    pub fn run_agent(&mut self, role: &str, params: &Value) -> Result<Value> {
        let session_id = format!("sess_{}_{}", role, Utc::now().timestamp_millis());
        let now = Utc::now().to_rfc3339();

        // Ensure session record exists
        let _ = self.conn.execute(
            "INSERT INTO agent_sessions (session_id, agent_role, title, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![session_id, role, format!("{} 任务执行", role), now, now],
        );

        let result_val = match role.to_lowercase().as_str() {
            "scanner" => {
                let query = params
                    .get("query")
                    .and_then(|v| v.as_str())
                    .unwrap_or("核心标的扫描");
                let agent = ScannerAgent::new(self.conn);
                let res = agent.scan(query, &mut self.gateway)?;
                json!({
                    "role": "scanner",
                    "status": "success",
                    "summary": res.summary,
                    "candidates": res.candidates,
                    "evidence_citations": res.evidence_citations
                })
            }
            "planner" => {
                let symbol = params
                    .get("symbol")
                    .and_then(|v| v.as_str())
                    .unwrap_or("600519");
                let account_id = params
                    .get("account_id")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(1);
                let max_risk = params.get("max_risk_amt").and_then(|v| v.as_f64());
                let agent = PlannerAgent::new(self.conn);
                let res = agent.plan(symbol, account_id, max_risk, &mut self.gateway)?;
                json!({
                    "role": "planner",
                    "status": "success",
                    "summary": res.summary,
                    "draft": res.draft,
                    "evidence_citations": res.evidence_citations
                })
            }
            "watcher" => {
                let symbol = params
                    .get("symbol")
                    .and_then(|v| v.as_str())
                    .unwrap_or("600519");
                let rule_type = params
                    .get("rule_type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("plan_entry");
                let trigger_price = params
                    .get("trigger_price")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(150.0);
                let rule_params = params.get("rule_params").unwrap_or(&Value::Null);
                let agent = WatcherAgent::new(self.conn);
                let res = agent.on_alert_triggered(
                    symbol,
                    rule_type,
                    trigger_price,
                    rule_params,
                    &mut self.gateway,
                )?;
                json!({
                    "role": "watcher",
                    "status": "success",
                    "summary": res.summary,
                    "card": res.card,
                    "evidence_citations": res.evidence_citations
                })
            }
            "reviewer" => {
                let account_id = params
                    .get("account_id")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(1);
                let agent = ReviewerAgent::new(self.conn);
                let res = agent.review(account_id, &mut self.gateway)?;
                json!({
                    "role": "reviewer",
                    "status": "success",
                    "summary": res.summary,
                    "report": res.report,
                    "evidence_citations": res.evidence_citations
                })
            }
            _ => bail!("未识别的 Agent 角色: {}", role),
        };

        // Record agent run
        let _ = self.conn.execute(
            "INSERT INTO agent_runs (session_id, agent_role, prompt, model_used, total_tokens, status, result_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'success', ?6, ?7)",
            params![
                session_id,
                role,
                params.to_string(),
                self.gateway.get_model_for_role(role),
                0,
                result_val.to_string(),
                Utc::now().to_rfc3339()
            ],
        );

        Ok(result_val)
    }

    pub fn command_palette(&mut self, text: &str) -> Result<Value> {
        let t = text.trim();
        if t.contains("复盘") {
            self.run_agent("reviewer", &json!({"account_id": 1}))
        } else if t.contains("扫描") || t.contains("选股") || t.contains("突破") {
            self.run_agent("scanner", &json!({"query": t}))
        } else if t.contains("计划") || t.contains("买入") || t.contains("止损") {
            let code = t
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
                .find(|word| {
                    let (digits, suffix) = word.split_once('.').unwrap_or((word, ""));
                    digits.len() == 6
                        && digits.bytes().all(|b| b.is_ascii_digit())
                        && matches!(
                            suffix.to_ascii_uppercase().as_str(),
                            "" | "SH" | "SZ" | "BJ"
                        )
                });
            let symbol = code
                .or_else(|| {
                    [
                        ("茅台", "600519"),
                        ("平安银行", "000001"),
                        ("五粮液", "000858"),
                    ]
                    .into_iter()
                    .find(|(name, _)| t.contains(name))
                    .map(|(_, sym)| sym)
                })
                .context("请填写目标股票代码，例如 600519.SH")?;
            self.run_agent("planner", &json!({"symbol": symbol, "account_id": 1}))
        } else {
            // General query -> fallback to planner or scanner
            self.run_agent("scanner", &json!({"query": t}))
        }
    }
}
