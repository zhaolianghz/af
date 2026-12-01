pub mod alert;
pub mod feed;
pub(crate) mod flows;
pub mod hub;
pub mod indicator;
pub mod profile;
pub mod provider;
pub mod realtime;
pub mod sector;

pub use alert::{AlertEngine, AlertEvent, AlertRule};
pub use feed::{SubscriptionManager, SubscriptionTier, TradingSession, current_session};
pub use hub::{ChartCandle, ChartSeriesResponse, QuoteHub};
pub use indicator::{aggregate_bars, atr, boll, ema, macd, sma, volume_ratio};
pub use profile::{
    FeeTemplate, MacroIndexQuote, MarketProfile, SessionRange, fetch_live_macro_indices,
    generate_macro_indices, get_market_status,
};
pub use provider::{IntradayBar, MarketProvider, MarketQuote, ProviderCapabilities};
pub use realtime::{process_quotes_and_alerts, realtime_tick_step, sync_subscriptions_from_db};
pub use sector::{
    MarketRumorItem, SectorMomentumItem, SectorStockRef, demo_market_rumors, demo_sector_momentum,
    generate_market_rumors, generate_sector_momentum, load_desk_intelligence,
};
