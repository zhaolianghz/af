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
}
