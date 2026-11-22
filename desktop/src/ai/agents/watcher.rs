use crate::ai::gateway::LlmGateway;
use crate::ai::tools::ToolRegistry;
use anyhow::Result;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatcherAlertCard {
    pub event_id: String,
    pub symbol: String,
    pub trigger_type: String, // "plan_entry", "stop_loss", "volume_spike", "take_profit"
    pub trigger_price: f64,
    pub trigger_fact: String,
    pub impact_analysis: String,
    pub suggested_action: String,
    pub evidence_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatcherResult {
    pub summary: String,
    pub card: WatcherAlertCard,
    pub evidence_citations: Vec<String>,
}

pub struct WatcherAgent<'a> {
    pub conn: &'a Connection,
}

impl<'a> WatcherAgent<'a> {
    pub fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }

    pub fn on_alert_triggered(
        &self,
        symbol: &str,
        rule_type: &str,
        trigger_price: f64,
        rule_params: &Value,
        _gateway: &mut LlmGateway,
    ) -> Result<WatcherResult> {
        let tools = ToolRegistry::new(self.conn);
        let mut evidence_ids = Vec::new();

        // 1. Market snapshot
        let snap_res = tools.call_tool("market.snapshot", &json!({"symbol": symbol}))?;
        evidence_ids.push(snap_res.evidence_id.clone());

        // 2. Active plans
        let plans_res = tools.call_tool("plan.get_active", &json!({"symbol": symbol}))?;
        evidence_ids.push(plans_res.evidence_id.clone());

        // 3. Current position
        let pos_res = tools.call_tool(
            "ledger.position",
            &json!({"account_id": 1, "symbol": symbol}),
        )?;
        evidence_ids.push(pos_res.evidence_id.clone());

        let total_qty = pos_res.data["total_qty"].as_i64().unwrap_or(0);
        let sellable_qty = pos_res.data["sellable_qty"].as_i64().unwrap_or(0);
        let has_active_plans = plans_res
            .data
            .as_array()
            .map(|a| !a.is_empty())
            .unwrap_or(false);

        let (trigger_type, trigger_fact, impact, action) = match rule_type {
            "price_level" | "plan_entry" => {
                let fact = format!(
                    "标的 {} 现价 {:.2} 触及计划入场监测区间",
                    symbol, trigger_price
                );
                let imp = if has_active_plans {
                    "该标的当前有活跃交易计划待执行，买点已成立".to_string()
                } else {
                    "触及自选重点关卡价位，但暂无激活的计划".to_string()
                };
                let act = if has_active_plans {
                    "核对当前盘口买一/卖一差价，确认量能无异常后可一键执行模拟/实盘买入".to_string()
                } else {
                    "建议调用计划 Agent 起草入场计划".to_string()
                };
                ("plan_entry", fact, imp, act)
            }
            "stop_loss" => {
                let fact = format!(
                    "标的 {} 现价 {:.2} 击穿关键防守线/止损线",
                    symbol, trigger_price
                );
                let imp = format!(
                    "持仓现有 {} 股（其中可卖 {} 股），浮亏有进一步扩大风险",
                    total_qty, sellable_qty
                );
                let act = if sellable_qty > 0 {
                    "坚决执行铁律止损纪律，立即挂单卖出止损，严禁盲目扛单".to_string()
                } else {
                    "今日买入处于 T+1 锁定状态，密切监控收盘价，次日开盘优先卖出".to_string()
                };
                ("stop_loss", fact, imp, act)
            }
            "volume_spike" => {
                let fact = format!("标的 {} 盘中放量异动，即时量比突破阈值", symbol);
                let imp = "主力资金介入或消息面刺激，短线波动率急剧上升".to_string();
                let act = "观察是否伴随价格有效突破阻力位，避免盲目追高，等待分时回踩".to_string();
                ("volume_spike", fact, imp, act)
            }
            _ => {
                let fact = format!("标的 {} 触发预警规则: {}", symbol, rule_type);
                let imp = "监测到价格或量能偏离基线".to_string();
                let act = "建议调出分时与日线图复核形态".to_string();
                ("general_alert", fact, imp, act)
            }
        };

        let event_id = format!(
            "evt_watcher_{}_{}",
            symbol,
            chrono::Utc::now().timestamp_millis()
        );
        let card = WatcherAlertCard {
            event_id,
            symbol: symbol.to_string(),
            trigger_type: trigger_type.to_string(),
            trigger_price,
            trigger_fact,
            impact_analysis: impact,
            suggested_action: action,
            evidence_ids: evidence_ids.clone(),
        };

        let summary = format!(
            "盘中异动归因已生成: {} (价格: {:.2})",
            card.trigger_fact, trigger_price
        );

        Ok(WatcherResult {
            summary,
            card,
            evidence_citations: evidence_ids,
        })
    }
}
