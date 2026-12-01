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
    pub price: Option<f64>,
    pub change: Option<f64>,
    pub pct_chg: Option<f64>,
    pub currency: String,
    pub currency_symbol: String,
    pub session_desc: String,
    pub is_active: bool,
    pub is_crypto: bool,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub volume_desc: String,
    pub source: Option<String>,
    pub fetched_at: Option<String>,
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
    let now = chrono::Utc::now();
    [
        ("000001.SH", "上证指数", "CN_A", "CN_A", "CNY", "¥"),
        ("399001.SZ", "深证成指", "CN_A", "CN_A", "CNY", "¥"),
        ("399006.SZ", "创业板指", "CN_A", "CN_A", "CNY", "¥"),
        ("000688.SH", "科创50", "CN_A", "CN_A", "CNY", "¥"),
        ("HSI", "恒生指数", "HK", "HK", "HKD", "HK$"),
        ("HSTECH", "恒生科技", "HK", "HK", "HKD", "HK$"),
        ("IXIC", "纳斯达克", "US", "US", "USD", "$"),
        ("SPX", "标普500", "US", "US", "USD", "$"),
        ("DJI", "道琼斯", "US", "US", "USD", "$"),
        ("N225", "日经225 (日本)", "JP", "APAC", "JPY", "¥"),
        ("KOSPI", "韩国综合 (KOSPI)", "KR", "APAC", "KRW", "₩"),
        ("BTCUSDT", "BTC (比特币)", "CRYPTO", "CRYPTO", "USD", "$"),
        ("ETHUSDT", "ETH (以太坊)", "CRYPTO", "CRYPTO", "USD", "$"),
        ("SOLUSDT", "SOL (索拉纳)", "CRYPTO", "CRYPTO", "USD", "$"),
    ]
    .into_iter()
    .map(
        |(symbol, name, market, category, currency, currency_symbol)| {
            let (session, active) = get_market_status(market, now);
            MacroIndexQuote {
                symbol: symbol.into(),
                name: name.into(),
                market_id: market.into(),
                category: category.into(),
                currency: currency.into(),
                currency_symbol: currency_symbol.into(),
                session_desc: session.into(),
                is_active: active,
                is_crypto: market == "CRYPTO",
                price: None,
                change: None,
                pct_chg: None,
                high: None,
                low: None,
                volume_desc: String::new(),
                source: None,
                fetched_at: None,
            }
        },
    )
    .collect()
}

fn parse_tencent_macro_quotes(raw_text: &str) -> std::collections::HashMap<String, QuotePatch> {
    use std::collections::HashMap;
    let mut map = HashMap::new();
    for line in raw_text.lines() {
        let Some((lhs, rhs)) = line.split_once("=\"") else {
            continue;
        };
        let key = lhs.trim().trim_start_matches("v_");
        let sym = match key {
            "s_sh000001" => "000001.SH",
            "s_sz399001" => "399001.SZ",
            "s_sz399006" => "399006.SZ",
            "s_sh000688" => "000688.SH",
            "s_hkHSI" => "HSI",
            "s_hkHSTECH" => "HSTECH",
            "s_usIXIC" => "IXIC",
            "s_usINX" => "SPX",
            "s_usDJI" => "DJI",
            _ => continue,
        };
        let body = rhs.trim_end_matches(['"', ';', '\r', '\n']);
        let fields: Vec<&str> = body.split('~').collect();
        if fields.len() < 6 {
            continue;
        }
        let Some(price) = fields[3]
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.0)
        else {
            continue;
        };
        let vol_desc = if sym.ends_with(".SH") || sym.ends_with(".SZ") {
            fields
                .get(7)
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|v| *v > 0.0)
                .map(|wan| format!("{:.0}亿", wan / 10_000.0))
                .unwrap_or_default()
        } else {
            String::new()
        };
        map.insert(
            sym.to_string(),
            QuotePatch {
                source: "腾讯行情",
                price,
                change: fields[4].parse().ok(),
                pct: fields[5].parse().ok(),
                high: None,
                low: None,
                volume: Some(vol_desc),
            },
        );
    }
    map
}

struct QuotePatch {
    source: &'static str,
    price: f64,
    change: Option<f64>,
    pct: Option<f64>,
    high: Option<f64>,
    low: Option<f64>,
    volume: Option<String>,
}

fn apply_macro_patches(
    items: &mut [MacroIndexQuote],
    patches: &std::collections::HashMap<String, QuotePatch>,
) {
    let fetched_at = chrono::Utc::now().to_rfc3339();
    for item in items {
        if let Some(patch) = patches.get(&item.symbol) {
            item.price = Some(patch.price);
            item.change = patch.change.filter(|v| v.is_finite());
            item.pct_chg = patch.pct.filter(|v| v.is_finite());
            item.high = patch.high.filter(|v| v.is_finite() && *v > 0.0);
            item.low = patch.low.filter(|v| v.is_finite() && *v > 0.0);
            item.volume_desc = patch.volume.clone().unwrap_or_default();
            item.source = Some(patch.source.into());
            item.fetched_at = Some(fetched_at.clone());
        }
    }
}

pub fn fetch_live_macro_indices() -> Vec<MacroIndexQuote> {
    let mut items = generate_macro_indices();
    if cfg!(test) {
        return items;
    }

    use serde_json::Value;
    use std::collections::HashMap;
    use std::time::Duration;

    let patches: std::sync::Mutex<HashMap<String, QuotePatch>> =
        std::sync::Mutex::new(HashMap::new());

    std::thread::scope(|s| {
        s.spawn(|| {
            let Ok(resp) = ureq::get("https://qt.gtimg.cn/q=s_sh000001,s_sz399001,s_sz399006,s_sh000688,s_hkHSI,s_hkHSTECH,s_usIXIC,s_usINX,s_usDJI")
                .timeout(Duration::from_secs(3))
                .call()
            else {
                return;
            };
            let mut bytes = Vec::new();
            if std::io::Read::read_to_end(&mut resp.into_reader(), &mut bytes).is_ok() {
                let text = String::from_utf8_lossy(&bytes);
                let parsed = parse_tencent_macro_quotes(&text);
                if let Ok(mut guard) = patches.lock() {
                    guard.extend(parsed);
                }
            }
        });

        s.spawn(|| {
            let Ok(resp) = ureq::get("https://push2.eastmoney.com/api/qt/ulist.np/get")
                .query("fltt", "2")
                .query("fields", "f12,f2,f3,f4,f15,f16")
                .query("secids", "100.N225,100.KS11")
                .timeout(Duration::from_secs(3))
                .call()
            else {
                return;
            };
            let Ok(val) = resp.into_json::<Value>() else {
                return;
            };
            let Some(arr) = val["data"]["diff"].as_array() else {
                return;
            };
            if let Ok(mut guard) = patches.lock() {
                for row in arr {
                    let Some(code) = row["f12"].as_str() else {
                        continue;
                    };
                    let sym = match code {
                        "N225" => "N225",
                        "KS11" => "KOSPI",
                        _ => continue,
                    };
                    let price = row["f2"].as_f64().unwrap_or(0.0);
                    let pct = row["f3"].as_f64();
                    let change = row["f4"].as_f64();
                    let high = row["f15"].as_f64();
                    let low = row["f16"].as_f64();
                    if price.is_finite() && price > 0.0 {
                        guard.insert(
                            sym.to_string(),
                            QuotePatch {
                                source: "东方财富",
                                price,
                                change,
                                pct,
                                high,
                                low,
                                volume: None,
                            },
                        );
                    }
                }
            }
        });

        s.spawn(|| {
            let Ok(resp) = ureq::get("https://data-api.binance.vision/api/v3/ticker/24hr")
                .query("symbols", r#"["BTCUSDT","ETHUSDT","SOLUSDT"]"#)
                .timeout(Duration::from_secs(3))
                .call()
            else {
                return;
            };
            let Ok(arr) = resp.into_json::<Vec<Value>>() else {
                return;
            };
            let pf = |v: &Value| {
                v.as_str()
                    .and_then(|s| s.parse::<f64>().ok())
                    .or_else(|| v.as_f64())
            };
            if let Ok(mut guard) = patches.lock() {
                for row in arr {
                    let Some(sym) = row["symbol"].as_str() else {
                        continue;
                    };
                    let price = pf(&row["lastPrice"]).unwrap_or(0.0);
                    let change = pf(&row["priceChange"]);
                    let pct = pf(&row["priceChangePercent"]);
                    let high = pf(&row["highPrice"]);
                    let low = pf(&row["lowPrice"]);
                    let qv = pf(&row["quoteVolume"]).unwrap_or(0.0);
                    let vol_desc = if qv >= 100_000_000.0 {
                        Some(format!("{:.2}亿美元 (24h)", qv / 100_000_000.0))
                    } else if qv > 0.0 {
                        Some(format!("{:.0}万美元 (24h)", qv / 10_000.0))
                    } else {
                        None
                    };
                    if price.is_finite() && price > 0.0 {
                        guard.insert(
                            sym.to_string(),
                            QuotePatch {
                                source: "Binance",
                                price,
                                change,
                                pct,
                                high,
                                low,
                                volume: vol_desc,
                            },
                        );
                    }
                }
            }
        });
    });

    if let Ok(guard) = patches.into_inner() {
        apply_macro_patches(&mut items, &guard);
    }
    items
}

#[cfg(test)]
mod quote_tests {
    use super::*;

    #[test]
    fn offline_and_partial_refreshes_never_fill_missing_fields() {
        let mut catalog = fetch_live_macro_indices();
        assert!(catalog.len() >= 10);
        assert!(
            catalog
                .iter()
                .all(|q| q.price.is_none() && q.fetched_at.is_none())
        );
        let reply = "v_s_sh000001=\"1~index~000001~3222.18~2.18~~~\";\nv_s_sz399001=\"1~index~399001~NaN~1~1\";";
        apply_macro_patches(&mut catalog, &parse_tencent_macro_quotes(reply));
        let updated = catalog.iter().find(|q| q.symbol == "000001.SH").unwrap();
        assert_eq!(updated.price, Some(3222.18));
        assert_eq!(updated.source.as_deref(), Some("腾讯行情"));
        assert!(updated.fetched_at.is_some());
        assert_eq!(
            (updated.high, updated.low, updated.pct_chg),
            (None, None, None)
        );
        assert!(updated.volume_desc.is_empty());
        assert!(
            catalog
                .iter()
                .filter(|q| q.symbol != updated.symbol)
                .all(|q| q.price.is_none())
        );
    }
}
