use crate::skills::SkillService;
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn default_enabled_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RiskConfig {
    pub max_single_stock_ratio: f64,   // e.g. 0.20 (20%)
    pub max_total_position_ratio: f64, // e.g. 0.95 (95%)
    pub min_cash_reserve_ratio: f64,   // e.g. 0.05 (5%)
    pub max_drawdown_limit: f64,       // e.g. 0.15 (15%)
    pub block_st_stocks: bool,         // whether to reject ST stocks
    #[serde(default = "default_enabled_true")]
    pub enabled: bool,
}

impl Default for RiskConfig {
    fn default() -> Self {
        Self {
            max_single_stock_ratio: 0.20,
            max_total_position_ratio: 0.95,
            min_cash_reserve_ratio: 0.05,
            max_drawdown_limit: 0.15,
            block_st_stocks: true,
            enabled: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RiskSkillBinding {
    pub redline_skill_id: String,
    #[serde(default = "default_enabled_true")]
    pub redline_enabled: bool,
    #[serde(default)]
    pub disabled_discipline_ids: Vec<String>,
}

impl Default for RiskSkillBinding {
    fn default() -> Self {
        Self {
            redline_skill_id: "af/redline-balanced".to_string(),
            redline_enabled: true,
            disabled_discipline_ids: Vec::new(),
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

        if !self.config.enabled {
            warnings.push("铁律红线 Skill 当前已停用，本次委托跳过红线拦截".to_string());
            return RiskCheckResult {
                passed: true,
                warnings,
                errors,
            };
        }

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

        if !self.config.enabled {
            warnings.push("铁律红线 Skill 当前已停用，本次计划评估跳过红线拦截".to_string());
            let passed = errors.is_empty();
            return RiskCheckResult {
                passed,
                warnings,
                errors,
            };
        }

        let upper_sym = symbol.to_uppercase();
        if self.config.block_st_stocks
            && (upper_sym.starts_with("ST") || upper_sym.starts_with("*ST"))
        {
            errors.push(format!(
                "铁律红线拦截: 严禁制定 ST / *ST 退市风险股 ({symbol}) 买入计划"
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

        for r in active_rules {
            if r.category == "risk"
                && r.rule_code == "RULE_RISK_001"
                && total_assets > 0.0
                && max_risk_amt > total_assets * 0.0201
            {
                errors.push(format!(
                    "触发纪律硬约束 [{}]: 预估风险 {:.2} 元超过总资金 2.0% 纪律上限",
                    r.title, max_risk_amt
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

pub fn load_risk_binding(wb_conn: &Connection) -> RiskSkillBinding {
    wb_conn
        .query_row(
            "SELECT value_json FROM app_settings WHERE key = 'risk_binding'",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<RiskSkillBinding>(&raw).ok())
        .unwrap_or_default()
}

pub fn save_risk_binding(wb_conn: &Connection, binding: &RiskSkillBinding) -> Result<()> {
    let now = chrono::Utc::now().to_rfc3339();
    wb_conn.execute(
        "INSERT INTO app_settings (key, value_json, updated_at) VALUES ('risk_binding', ?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
        params![serde_json::to_string(binding)?, now],
    )?;
    Ok(())
}

/// Resolve active `RiskConfig` directly from the bound `risk_redline` Skill (with fallback to `global_risk_config`).
pub fn resolve_risk_config(wb_conn: &Connection) -> (RiskConfig, RiskSkillBinding) {
    let svc = SkillService::new(wb_conn);
    let _ = svc.seed_builtins();
    let binding = load_risk_binding(wb_conn);

    let mut cfg = wb_conn
        .query_row(
            "SELECT value_json FROM app_settings WHERE key = 'global_risk_config'",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<RiskConfig>(&raw).ok())
        .unwrap_or_default();

    if let Ok(detail) = svc.get_skill(&binding.redline_skill_id)
        && let Some(params_obj) = detail
            .params_schema
            .get("params")
            .and_then(Value::as_object)
    {
        let get_pct = |k: &str, fallback_ratio: f64| -> f64 {
            params_obj
                .get(k)
                .and_then(|spec| spec.get("default"))
                .and_then(Value::as_f64)
                .map(|pct| (pct / 100.0).clamp(0.0, 1.0))
                .unwrap_or(fallback_ratio)
        };
        let get_bool = |k: &str, fallback: bool| -> bool {
            params_obj
                .get(k)
                .and_then(|spec| spec.get("default"))
                .and_then(|v| v.as_bool().or_else(|| v.as_f64().map(|n| n != 0.0)))
                .unwrap_or(fallback)
        };
        cfg.max_single_stock_ratio = get_pct("max_single_stock_pct", cfg.max_single_stock_ratio);
        cfg.max_total_position_ratio =
            get_pct("max_total_position_pct", cfg.max_total_position_ratio);
        cfg.min_cash_reserve_ratio = get_pct("min_cash_reserve_pct", cfg.min_cash_reserve_ratio);
        cfg.max_drawdown_limit = get_pct("max_drawdown_pct", cfg.max_drawdown_limit);
        cfg.block_st_stocks = get_bool("block_st_stocks", cfg.block_st_stocks);
    }

    cfg.enabled = binding.redline_enabled;
    (cfg, binding)
}

/// Persist numeric parameters from a `RiskConfig` back onto a `risk_redline` Skill's parameter overrides.
pub fn sync_risk_config_to_redline_skill(wb_conn: &Connection, cfg: &RiskConfig) -> Result<()> {
    let mut binding = load_risk_binding(wb_conn);
    binding.redline_enabled = cfg.enabled;
    save_risk_binding(wb_conn, &binding)?;

    let svc = SkillService::new(wb_conn);
    let _ = svc.seed_builtins();
    if svc.get_skill(&binding.redline_skill_id).is_ok() {
        let mut overrides = BTreeMap::new();
        overrides.insert(
            "max_single_stock_pct".into(),
            json!((cfg.max_single_stock_ratio * 100.0).round()),
        );
        overrides.insert(
            "max_total_position_pct".into(),
            json!((cfg.max_total_position_ratio * 100.0).round()),
        );
        overrides.insert(
            "min_cash_reserve_pct".into(),
            json!((cfg.min_cash_reserve_ratio * 100.0).round()),
        );
        overrides.insert(
            "max_drawdown_pct".into(),
            json!((cfg.max_drawdown_limit * 100.0).round()),
        );
        overrides.insert("block_st_stocks".into(), json!(cfg.block_st_stocks));
        let _ = svc.save_skill_params(&binding.redline_skill_id, &overrides);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::WorkbenchDb;

    #[test]
    fn resolve_risk_config_uses_balanced_redline_and_param_overrides() {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        WorkbenchDb::init_schema(&conn).expect("init workbench schema");

        let (cfg, binding) = resolve_risk_config(&conn);
        assert_eq!(binding.redline_skill_id, "af/redline-balanced");
        assert!(binding.redline_enabled);
        assert!(cfg.enabled);
        assert!((cfg.max_single_stock_ratio - 0.20).abs() < 1e-6);
        assert!((cfg.max_total_position_ratio - 0.95).abs() < 1e-6);
        assert!((cfg.min_cash_reserve_ratio - 0.05).abs() < 1e-6);
        assert!((cfg.max_drawdown_limit - 0.15).abs() < 1e-6);
        assert!(cfg.block_st_stocks);

        let mut overrides = BTreeMap::new();
        overrides.insert("max_single_stock_pct".into(), json!(30));
        SkillService::new(&conn)
            .save_skill_params("af/redline-balanced", &overrides)
            .expect("save redline param override");

        let (updated, _) = resolve_risk_config(&conn);
        assert!((updated.max_single_stock_ratio - 0.30).abs() < 1e-6);
    }

    #[test]
    fn switching_redline_skill_changes_thresholds_and_disable_bypasses_gate() {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        WorkbenchDb::init_schema(&conn).expect("init workbench schema");

        save_risk_binding(
            &conn,
            &RiskSkillBinding {
                redline_skill_id: "af/redline-conservative".into(),
                redline_enabled: true,
                disabled_discipline_ids: vec!["af/discipline-max-loss-per-trade".into()],
            },
        )
        .expect("save conservative binding");

        let (cons_cfg, cons_binding) = resolve_risk_config(&conn);
        assert_eq!(cons_binding.redline_skill_id, "af/redline-conservative");
        assert!((cons_cfg.max_single_stock_ratio - 0.15).abs() < 1e-6);
        assert!((cons_cfg.max_total_position_ratio - 0.70).abs() < 1e-6);
        assert!((cons_cfg.min_cash_reserve_ratio - 0.30).abs() < 1e-6);
        assert!((cons_cfg.max_drawdown_limit - 0.10).abs() < 1e-6);
        assert!(cons_cfg.block_st_stocks);

        let blocked = RiskGate::new(cons_cfg).evaluate_order(
            "ST600001.SH",
            "BUY",
            6000,
            10.0,
            100_000.0,
            100_000.0,
            0.0,
            0.0,
            true,
            false,
        );
        assert!(!blocked.passed);
        assert!(!blocked.errors.is_empty());

        let mut disabled_binding = load_risk_binding(&conn);
        disabled_binding.redline_enabled = false;
        save_risk_binding(&conn, &disabled_binding).expect("disable redline");

        let (off_cfg, _) = resolve_risk_config(&conn);
        assert!(!off_cfg.enabled);
        let bypassed = RiskGate::new(off_cfg).evaluate_order(
            "ST600001.SH",
            "BUY",
            6000,
            10.0,
            100_000.0,
            100_000.0,
            0.0,
            0.0,
            true,
            false,
        );
        assert!(bypassed.passed);
        assert!(!bypassed.warnings.is_empty());
    }
}
