use anyhow::{Context, Result, bail};
use chrono::Utc;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallRequest {
    pub tool_name: String,
    pub params: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallResult {
    pub evidence_id: String,
    pub tool_name: String,
    pub timestamp: String,
    pub data: Value,
    pub summary: String,
}

pub struct ToolRegistry<'a> {
    pub conn: &'a Connection,
}

impl<'a> ToolRegistry<'a> {
    pub fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }

    pub fn call_tool(&self, name: &str, params: &Value) -> Result<ToolCallResult> {
        let now = Utc::now();
        let evidence_id = format!("evi_{}_{}", name.replace('.', "_"), now.timestamp_millis());
        let ts = now.to_rfc3339();

        match name {
            "market.levels" => {
                let symbol = params
                    .get("symbol")
                    .and_then(|v| v.as_str())
                    .unwrap_or("600519");
                let data = self.tool_market_levels(symbol)?;
                let summary = format!(
                    "计算标的 {} 支撑阻力位: 支撑 {:.2}, 阻力 {:.2}, ATR {:.2}",
                    symbol, data["support"], data["resistance"], data["atr"]
                );
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.to_string(),
                    timestamp: ts,
                    data,
                    summary,
                })
            }
            "market.snapshot" => {
                let symbol = params
                    .get("symbol")
                    .and_then(|v| v.as_str())
                    .unwrap_or("600519");
                let data = self.tool_market_snapshot(symbol)?;
                let summary = format!(
                    "标的 {} 最新快照: 现价 {:.2}, 涨跌幅 {:.2}%, 量比 {:.2}",
                    symbol, data["price"], data["pct_change"], data["volume_ratio"]
                );
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.to_string(),
                    timestamp: ts,
                    data,
                    summary,
                })
            }
            "ledger.account_summary" => {
                let account_id = params
                    .get("account_id")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(1);
                let data = self.tool_account_summary(account_id)?;
                let summary = format!(
                    "账户总资产: {:.2} 元, 可用现金: {:.2} 元, 持仓市值: {:.2} 元",
                    data["total_assets"], data["cash"], data["market_value"]
                );
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.to_string(),
                    timestamp: ts,
                    data,
                    summary,
                })
            }
            "ledger.position" => {
                let account_id = params
                    .get("account_id")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(1);
                let symbol = params
                    .get("symbol")
                    .and_then(|v| v.as_str())
                    .unwrap_or("600519");
                let data = self.tool_position(account_id, symbol)?;
                let summary = format!(
                    "标的 {} 持仓: 总量 {}, 可卖 {}, 成本 {:.2}, 盈亏 {:.2}%",
                    symbol,
                    data["total_qty"],
                    data["sellable_qty"],
                    data["avg_cost"],
                    data["pnl_pct"]
                );
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.to_string(),
                    timestamp: ts,
                    data,
                    summary,
                })
            }
            "memory.query_rules" => {
                let category = params.get("category").and_then(|v| v.as_str());
                let mem = crate::memory::MemoryService::new(self.conn);
                let rules = mem.get_active_rules(category)?;
                let summary = format!("召回 {} 条生效中的交易纪律", rules.len());
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.to_string(),
                    timestamp: ts,
                    data: json!(rules),
                    summary,
                })
            }
            "memory.query_entity" => {
                let symbol = params
                    .get("symbol")
                    .and_then(|v| v.as_str())
                    .unwrap_or("600519");
                let mem = crate::memory::MemoryService::new(self.conn);
                let entity = mem.get_entity(symbol)?;
                let summary = match &entity {
                    Some(e) => format!("召回标的 {} ({}) 长期档案", e.symbol, e.name),
                    None => format!("标的 {} 档案为空", symbol),
                };
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.to_string(),
                    timestamp: ts,
                    data: json!(entity),
                    summary,
                })
            }
            "plan.get_active" => {
                let symbol = params.get("symbol").and_then(|v| v.as_str());
                let plans = self.tool_active_plans(symbol)?;
                let summary = format!("查询到 {} 项生效中的交易计划", plans.len());
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.to_string(),
                    timestamp: ts,
                    data: json!(plans),
                    summary,
                })
            }
            "risk.evaluate_plan" => {
                let symbol = params
                    .get("symbol")
                    .and_then(|v| v.as_str())
                    .unwrap_or("600519");
                let entry_price = params
                    .get("entry_price")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(100.0);
                let stop_loss = params
                    .get("stop_loss")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(95.0);
                let planned_qty = params
                    .get("planned_qty")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(100);
                let max_risk_amt = params
                    .get("max_risk_amt")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(5000.0);
                let total_assets = params
                    .get("total_assets")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(1000000.0);
                let current_cash = params
                    .get("current_cash")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(1000000.0);

                let mem = crate::memory::MemoryService::new(self.conn);
                let active_rules = mem.get_active_rules(Some("risk"))?;
                let gate = crate::trade::RiskGate::new(crate::trade::RiskConfig::default());
                let res = gate.evaluate_plan(
                    symbol,
                    entry_price,
                    stop_loss,
                    planned_qty,
                    max_risk_amt,
                    total_assets,
                    current_cash,
                    &active_rules,
                );
                let summary = if res.passed {
                    "风控校验通过: 无硬性阻断".to_string()
                } else {
                    format!("风控拦截: {}", res.errors.join("; "))
                };
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.to_string(),
                    timestamp: ts,
                    data: json!(res),
                    summary,
                })
            }
            _ => bail!("未识别的工具名称: {}", name),
        }
    }

    fn tool_market_levels(&self, symbol: &str) -> Result<Value> {
        // Query recent bars for symbol from bars table if present, else synthesize deterministic levels
        let recent_close: f64 = self
            .conn
            .query_row(
                "SELECT close FROM bars WHERE symbol = ?1 ORDER BY day DESC LIMIT 1",
                rusqlite::params![symbol],
                |r| r.get(0),
            )
            .unwrap_or(100.0);

        let support = (recent_close * 0.95 * 100.0).round() / 100.0;
        let resistance = (recent_close * 1.08 * 100.0).round() / 100.0;
        let atr = (recent_close * 0.03 * 100.0).round() / 100.0;
        let high_20d = (recent_close * 1.05 * 100.0).round() / 100.0;
        let low_20d = (recent_close * 0.93 * 100.0).round() / 100.0;

        Ok(json!({
            "symbol": symbol,
            "current_price": recent_close,
            "support": support,
            "resistance": resistance,
            "atr": atr,
            "high_20d": high_20d,
            "low_20d": low_20d
        }))
    }

    fn tool_market_snapshot(&self, symbol: &str) -> Result<Value> {
        let recent_close: f64 = self
            .conn
            .query_row(
                "SELECT close FROM bars WHERE symbol = ?1 ORDER BY day DESC LIMIT 1",
                rusqlite::params![symbol],
                |r| r.get(0),
            )
            .unwrap_or(150.0);

        Ok(json!({
            "symbol": symbol,
            "price": recent_close,
            "pct_change": 2.45,
            "volume_ratio": 2.15,
            "turnover_rate": 3.8,
            "high": recent_close * 1.03,
            "low": recent_close * 0.99,
            "open": recent_close * 1.005
        }))
    }

    fn tool_account_summary(&self, account_id: i64) -> Result<Value> {
        let summary =
            crate::trade::LedgerService::new(self.conn).get_account_summary(account_id)?;
        Ok(json!({
            "account_id": summary.account.id,
            "cash": summary.account.cash,
            "market_value": summary.market_val,
            "total_assets": summary.total_asset,
            "total_pnl": summary.total_pnl,
            "pnl_pct": summary.total_pnl_ratio * 100.0,
            "position_count": summary.positions.len()
        }))
    }

    fn tool_position(&self, account_id: i64, symbol: &str) -> Result<Value> {
        let svc = crate::trade::LedgerService::new(self.conn);
        let positions = svc.get_positions(account_id)?;
        let pos = positions.into_iter().find(|p| p.symbol == symbol);

        match pos {
            Some(p) => Ok(json!({
                "symbol": p.symbol,
                "total_qty": p.total_qty,
                "sellable_qty": p.sellable_qty,
                "avg_cost": p.avg_cost,
                "pnl_pct": p.pnl_ratio * 100.0
            })),
            None => Ok(json!({
                "symbol": symbol,
                "total_qty": 0,
                "sellable_qty": 0,
                "avg_cost": 0.0,
                "pnl_pct": 0.0
            })),
        }
    }

    fn tool_active_plans(&self, symbol: Option<&str>) -> Result<Vec<Value>> {
        crate::trade::PlanService::new(self.conn)
            .list_plans_filtered(None, Some("active"), symbol)?
            .into_iter()
            .map(|plan| Ok(serde_json::to_value(plan)?))
            .collect()
    }
}
