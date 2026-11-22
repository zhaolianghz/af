use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionRange {
    pub start: String, // "09:30"
    pub end: String,   // "11:30"
    pub name: String,  // "上午连续竞价"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeeTemplate {
    pub commission_rate: f64,   // 佣金率，例如 0.0003 (万三)
    pub min_commission: f64,    // 最低佣金，例如 5.0 元
    pub stamp_duty_sell: f64,   // 卖出印花税率，例如 0.0005 (0.05%)
    pub transfer_fee_rate: f64, // 过户费率，例如 0.00001 (十万分之一)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketProfile {
    pub market_id: String,            // "CN_A" | "HK" | "US"
    pub name: String,                 // "中国 A 股市场"
    pub timezone: String,             // "Asia/Shanghai" | "America/New_York"
    pub currency: String,             // "CNY" | "HKD" | "USD"
    pub lot_size: u32,                // 100 (A股) | 1 (美股/部分港股)
    pub settlement_days: u8,          // 1 (T+1) | 0 (T+0)
    pub price_limit_pct: Option<f64>, // 主板 0.10, 双创 0.20, None (无限制)
    pub sessions: Vec<SessionRange>,  // 交易时段
    pub fee_template: FeeTemplate,    // 费率模板
    pub is_default: bool,
}

impl MarketProfile {
    pub fn cn_a() -> Self {
        Self {
            market_id: "CN_A".to_string(),
            name: "中国 A 股 (沪深)".to_string(),
            timezone: "Asia/Shanghai".to_string(),
            currency: "CNY".to_string(),
            lot_size: 100,
            settlement_days: 1,
            price_limit_pct: Some(0.10),
            sessions: vec![
                SessionRange {
                    start: "09:15".to_string(),
                    end: "09:25".to_string(),
                    name: "开盘集合竞价".to_string(),
                },
                SessionRange {
                    start: "09:30".to_string(),
                    end: "11:30".to_string(),
                    name: "早盘连续竞价".to_string(),
                },
                SessionRange {
                    start: "13:00".to_string(),
                    end: "14:57".to_string(),
                    name: "午盘连续竞价".to_string(),
                },
                SessionRange {
                    start: "14:57".to_string(),
                    end: "15:00".to_string(),
                    name: "收盘集合竞价".to_string(),
                },
            ],
            fee_template: FeeTemplate {
                commission_rate: 0.0003,
                min_commission: 5.0,
                stamp_duty_sell: 0.0005,
                transfer_fee_rate: 0.00001,
            },
            is_default: true,
        }
    }

    pub fn hk() -> Self {
        Self {
            market_id: "HK".to_string(),
            name: "香港证券交易所".to_string(),
            timezone: "Asia/Hong_Kong".to_string(),
            currency: "HKD".to_string(),
            lot_size: 1,
            settlement_days: 0,
            price_limit_pct: None,
            sessions: vec![
                SessionRange {
                    start: "09:30".to_string(),
                    end: "12:00".to_string(),
                    name: "早市".to_string(),
                },
                SessionRange {
                    start: "13:00".to_string(),
                    end: "16:00".to_string(),
                    name: "午市".to_string(),
                },
            ],
            fee_template: FeeTemplate {
                commission_rate: 0.0003,
                min_commission: 15.0,
                stamp_duty_sell: 0.001,
                transfer_fee_rate: 0.00002,
            },
            is_default: false,
        }
    }

    pub fn us() -> Self {
        Self {
            market_id: "US".to_string(),
            name: "美股 (NYSE/NASDAQ)".to_string(),
            timezone: "America/New_York".to_string(),
            currency: "USD".to_string(),
            lot_size: 1,
            settlement_days: 0,
            price_limit_pct: None,
            sessions: vec![SessionRange {
                start: "09:30".to_string(),
                end: "16:00".to_string(),
                name: "常规交易时段".to_string(),
            }],
            fee_template: FeeTemplate {
                commission_rate: 0.0001,
                min_commission: 1.0,
                stamp_duty_sell: 0.0,
                transfer_fee_rate: 0.000022,
            },
            is_default: false,
        }
    }

    pub fn default_profiles() -> Vec<Self> {
        vec![Self::cn_a(), Self::hk(), Self::us()]
    }
}
