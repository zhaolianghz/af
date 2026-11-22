use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RiskConfig {
    pub max_single_stock_ratio: f64,   // e.g. 0.20 (20%)
    pub max_total_position_ratio: f64, // e.g. 0.95 (95%)
    pub min_cash_reserve_ratio: f64,   // e.g. 0.05 (5%)
    pub max_drawdown_limit: f64,       // e.g. 0.15 (15%)
    pub block_st_stocks: bool,         // whether to reject ST stocks
}

impl Default for RiskConfig {
    fn default() -> Self {
        Self {
            max_single_stock_ratio: 0.20,
            max_total_position_ratio: 0.95,
            min_cash_reserve_ratio: 0.05,
            max_drawdown_limit: 0.15,
            block_st_stocks: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RiskCheckResult {
    pub passed: bool,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
}

pub struct RiskGate {
    pub config: RiskConfig,
}

impl RiskGate {
    pub fn new(config: RiskConfig) -> Self {
        Self { config }
    }

    pub fn evaluate_order(
        &self,
        symbol: &str,
        side: &str,
        qty: i64,
        price: f64,
        total_assets: f64,
        current_cash: f64,
        existing_stock_val: f64,
        total_market_val: f64,
        is_st: bool,
        is_limit_up: bool,
    ) -> RiskCheckResult {
        let mut warnings = Vec::new();
        let mut errors = Vec::new();

        let norm_side = side.to_uppercase();
        let order_val = price * qty as f64;

        if is_st {
            if self.config.block_st_stocks {
                errors.push(format!(
                    "标的 {} 为 ST/风险警示股，已被全局风控拦截",
                    symbol
                ));
            } else {
                warnings.push(format!("标的 {} 存在 ST 风险提示", symbol));
            }
        }

        if norm_side == "BUY" {
            if is_limit_up {
                errors.push(format!("标的 {} 已触及涨停板，禁止追高买入", symbol));
            }

            // Check single stock concentration
            let new_stock_val = existing_stock_val + order_val;
            let single_ratio = if total_assets > 0.0 {
                new_stock_val / total_assets
            } else {
                1.0
            };
            if single_ratio > self.config.max_single_stock_ratio {
                errors.push(format!(
                    "单票持仓集中度超限: 买入后占比 {:.1}%，超过风控上限 {:.1}%",
                    single_ratio * 100.0,
                    self.config.max_single_stock_ratio * 100.0
                ));
            }

            // Check total position ratio
            let new_market_val = total_market_val + order_val;
            let total_ratio = if total_assets > 0.0 {
                new_market_val / total_assets
            } else {
                1.0
            };
            if total_ratio > self.config.max_total_position_ratio {
                errors.push(format!(
                    "账户总仓位超限: 买入后总仓位 {:.1}%，超过上限 {:.1}%",
                    total_ratio * 100.0,
                    self.config.max_total_position_ratio * 100.0
                ));
            }

            // Check minimum cash reserve
            let cash_after = current_cash - order_val;
            let min_cash = total_assets * self.config.min_cash_reserve_ratio;
            if cash_after < min_cash {
                warnings.push(format!(
                    "可用现金偏低: 买入后剩余可用 {:.2} 元，低于安全现金缓冲 {:.2} 元 ({:.1}%)",
                    cash_after,
                    min_cash,
                    self.config.min_cash_reserve_ratio * 100.0
                ));
            }
        }

        let passed = errors.is_empty();
        RiskCheckResult {
            passed,
            warnings,
            errors,
        }
    }

    pub fn evaluate_plan(
        &self,
        symbol: &str,
        entry_price: f64,
        stop_loss: f64,
        planned_qty: i64,
        max_risk_amt: f64,
        total_assets: f64,
        current_cash: f64,
        active_rules: &[crate::memory::ProceduralRule],
    ) -> RiskCheckResult {
        let mut warnings = Vec::new();
        let mut errors = Vec::new();

        if entry_price <= 0.0 {
            errors.push("计划买入价格必须大于0".to_string());
        }
        if stop_loss >= entry_price {
            errors.push(format!(
                "止损价 ({:.2}) 必须低于买入价 ({:.2})",
                stop_loss, entry_price
            ));
        }

        let plan_val = entry_price * planned_qty as f64;
        if total_assets > 0.0 {
            let single_ratio = plan_val / total_assets;
            if single_ratio > self.config.max_single_stock_ratio {
                errors.push(format!(
                    "计划买入金额 ({:.2}) 占总资产比例 {:.1}%，超过单票风控上限 {:.1}%",
                    plan_val,
                    single_ratio * 100.0,
                    self.config.max_single_stock_ratio * 100.0
                ));
            }

            // Check max risk per trade (e.g. 2% max portfolio risk)
            let risk_ratio = max_risk_amt / total_assets;
            if risk_ratio > 0.025 {
                warnings.push(format!(
                    "单笔最大风险敞口 ({:.2}) 占总资金 {:.2}%，偏离保守风控建议 (<=2.0%)",
                    max_risk_amt,
                    risk_ratio * 100.0
                ));
            }
        }

        if plan_val > current_cash {
            warnings.push(format!(
                "计划所需资金 ({:.2}) 超过当前可用现金 ({:.2})，激活前需确保资金到位",
                plan_val, current_cash
            ));
        }

        // Procedural rules verification
        for r in active_rules {
            if r.category == "risk" && r.rule_code == "RULE_RISK_001" {
                if total_assets > 0.0 && max_risk_amt > total_assets * 0.0201 {
                    errors.push(format!(
                        "触发纪律硬约束 [{}]: 预估风险 {:.2} 元超过总资金 2.0% 纪律上限",
                        r.title, max_risk_amt
                    ));
                }
            }
        }

        let passed = errors.is_empty();
        RiskCheckResult {
            passed,
            warnings,
            errors,
        }
    }
}
