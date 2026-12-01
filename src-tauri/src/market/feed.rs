use chrono::{DateTime, Datelike, NaiveTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TradingSession {
    PreMarket,   // 09:15 - 09:25
    CallAuction, // 09:25 - 09:30
    Morning,     // 09:30 - 11:30
    Lunch,       // 11:30 - 13:00
    Afternoon,   // 13:00 - 15:00
    PostMarket,  // 15:00 - 15:30
    Closed,      // 周末、节假日或非交易时段
}

impl TradingSession {
    pub fn is_active(&self) -> bool {
        matches!(
            self,
            Self::PreMarket | Self::CallAuction | Self::Morning | Self::Afternoon
        )
    }

    pub fn description(&self) -> &'static str {
        match self {
            Self::PreMarket => "盘前集合竞价 (09:15-09:25)",
            Self::CallAuction => "开盘撮合阶段 (09:25-09:30)",
            Self::Morning => "早盘连续竞价 (09:30-11:30)",
            Self::Lunch => "午间休市 (11:30-13:00)",
            Self::Afternoon => "午后连续竞价 (13:00-15:00)",
            Self::PostMarket => "盘后固定价格/清算 (15:00-15:30)",
            Self::Closed => "已收盘",
        }
    }
}

pub fn current_session(now: DateTime<Utc>) -> TradingSession {
    let shanghai = chrono::FixedOffset::east_opt(8 * 3600).unwrap();
    let local = now.with_timezone(&shanghai);
    let weekday = local.weekday();
    if weekday == chrono::Weekday::Sat || weekday == chrono::Weekday::Sun {
        return TradingSession::Closed;
    }

    let time = local.time();
    let t = |h, m| NaiveTime::from_hms_opt(h, m, 0).unwrap();

    if time >= t(9, 15) && time < t(9, 25) {
        TradingSession::PreMarket
    } else if time >= t(9, 25) && time < t(9, 30) {
        TradingSession::CallAuction
    } else if time >= t(9, 30) && time < t(11, 30) {
        TradingSession::Morning
    } else if time >= t(11, 30) && time < t(13, 0) {
        TradingSession::Lunch
    } else if time >= t(13, 0) && time < t(15, 0) {
        TradingSession::Afternoon
    } else if time >= t(15, 0) && time < t(15, 30) {
        TradingSession::PostMarket
    } else {
        TradingSession::Closed
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SubscriptionTier {
    ActiveChart,     // 活跃图表标的 (3s)
    PositionsAlerts, // 持仓与开启预警 (10s)
    Watchlist,       // 普通自选列表 (30s)
}

impl SubscriptionTier {
    pub fn interval_secs(&self) -> u64 {
        match self {
            Self::ActiveChart => 3,
            Self::PositionsAlerts => 10,
            Self::Watchlist => 30,
        }
    }

    pub fn priority_rank(&self) -> u8 {
        match self {
            Self::ActiveChart => 3,
            Self::PositionsAlerts => 2,
            Self::Watchlist => 1,
        }
    }
}

pub struct SubscriptionManager {
    subscriptions: HashMap<String, SubscriptionTier>,
    last_poll_timestamps: HashMap<String, i64>,
}

impl Default for SubscriptionManager {
    fn default() -> Self {
        Self::new()
    }
}

impl SubscriptionManager {
    pub fn new() -> Self {
        Self {
            subscriptions: HashMap::new(),
            last_poll_timestamps: HashMap::new(),
        }
    }

    pub fn set_active_chart(&mut self, symbol: Option<&str>) {
        // Demote previous active chart to watchlist tier
        for tier in self.subscriptions.values_mut() {
            if *tier == SubscriptionTier::ActiveChart {
                *tier = SubscriptionTier::Watchlist;
            }
        }
        if let Some(sym) = symbol {
            self.subscriptions
                .insert(sym.to_string(), SubscriptionTier::ActiveChart);
        }
    }

    pub fn subscribe(&mut self, symbol: &str, tier: SubscriptionTier) {
        self.subscriptions.insert(symbol.to_string(), tier);
    }

    /// Upgrade a subscription to at least `tier` without downgrading higher-priority tiers.
    pub fn ensure_minimum_tier(&mut self, symbol: &str, tier: SubscriptionTier) {
        let should_update = self
            .subscriptions
            .get(symbol)
            .is_none_or(|cur| tier.priority_rank() > cur.priority_rank());
        if should_update {
            self.subscriptions.insert(symbol.to_string(), tier);
        }
    }

    pub fn active_chart_symbol(&self) -> Option<String> {
        self.subscriptions
            .iter()
            .find_map(|(sym, tier)| (*tier == SubscriptionTier::ActiveChart).then(|| sym.clone()))
    }

    pub fn unsubscribe(&mut self, symbol: &str) {
        self.subscriptions.remove(symbol);
        self.last_poll_timestamps.remove(symbol);
    }

    pub fn get_due_symbols(&mut self, now_sec: i64) -> Vec<String> {
        let mut due = Vec::new();
        for (symbol, tier) in &self.subscriptions {
            let interval = tier.interval_secs() as i64;
            let last = self.last_poll_timestamps.get(symbol).copied().unwrap_or(0);
            if now_sec - last >= interval {
                due.push(symbol.clone());
            }
        }
        for sym in &due {
            self.last_poll_timestamps.insert(sym.clone(), now_sec);
        }
        due
    }
}
