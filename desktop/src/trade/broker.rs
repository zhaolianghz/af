use super::{
    ledger::{LedgerService, calculate_fees},
    risk::{RiskCheckResult, RiskConfig, RiskGate},
};
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrderRequest {
    pub account_id: i64,
    pub symbol: String,
    pub side: String, // "BUY" or "SELL"
    pub price: f64,
    pub qty: i64,
    pub plan_id: Option<i64>,
    pub source_run_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrderPreview {
    pub symbol: String,
    pub side: String,
    pub price: f64,
    pub qty: i64,
    pub total_amount: f64,
    pub fee_commission: f64,
    pub fee_stamp: f64,
    pub fee_transfer: f64,
    pub total_fee: f64,
    pub net_amount: f64,
    pub risk_check: RiskCheckResult,
    pub confirm_token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrderReceipt {
    pub fill_id: i64,
    pub symbol: String,
    pub side: String,
    pub price: f64,
    pub qty: i64,
    pub total_fee: f64,
    pub trade_time: String,
    pub broker_ref: String,
}

pub trait BrokerAdapter {
    fn mode(&self) -> &'static str;
    fn preview_order(&self, req: &OrderRequest) -> Result<OrderPreview>;
    fn submit_order(&self, req: &OrderRequest, confirm_token: &str) -> Result<OrderReceipt>;
}

pub struct PaperBroker<'a> {
    pub ledger: LedgerService<'a>,
    pub risk: RiskGate,
}

impl<'a> PaperBroker<'a> {
    pub fn new(ledger: LedgerService<'a>, risk_config: Option<RiskConfig>) -> Self {
        Self {
            ledger,
            risk: RiskGate::new(risk_config.unwrap_or_default()),
        }
    }
}

impl<'a> BrokerAdapter for PaperBroker<'a> {
    fn mode(&self) -> &'static str {
        "paper"
    }

    fn preview_order(&self, req: &OrderRequest) -> Result<OrderPreview> {
        let summary = self.ledger.get_account_summary(req.account_id)?;
        let total_amount = req.price * req.qty as f64;
        let (comm, stamp, trans) =
            calculate_fees(&req.side, req.price, req.qty, &summary.account.fee_config);
        let total_fee = comm + stamp + trans;
        let net_amount = if req.side.to_uppercase() == "BUY" {
            total_amount + total_fee
        } else {
            total_amount - total_fee
        };

        let existing_pos = summary.positions.iter().find(|p| p.symbol == req.symbol);
        let existing_stock_val = existing_pos.map(|p| p.market_val).unwrap_or(0.0);

        let is_st = req.symbol.starts_with("ST") || req.symbol.starts_with("*ST");
        let risk_check = self.risk.evaluate_order(
            &req.symbol,
            &req.side,
            req.qty,
            req.price,
            summary.total_asset,
            summary.account.cash,
            existing_stock_val,
            summary.market_val,
            is_st,
            false,
        );

        let token = format!(
            "paper_{}_{}_{}_{}_{}",
            req.account_id,
            req.symbol,
            req.side,
            req.qty,
            chrono::Utc::now().timestamp_millis()
        );

        Ok(OrderPreview {
            symbol: req.symbol.clone(),
            side: req.side.to_uppercase(),
            price: req.price,
            qty: req.qty,
            total_amount,
            fee_commission: comm,
            fee_stamp: stamp,
            fee_transfer: trans,
            total_fee,
            net_amount,
            risk_check,
            confirm_token: token,
        })
    }

    fn submit_order(&self, req: &OrderRequest, _confirm_token: &str) -> Result<OrderReceipt> {
        let preview = self.preview_order(req)?;
        if !preview.risk_check.passed {
            bail!("风控检查未通过: {}", preview.risk_check.errors.join("; "));
        }

        let broker_ref = format!("paper_sim_{}", chrono::Utc::now().timestamp_millis());
        let fill = self.ledger.record_fill(
            req.account_id,
            &req.symbol,
            &req.side,
            req.qty,
            req.price,
            None,
            Some(&broker_ref),
            req.plan_id,
            req.source_run_id,
        )?;

        Ok(OrderReceipt {
            fill_id: fill.id,
            symbol: fill.symbol,
            side: fill.side,
            price: fill.price,
            qty: fill.qty,
            total_fee: fill.fee_commission + fill.fee_stamp + fill.fee_transfer,
            trade_time: fill.trade_time,
            broker_ref,
        })
    }
}
