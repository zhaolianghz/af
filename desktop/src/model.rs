use anyhow::{Context, Result, ensure};
use chrono::{DateTime, FixedOffset, NaiveDate, NaiveTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub type Date = NaiveDate;
pub type Series = BTreeMap<String, BTreeMap<Date, Bar>>;
pub const LOOKBACK: usize = 20;
pub const STRATEGY: &str = "breakout20-volume5-v1";

pub fn shanghai() -> FixedOffset {
    FixedOffset::east_opt(8 * 3600).unwrap()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Hithink,
    Http,
    Cli,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub kind: Kind,
    pub address: String,
    pub symbols: Vec<String>,
    pub adjust: String,
    pub time: NaiveTime,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            kind: Kind::Hithink,
            address: String::new(),
            symbols: vec!["000001.SZ".into(), "600519.SH".into()],
            adjust: "none".into(),
            time: NaiveTime::from_hms_opt(16, 30, 0).unwrap(),
        }
    }
}

impl Config {
    pub fn normalize(&mut self) -> Result<()> {
        for symbol in &mut self.symbols {
            *symbol = symbol.trim().to_ascii_uppercase();
            let (code, exchange) = symbol
                .split_once('.')
                .context("股票代码应带交易所后缀，如 600519.SH")?;
            ensure!(
                code.len() == 6
                    && code.bytes().all(|v| v.is_ascii_digit())
                    && matches!(exchange, "SH" | "SZ" | "BJ"),
                "无效股票代码 {symbol}"
            );
        }
        self.symbols.sort();
        self.symbols.dedup();
        ensure!(!self.symbols.is_empty(), "请填写股票池");
        self.address = self.address.trim().to_owned();
        match self.kind {
            Kind::Http => {
                let url = url::Url::parse(&self.address)?;
                ensure!(
                    matches!(url.scheme(), "https" | "http")
                        && url.has_host()
                        && url.username().is_empty()
                        && url.password().is_none()
                        && url.query().is_none()
                        && url.fragment().is_none(),
                    "请填写不带凭据、查询参数或片段的 HTTP 地址"
                );
            }
            Kind::Cli => ensure!(
                std::path::Path::new(&self.address).is_absolute()
                    && std::path::Path::new(&self.address).is_file(),
                "请输入行情适配器可执行文件的绝对路径"
            ),
            Kind::Hithink => self.address.clear(),
        }
        ensure!(
            matches!(self.adjust.as_str(), "none" | "forward" | "backward"),
            "无效复权方式"
        );
        ensure!(
            self.time >= NaiveTime::from_hms_opt(15, 0, 0).unwrap(),
            "盘后筛选时间应在 15:00 或以后"
        );
        Ok(())
    }
    pub fn source_id(&self) -> String {
        serde_json::to_string(&(&self.kind, &self.address, &self.adjust)).unwrap()
    }
    pub fn scope(&self) -> String {
        serde_json::to_string(&(STRATEGY, self.source_id(), &self.symbols)).unwrap()
    }
}

pub fn window(days: &[Date], now: DateTime<Utc>, time: NaiveTime) -> Result<Vec<Date>> {
    let local = now.with_timezone(&shanghai());
    let eligible: BTreeSet<_> = days
        .iter()
        .copied()
        .filter(|d| *d < local.date_naive() || (*d == local.date_naive() && local.time() >= time))
        .collect();
    ensure!(
        eligible.len() > LOOKBACK,
        "交易日历不足，至少需要 21 个已到期交易日"
    );
    Ok(eligible
        .into_iter()
        .rev()
        .take(LOOKBACK + 1)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect())
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Bar {
    pub high: f64,
    pub close: f64,
    pub volume: f64,
}
impl Bar {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.high.is_finite()
                && self.close.is_finite()
                && self.volume.is_finite()
                && self.close > 0.0
                && self.high >= self.close
                && self.volume >= 0.0,
            "日线价格或成交量无效"
        );
        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Pick {
    pub symbol: String,
    pub close: f64,
    pub previous_high: f64,
    pub volume: f64,
    pub average_volume: f64,
}

impl Pick {
    pub fn qualifies(&self) -> bool {
        self.close > self.previous_high
            && self.average_volume > 0.0
            && self.volume >= 2.0 * self.average_volume
    }
}

pub fn assess(
    cfg: &Config,
    days: &[Date],
    series: &Series,
    suspended: &BTreeSet<String>,
) -> Result<Vec<Pick>> {
    ensure!(days.len() == LOOKBACK + 1, "日线窗口长度错误");
    let mut assessments = Vec::new();
    for symbol in &cfg.symbols {
        if suspended.contains(symbol) {
            continue;
        }
        let rows: Vec<_> = days
            .iter()
            .map(|date| {
                series
                    .get(symbol)
                    .and_then(|rows| rows.get(date))
                    .with_context(|| format!("等待行情：{symbol} 缺少 {date} 日线"))
            })
            .collect::<Result<_>>()?;
        let today = rows[LOOKBACK];
        let previous_high = rows[..LOOKBACK].iter().map(|b| b.high).fold(0.0, f64::max);
        let average_volume = rows[LOOKBACK - 5..LOOKBACK]
            .iter()
            .map(|b| b.volume)
            .sum::<f64>()
            / 5.0;
        assessments.push(Pick {
            symbol: symbol.clone(),
            close: today.close,
            previous_high,
            volume: today.volume,
            average_volume,
        });
    }
    Ok(assessments)
}
