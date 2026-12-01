use anyhow::{Result, bail};
use chrono::Utc;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TakeProfitTarget {
    pub target_price: f64,
    pub close_ratio: f64, // e.g. 0.5 (close 50%)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TradePlan {
    #[serde(default)]
    pub id: i64,
    pub account_id: i64,
    pub symbol: String,
    pub side: String, // "BUY" or "SELL"
    pub entry_low: f64,
    pub entry_high: f64,
    pub stop_loss: f64,
    pub take_profits: Vec<TakeProfitTarget>,
    pub max_risk_amt: f64,
    pub planned_qty: i64,
    pub status: String, // "draft", "active", "executed", "invalidated"
    pub thesis: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PositionSizeResult {
    pub planned_qty: i64,
    pub planned_capital: f64,
    pub capital_ratio: f64,
    pub risk_per_share: f64,
    pub total_risk_amt: f64,
    pub risk_reward_ratio: f64,
}

pub fn calculate_position_size(
    total_assets: f64,
    max_risk_amt: f64,
    entry_price: f64,
    stop_loss: f64,
    primary_target: Option<f64>,
) -> Result<PositionSizeResult> {
    calculate_position_size_with_lot_size(
        total_assets,
        max_risk_amt,
        entry_price,
        stop_loss,
        primary_target,
        100,
    )
}

pub fn calculate_position_size_with_lot_size(
    total_assets: f64,
    max_risk_amt: f64,
    entry_price: f64,
    stop_loss: f64,
    primary_target: Option<f64>,
    lot_size: u32,
) -> Result<PositionSizeResult> {
    if total_assets <= 0.0 {
        bail!("总资产必须大于0");
    }
    if entry_price <= 0.0 {
        bail!("买入价格必须大于0");
    }
    let risk_per_share = (entry_price - stop_loss).abs();
    if risk_per_share < 1e-4 {
        bail!("止损距离过小或无效");
    }

    let lot = if lot_size == 0 { 1.0 } else { lot_size as f64 };
    let raw_shares = max_risk_amt / risk_per_share;
    let mut planned_qty = (raw_shares / lot).floor() as i64 * lot as i64;
    if planned_qty < lot as i64 {
        planned_qty = lot as i64; // 最低一手
    }

    let mut planned_capital = planned_qty as f64 * entry_price;
    // 不超过总资产
    if planned_capital > total_assets {
        planned_qty = (total_assets / entry_price / lot).floor() as i64 * lot as i64;
        planned_capital = planned_qty as f64 * entry_price;
    }

    let actual_risk = planned_qty as f64 * risk_per_share;
    let capital_ratio = planned_capital / total_assets;
    let risk_reward_ratio = match primary_target {
        Some(target) if target > entry_price => (target - entry_price) / risk_per_share,
        _ => 0.0,
    };

    Ok(PositionSizeResult {
        planned_qty,
        planned_capital,
        capital_ratio,
        risk_per_share,
        total_risk_amt: actual_risk,
        risk_reward_ratio,
    })
}

pub struct PlanService<'a> {
    conn: &'a Connection,
}

impl<'a> PlanService<'a> {
    pub fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }

    pub fn list_plans(
        &self,
        account_id: Option<i64>,
        status: Option<&str>,
    ) -> Result<Vec<TradePlan>> {
        self.list_plans_filtered(account_id, status, None)
    }

    pub fn list_plans_filtered(
        &self,
        account_id: Option<i64>,
        status: Option<&str>,
        symbol: Option<&str>,
    ) -> Result<Vec<TradePlan>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, account_id, symbol, side, entry_low, entry_high, stop_loss, take_profits_json,
                    max_risk_amt, planned_qty, status, thesis, created_at, updated_at
             FROM trade_plans WHERE (?1 IS NULL OR account_id = ?1)
                 AND (?2 IS NULL OR status = ?2) AND (?3 IS NULL OR symbol = ?3)
             ORDER BY id DESC",
        )?;
        let rows = stmt.query_map(params![account_id, status, symbol], |r| {
            let tp_raw: String = r.get(7)?;
            let take_profits = serde_json::from_str(&tp_raw).unwrap_or_default();
            Ok(TradePlan {
                id: r.get(0)?,
                account_id: r.get(1)?,
                symbol: r.get(2)?,
                side: r.get(3)?,
                entry_low: r.get(4)?,
                entry_high: r.get(5)?,
                stop_loss: r.get(6)?,
                take_profits,
                max_risk_amt: r.get(8)?,
                planned_qty: r.get(9)?,
                status: r.get(10)?,
                thesis: r.get(11)?,
                created_at: r.get(12)?,
                updated_at: r.get(13)?,
            })
        })?;

        let mut plans = Vec::new();
        for r in rows {
            plans.push(r?);
        }
        Ok(plans)
    }

    pub fn save_plan(&self, plan: &TradePlan) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        let tp_json = serde_json::to_string(&plan.take_profits)?;
        let tx = rusqlite::Transaction::new_unchecked(
            self.conn,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let write = if plan.id > 0 {
            tx.execute(
                "UPDATE trade_plans SET
                   account_id = ?1, symbol = ?2, side = ?3, entry_low = ?4, entry_high = ?5,
                   stop_loss = ?6, take_profits_json = ?7, max_risk_amt = ?8, planned_qty = ?9,
                   status = ?10, thesis = ?11, updated_at = ?12
                 WHERE id = ?13",
                params![
                    plan.account_id,
                    plan.symbol,
                    plan.side,
                    plan.entry_low,
                    plan.entry_high,
                    plan.stop_loss,
                    tp_json,
                    plan.max_risk_amt,
                    plan.planned_qty,
                    plan.status,
                    plan.thesis,
                    now,
                    plan.id
                ],
            )
        } else {
            tx.execute(
                "INSERT INTO trade_plans (account_id, symbol, side, entry_low, entry_high, stop_loss, take_profits_json, max_risk_amt, planned_qty, status, thesis, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    plan.account_id, plan.symbol, plan.side, plan.entry_low, plan.entry_high,
                    plan.stop_loss, tp_json, plan.max_risk_amt, plan.planned_qty,
                    plan.status, plan.thesis, now, now
                ],
            )
        };
        match write {
            Err(rusqlite::Error::SqliteFailure(err, _))
                if err.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE =>
            {
                bail!(
                    "该账户的 {} 在 ¥{:.2} 已有同方向的激活计划",
                    plan.symbol,
                    plan.entry_high
                )
            }
            result => anyhow::ensure!(result? == 1, "交易计划不存在"),
        }
        let id = if plan.id > 0 {
            plan.id
        } else {
            tx.last_insert_rowid()
        };
        self.sync_alerts(id, plan)?;
        tx.commit()?;
        Ok(id)
    }

    pub fn update_status(&self, id: i64, new_status: &str) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "UPDATE trade_plans SET status = ?1, updated_at = ?2 WHERE id = ?3",
            params![new_status, now, id],
        )?;
        if new_status != "active" {
            // Disable associated alert rules
            self.conn.execute(
                "UPDATE alert_rules SET state = 'disabled', updated_at = ?1 WHERE plan_id = ?2",
                params![now, id],
            )?;
        }
        Ok(())
    }

    fn sync_alerts(&self, plan_id: i64, plan: &TradePlan) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        // Remove existing alerts for this plan
        self.conn.execute(
            "DELETE FROM alert_rules WHERE plan_id = ?1",
            params![plan_id],
        )?;

        if plan.status != "active" {
            return Ok(());
        }

        // 1. Entry price alert
        let entry_params = json!({
            "target_price": plan.entry_high,
            "condition": "lte",
            "desc": format!("触及买入计划区间上限 {:.2}", plan.entry_high)
        });
        self.conn.execute(
            "INSERT INTO alert_rules (symbol, rule_type, params_json, state, cooldown_sec, plan_id, created_at, updated_at)
             VALUES (?1, 'price_entry', ?2, 'armed', 300, ?3, ?4, ?4)",
            params![plan.symbol, entry_params.to_string(), plan_id, now],
        )?;

        // 2. Stop loss alert
        let sl_params = json!({
            "target_price": plan.stop_loss,
            "condition": "lte",
            "desc": format!("触及计划止损位 {:.2}", plan.stop_loss)
        });
        self.conn.execute(
            "INSERT INTO alert_rules (symbol, rule_type, params_json, state, cooldown_sec, plan_id, created_at, updated_at)
             VALUES (?1, 'price_stop_loss', ?2, 'armed', 300, ?3, ?4, ?4)",
            params![plan.symbol, sl_params.to_string(), plan_id, now],
        )?;

        // 3. Take profit alert
        for (i, tp) in plan.take_profits.iter().enumerate() {
            let tp_params = json!({
                "target_price": tp.target_price,
                "condition": "gte",
                "desc": format!("触及止盈目标 #{} {:.2}", i + 1, tp.target_price)
            });
            self.conn.execute(
                "INSERT INTO alert_rules (symbol, rule_type, params_json, state, cooldown_sec, plan_id, created_at, updated_at)
                 VALUES (?1, 'price_take_profit', ?2, 'armed', 300, ?3, ?4, ?4)",
                params![plan.symbol, tp_params.to_string(), plan_id, now],
            )?;
        }

        Ok(())
    }
}
