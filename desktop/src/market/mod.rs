pub mod alert;
pub mod feed;
pub mod indicator;
pub mod profile;
pub mod provider;

pub use alert::{AlertEngine, AlertEvent, AlertRule};
pub use feed::{SubscriptionManager, SubscriptionTier, TradingSession, current_session};
pub use indicator::{aggregate_bars, atr, boll, ema, macd, sma, volume_ratio};
pub use profile::{
    FeeTemplate, MacroIndexQuote, MarketProfile, SessionRange, generate_macro_indices,
    get_market_status,
};
pub use provider::{IntradayBar, MarketProvider, MarketQuote, ProviderCapabilities};
