pub mod broker;
pub mod ledger;
pub mod plan;
pub mod review;
pub mod risk;
pub mod watchlist;

pub use broker::{BrokerAdapter, OrderPreview, OrderReceipt, OrderRequest, PaperBroker};
pub use ledger::{
    Account, AccountSummary, FeeConfig, LedgerService, Position, TradeFill, calculate_fees,
};
pub use plan::{
    PlanService, PositionSizeResult, TakeProfitTarget, TradePlan, calculate_position_size,
    calculate_position_size_with_lot_size,
};
pub use risk::{
    RiskCheckResult, RiskConfig, RiskGate, RiskSkillBinding, load_risk_binding,
    resolve_risk_config, save_risk_binding, sync_risk_config_to_redline_skill,
};
pub use watchlist::{Watchlist, WatchlistItem, WatchlistService};
