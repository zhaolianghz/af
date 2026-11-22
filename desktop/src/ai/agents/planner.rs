use crate::ai::gateway::LlmGateway;
use crate::ai::tools::ToolRegistry;
use crate::trade::plan::{PositionSizeResult, TakeProfitTarget, calculate_position_size};
use anyhow::Result;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TradePlanDraft {
    pub account_id: i64,
    pub symbol: String,
    pub side: String,
    pub entry_low: f64,
    pub entry_high: f64,
    pub stop_loss: f64,
    pub take_profits: Vec<TakeProfitTarget>,
    pub max_risk_amt: f64,
    pub planned_qty: i64,
    pub risk_reward_ratio: f64,
    pub thesis: String,
    pub risk_check_passed: bool,
    pub risk_warnings: Vec<String>,
    pub risk_errors: Vec<String>,
    pub evidence_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlannerResult {
    pub summary: String,
    pub draft: TradePlanDraft,
    pub evidence_citations: Vec<String>,
}

pub struct PlannerAgent<'a> {
    pub conn: &'a Connection,
}

impl<'a> PlannerAgent<'a> {
    pub fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }

    pub fn plan(
        &self,
        symbol: &str,
        account_id: i64,
        max_risk: Option<f64>,
        _gateway: &mut LlmGateway,
    ) -> Result<PlannerResult> {
        let tools = ToolRegistry::new(self.conn);
        let mut evidence_ids = Vec::new();

        // 1. Market levels
        let lvl_res = tools.call_tool("market.levels", &json!({"symbol": symbol}))?;
        evidence_ids.push(lvl_res.evidence_id.clone());

        // 2. Account summary
        let acc_res =
            tools.call_tool("ledger.account_summary", &json!({"account_id": account_id}))?;
        evidence_ids.push(acc_res.evidence_id.clone());

        // 3. Query active discipline rules
        let rules_res = tools.call_tool("memory.query_rules", &json!({"category": "risk"}))?;
        evidence_ids.push(rules_res.evidence_id.clone());

        let cur_price = lvl_res.data["current_price"].as_f64().unwrap_or(100.0);
        let support = lvl_res.data["support"].as_f64().unwrap_or(cur_price * 0.95);
        let resistance = lvl_res.data["resistance"]
            .as_f64()
            .unwrap_or(cur_price * 1.08);
        let atr = lvl_res.data["atr"].as_f64().unwrap_or(cur_price * 0.03);

        let total_assets = acc_res.data["total_assets"].as_f64().unwrap_or(1_000_000.0);
        let cash = acc_res.data["cash"].as_f64().unwrap_or(1_000_000.0);

        // Standard trading plan calculation
        let entry_low = (cur_price * 0.995 * 100.0).round() / 100.0;
        let entry_high = (cur_price * 1.005 * 100.0).round() / 100.0;
        let mid_entry = (entry_low + entry_high) / 2.0;

        // Stop loss: placed below support or 2*ATR
        let stop_loss = ((support - 0.5 * atr).min(mid_entry * 0.95) * 100.0).round() / 100.0;

        // Primary take profit: placed at resistance
        let tp1 = (resistance * 100.0).round() / 100.0;
        let tp2 = (resistance * 1.05 * 100.0).round() / 100.0;

        let risk_amt = max_risk.unwrap_or(total_assets * 0.015); // Default 1.5% max risk
        let pos_calc =
            calculate_position_size(total_assets, risk_amt, mid_entry, stop_loss, Some(tp1))?;

        // 4. Pre-trade Risk evaluation
        let risk_res = tools.call_tool(
            "risk.evaluate_plan",
            &json!({
                "symbol": symbol,
                "entry_price": mid_entry,
                "stop_loss": stop_loss,
                "planned_qty": pos_calc.planned_qty,
                "max_risk_amt": risk_amt,
                "total_assets": total_assets,
                "current_cash": cash
            }),
        )?;
        evidence_ids.push(risk_res.evidence_id.clone());

        let passed = risk_res.data["passed"].as_bool().unwrap_or(true);
        let warnings = risk_res.data["warnings"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let errors = risk_res.data["errors"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();

        let thesis = format!(
            "基于支撑位 {:.2} 及 ATR={:.2} 构建回踩低吸计划。止损设于 {:.2}，第一目标位 {:.2} (预期 R 倍数 {:.2})。遵守 A 股 100 股一手约束及单票风控。",
            support, atr, stop_loss, tp1, pos_calc.risk_reward_ratio
        );

        let draft = TradePlanDraft {
            account_id,
            symbol: symbol.to_string(),
            side: "BUY".to_string(),
            entry_low,
            entry_high,
            stop_loss,
            take_profits: vec![
                TakeProfitTarget {
                    target_price: tp1,
                    close_ratio: 0.5,
                },
                TakeProfitTarget {
                    target_price: tp2,
                    close_ratio: 0.5,
                },
            ],
            max_risk_amt: risk_amt,
            planned_qty: pos_calc.planned_qty,
            risk_reward_ratio: pos_calc.risk_reward_ratio,
            thesis: thesis.clone(),
            risk_check_passed: passed,
            risk_warnings: warnings,
            risk_errors: errors,
            evidence_ids: evidence_ids.clone(),
        };

        let summary = format!(
            "已为标的 {} 起草结构化交易计划草案。入场区间 [{:.2}, {:.2}]，止损 {:.2}，建议仓位 {} 股，预期盈亏比 {:.2}R。风控状态: {}",
            symbol,
            entry_low,
            entry_high,
            stop_loss,
            pos_calc.planned_qty,
            pos_calc.risk_reward_ratio,
            if passed {
                "通过"
            } else {
                "存在硬性拦截"
            }
        );

        Ok(PlannerResult {
            summary,
            draft,
            evidence_citations: evidence_ids,
        })
    }
}
