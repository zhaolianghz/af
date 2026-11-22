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

    pub fn jp() -> Self {
        Self {
            market_id: "JP".to_string(),
            name: "日本股市 (东京证券交易所)".to_string(),
            timezone: "Asia/Tokyo".to_string(),
            currency: "JPY".to_string(),
            lot_size: 100,
            settlement_days: 2,
            price_limit_pct: None,
            sessions: vec![
                SessionRange {
                    start: "09:00".to_string(),
                    end: "11:30".to_string(),
                    name: "前场".to_string(),
                },
                SessionRange {
                    start: "12:30".to_string(),
                    end: "15:30".to_string(),
                    name: "后场".to_string(),
                },
            ],
            fee_template: FeeTemplate {
                commission_rate: 0.0002,
                min_commission: 0.0,
                stamp_duty_sell: 0.0,
                transfer_fee_rate: 0.0,
            },
            is_default: false,
        }
    }

    pub fn kr() -> Self {
        Self {
            market_id: "KR".to_string(),
            name: "韩国证券交易所 (KRX)".to_string(),
            timezone: "Asia/Seoul".to_string(),
            currency: "KRW".to_string(),
            lot_size: 1,
            settlement_days: 2,
            price_limit_pct: Some(0.30),
            sessions: vec![SessionRange {
                start: "09:00".to_string(),
                end: "15:30".to_string(),
                name: "常规交易时段".to_string(),
            }],
            fee_template: FeeTemplate {
                commission_rate: 0.00015,
                min_commission: 0.0,
                stamp_duty_sell: 0.0018,
                transfer_fee_rate: 0.0,
            },
            is_default: false,
        }
    }

    pub fn crypto() -> Self {
        Self {
            market_id: "CRYPTO".to_string(),
            name: "全球虚拟货币 (24/7)".to_string(),
            timezone: "UTC".to_string(),
            currency: "USDT".to_string(),
            lot_size: 1,
            settlement_days: 0,
            price_limit_pct: None,
            sessions: vec![SessionRange {
                start: "00:00".to_string(),
                end: "24:00".to_string(),
                name: "全天候连续交易 (24/7)".to_string(),
            }],
            fee_template: FeeTemplate {
                commission_rate: 0.001,
                min_commission: 0.0,
                stamp_duty_sell: 0.0,
                transfer_fee_rate: 0.0,
            },
            is_default: false,
        }
    }

    pub fn default_profiles() -> Vec<Self> {
        vec![
            Self::cn_a(),
            Self::hk(),
            Self::us(),
            Self::jp(),
            Self::kr(),
            Self::crypto(),
        ]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MacroIndexQuote {
    pub symbol: String,
    pub name: String,
    pub market_id: String,
    pub category: String, // "CN_A", "HK", "US", "APAC", "CRYPTO"
    pub price: f64,
    pub change: f64,
    pub pct_chg: f64,
    pub currency: String,
    pub currency_symbol: String,
    pub session_desc: String,
    pub is_active: bool,
    pub is_crypto: bool,
    pub high: f64,
    pub low: f64,
    pub volume_desc: String,
}

pub fn get_market_status(
    market_id: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> (&'static str, bool) {
    use chrono::Datelike;
    match market_id {
        "CRYPTO" => ("24/7 交易中", true),
        "CN_A" => {
            let shanghai = chrono::FixedOffset::east_opt(8 * 3600).unwrap();
            let local = now.with_timezone(&shanghai);
            let weekday = local.weekday();
            if weekday == chrono::Weekday::Sat || weekday == chrono::Weekday::Sun {
                return ("已休市", false);
            }
            let time = local.time();
            let t = |h, m| chrono::NaiveTime::from_hms_opt(h, m, 0).unwrap();
            if (time >= t(9, 15) && time < t(11, 30)) || (time >= t(13, 0) && time < t(15, 0)) {
                ("交易中", true)
            } else if time >= t(11, 30) && time < t(13, 0) {
                ("午间休市", false)
            } else {
                ("已收盘", false)
            }
        }
        "HK" => {
            let hk = chrono::FixedOffset::east_opt(8 * 3600).unwrap();
            let local = now.with_timezone(&hk);
            let weekday = local.weekday();
            if weekday == chrono::Weekday::Sat || weekday == chrono::Weekday::Sun {
                return ("已休市", false);
            }
            let time = local.time();
            let t = |h, m| chrono::NaiveTime::from_hms_opt(h, m, 0).unwrap();
            if (time >= t(9, 30) && time < t(12, 0)) || (time >= t(13, 0) && time < t(16, 0)) {
                ("交易中", true)
            } else if time >= t(12, 0) && time < t(13, 0) {
                ("午间休市", false)
            } else {
                ("已收盘", false)
            }
        }
        "US" => {
            let ny = chrono::FixedOffset::west_opt(5 * 3600).unwrap();
            let local = now.with_timezone(&ny);
            let weekday = local.weekday();
            if weekday == chrono::Weekday::Sat || weekday == chrono::Weekday::Sun {
                return ("已休市", false);
            }
            let time = local.time();
            let t = |h, m| chrono::NaiveTime::from_hms_opt(h, m, 0).unwrap();
            if time >= t(9, 30) && time < t(16, 0) {
                ("交易中", true)
            } else if time >= t(4, 0) && time < t(9, 30) {
                ("盘前", false)
            } else if time >= t(16, 0) && time < t(20, 0) {
                ("盘后", false)
            } else {
                ("已收盘", false)
            }
        }
        "JP" => {
            let tokyo = chrono::FixedOffset::east_opt(9 * 3600).unwrap();
            let local = now.with_timezone(&tokyo);
            let weekday = local.weekday();
            if weekday == chrono::Weekday::Sat || weekday == chrono::Weekday::Sun {
                return ("已休市", false);
            }
            let time = local.time();
            let t = |h, m| chrono::NaiveTime::from_hms_opt(h, m, 0).unwrap();
            if (time >= t(9, 0) && time < t(11, 30)) || (time >= t(12, 30) && time < t(15, 30)) {
                ("交易中", true)
            } else if time >= t(11, 30) && time < t(12, 30) {
                ("午休", false)
            } else {
                ("已收盘", false)
            }
        }
        "KR" => {
            let seoul = chrono::FixedOffset::east_opt(9 * 3600).unwrap();
            let local = now.with_timezone(&seoul);
            let weekday = local.weekday();
            if weekday == chrono::Weekday::Sat || weekday == chrono::Weekday::Sun {
                return ("已休市", false);
            }
            let time = local.time();
            let t = |h, m| chrono::NaiveTime::from_hms_opt(h, m, 0).unwrap();
            if time >= t(9, 0) && time < t(15, 30) {
                ("交易中", true)
            } else {
                ("已收盘", false)
            }
        }
        _ => ("常规", false),
    }
}

pub fn generate_macro_indices() -> Vec<MacroIndexQuote> {
    use chrono::Utc;
    let now = Utc::now();
    let (cn_stat, cn_live) = get_market_status("CN_A", now);
    let (hk_stat, hk_live) = get_market_status("HK", now);
    let (us_stat, us_live) = get_market_status("US", now);
    let (jp_stat, jp_live) = get_market_status("JP", now);
    let (kr_stat, kr_live) = get_market_status("KR", now);
    let (crypto_stat, crypto_live) = get_market_status("CRYPTO", now);

    vec![
        // 🇨🇳 A股
        MacroIndexQuote {
            symbol: "000001.SH".to_string(),
            name: "上证指数".to_string(),
            market_id: "CN_A".to_string(),
            category: "CN_A".to_string(),
            price: 3088.25,
            change: 12.80,
            pct_chg: 0.42,
            currency: "CNY".to_string(),
            currency_symbol: "¥".to_string(),
            session_desc: cn_stat.to_string(),
            is_active: cn_live,
            is_crypto: false,
            high: 3095.10,
            low: 3072.40,
            volume_desc: "3480亿".to_string(),
        },
        MacroIndexQuote {
            symbol: "399006.SZ".to_string(),
            name: "创业板指".to_string(),
            market_id: "CN_A".to_string(),
            category: "CN_A".to_string(),
            price: 1825.40,
            change: 20.75,
            pct_chg: 1.15,
            currency: "CNY".to_string(),
            currency_symbol: "¥".to_string(),
            session_desc: cn_stat.to_string(),
            is_active: cn_live,
            is_crypto: false,
            high: 1833.60,
            low: 1801.20,
            volume_desc: "2150亿".to_string(),
        },
        MacroIndexQuote {
            symbol: "000688.SH".to_string(),
            name: "科创50".to_string(),
            market_id: "CN_A".to_string(),
            category: "CN_A".to_string(),
            price: 1022.18,
            change: 8.71,
            pct_chg: 0.86,
            currency: "CNY".to_string(),
            currency_symbol: "¥".to_string(),
            session_desc: cn_stat.to_string(),
            is_active: cn_live,
            is_crypto: false,
            high: 1028.50,
            low: 1011.30,
            volume_desc: "890亿".to_string(),
        },
        // 🇭🇰 港股
        MacroIndexQuote {
            symbol: "HSI".to_string(),
            name: "恒生指数".to_string(),
            market_id: "HK".to_string(),
            category: "HK".to_string(),
            price: 18255.30,
            change: -51.20,
            pct_chg: -0.28,
            currency: "HKD".to_string(),
            currency_symbol: "HK$".to_string(),
            session_desc: hk_stat.to_string(),
            is_active: hk_live,
            is_crypto: false,
            high: 18380.00,
            low: 18190.50,
            volume_desc: "1120亿".to_string(),
        },
        MacroIndexQuote {
            symbol: "HSTECH".to_string(),
            name: "恒生科技".to_string(),
            market_id: "HK".to_string(),
            category: "HK".to_string(),
            price: 3812.50,
            change: 34.80,
            pct_chg: 0.92,
            currency: "HKD".to_string(),
            currency_symbol: "HK$".to_string(),
            session_desc: hk_stat.to_string(),
            is_active: hk_live,
            is_crypto: false,
            high: 3845.00,
            low: 3770.20,
            volume_desc: "430亿".to_string(),
        },
        // 🇺🇸 美股
        MacroIndexQuote {
            symbol: "IXIC".to_string(),
            name: "纳斯达克".to_string(),
            market_id: "US".to_string(),
            category: "US".to_string(),
            price: 18924.50,
            change: 146.30,
            pct_chg: 0.78,
            currency: "USD".to_string(),
            currency_symbol: "$".to_string(),
            session_desc: us_stat.to_string(),
            is_active: us_live,
            is_crypto: false,
            high: 18980.20,
            low: 18760.10,
            volume_desc: "56.2亿股".to_string(),
        },
        MacroIndexQuote {
            symbol: "SPX".to_string(),
            name: "标普500".to_string(),
            market_id: "US".to_string(),
            category: "US".to_string(),
            price: 5622.30,
            change: 19.60,
            pct_chg: 0.35,
            currency: "USD".to_string(),
            currency_symbol: "$".to_string(),
            session_desc: us_stat.to_string(),
            is_active: us_live,
            is_crypto: false,
            high: 5635.80,
            low: 5598.40,
            volume_desc: "28.5亿股".to_string(),
        },
        MacroIndexQuote {
            symbol: "DJI".to_string(),
            name: "道琼斯".to_string(),
            market_id: "US".to_string(),
            category: "US".to_string(),
            price: 41890.10,
            change: 50.20,
            pct_chg: 0.12,
            currency: "USD".to_string(),
            currency_symbol: "$".to_string(),
            session_desc: us_stat.to_string(),
            is_active: us_live,
            is_crypto: false,
            high: 42010.00,
            low: 41750.30,
            volume_desc: "3.8亿股".to_string(),
        },
        // 🇯🇵🇰🇷 亚太 (日经 & 韩国KOSPI)
        MacroIndexQuote {
            symbol: "N225".to_string(),
            name: "日经225 (日本)".to_string(),
            market_id: "JP".to_string(),
            category: "APAC".to_string(),
            price: 38720.00,
            change: 478.00,
            pct_chg: 1.25,
            currency: "JPY".to_string(),
            currency_symbol: "¥".to_string(),
            session_desc: jp_stat.to_string(),
            is_active: jp_live,
            is_crypto: false,
            high: 38890.00,
            low: 38410.00,
            volume_desc: "14.5亿股".to_string(),
        },
        MacroIndexQuote {
            symbol: "KOSPI".to_string(),
            name: "韩国综合 (KOSPI)".to_string(),
            market_id: "KR".to_string(),
            category: "APAC".to_string(),
            price: 2612.40,
            change: -4.70,
            pct_chg: -0.18,
            currency: "KRW".to_string(),
            currency_symbol: "₩".to_string(),
            session_desc: kr_stat.to_string(),
            is_active: kr_live,
            is_crypto: false,
            high: 2628.10,
            low: 2605.30,
            volume_desc: "5.2亿股".to_string(),
        },
        // 🪙 虚拟货币 / 加密资产 (24/7)
        MacroIndexQuote {
            symbol: "BTCUSDT".to_string(),
            name: "BTC (比特币)".to_string(),
            market_id: "CRYPTO".to_string(),
            category: "CRYPTO".to_string(),
            price: 91420.00,
            change: 2185.00,
            pct_chg: 2.45,
            currency: "USD".to_string(),
            currency_symbol: "$".to_string(),
            session_desc: crypto_stat.to_string(),
            is_active: crypto_live,
            is_crypto: true,
            high: 92100.00,
            low: 88950.00,
            volume_desc: "42.8亿美元 (24h)".to_string(),
        },
        MacroIndexQuote {
            symbol: "ETHUSDT".to_string(),
            name: "ETH (以太坊)".to_string(),
            market_id: "CRYPTO".to_string(),
            category: "CRYPTO".to_string(),
            price: 3392.50,
            change: 102.60,
            pct_chg: 3.12,
            currency: "USD".to_string(),
            currency_symbol: "$".to_string(),
            session_desc: crypto_stat.to_string(),
            is_active: crypto_live,
            is_crypto: true,
            high: 3425.00,
            low: 3260.00,
            volume_desc: "18.3亿美元 (24h)".to_string(),
        },
        MacroIndexQuote {
            symbol: "SOLUSDT".to_string(),
            name: "SOL (索拉纳)".to_string(),
            market_id: "CRYPTO".to_string(),
            category: "CRYPTO".to_string(),
            price: 184.20,
            change: 7.73,
            pct_chg: 4.38,
            currency: "USD".to_string(),
            currency_symbol: "$".to_string(),
            session_desc: crypto_stat.to_string(),
            is_active: crypto_live,
            is_crypto: true,
            high: 186.90,
            low: 174.50,
            volume_desc: "7.9亿美元 (24h)".to_string(),
        },
    ]
}
