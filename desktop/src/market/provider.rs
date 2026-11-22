use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderCapabilities {
    pub daily_bars: bool,
    pub intraday_bars: bool,     // 1m / 5m / 15m / 60m
    pub realtime_snapshot: bool, // 实时快照
    pub push_stream: bool,       // WebSocket / SSE 主动推送
    pub batch_limit: usize,      // 单批上限
}

impl Default for ProviderCapabilities {
    fn default() -> Self {
        Self {
            daily_bars: true,
            intraday_bars: true,
            realtime_snapshot: true,
            push_stream: false,
            batch_limit: 20,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketQuote {
    pub symbol: String,
    pub name: Option<String>,
    pub last: f64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close_prev: f64,
    pub volume: f64,
    pub turnover: f64,
    pub pct_chg: f64,
    pub time: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IntradayBar {
    pub timestamp: String,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
    pub turnover: f64,
}

pub trait MarketProvider: Send + Sync {
    fn capabilities(&self) -> ProviderCapabilities;
    fn snapshot(&self, symbols: &[String]) -> Result<Vec<MarketQuote>>;
    fn bars_1d(&self, symbol: &str, start_day: &str, end_day: &str) -> Result<Vec<IntradayBar>>;
    fn bars_intraday(&self, symbol: &str, period: &str) -> Result<Vec<IntradayBar>>;
}
