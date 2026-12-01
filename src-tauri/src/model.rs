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
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Eastmoney,
    Tencent,
    TdxMcp,
    Hithink,
    HithinkMcp,
    Mcp,
    Http,
    Cli,
}

impl Kind {
    pub fn is_public(&self) -> bool {
        matches!(self, Self::Eastmoney | Self::Tencent)
    }
    pub fn is_mcp(&self) -> bool {
        matches!(self, Self::HithinkMcp | Self::TdxMcp | Self::Mcp)
    }
    pub fn is_hithink(&self) -> bool {
        matches!(self, Self::Hithink | Self::HithinkMcp)
    }
}

#[derive(Debug, Clone, Copy, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpAuth {
    #[default]
    XApiKey,
    Bearer,
}

impl McpAuth {
    fn is_default(&self) -> bool {
        *self == Self::XApiKey
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    pub kind: Kind,
    pub address: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mcp_profile: String,
    #[serde(default, skip_serializing_if = "McpAuth::is_default")]
    pub mcp_auth: McpAuth,
    pub symbols: Vec<String>,
    pub adjust: String,
    pub time: NaiveTime,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            // Default to public Tencent quotes covering all A-share stocks (empty symbols = full market).
            kind: Kind::Tencent,
            mcp_profile: String::new(),
            address: String::new(),
            mcp_auth: McpAuth::default(),
            symbols: Vec::new(),
            adjust: "none".into(),
            time: NaiveTime::from_hms_opt(16, 30, 0).unwrap(),
        }
    }
}

impl Config {
    pub fn mcp_url(&self) -> Option<&str> {
        if !self.mcp_profile.is_empty() {
            return None;
        }
        match self.kind {
            Kind::TdxMcp => Some("https://mcp.tdx.com.cn:3001/mcp"),
            Kind::HithinkMcp => Some("https://fuyao.aicubes.cn/mcp/a-share"),
            Kind::Mcp => Some(&self.address),
            _ => None,
        }
    }

    pub(crate) fn http_address(&self) -> Result<url::Url> {
        let url = url::Url::parse(&self.address).context("请输入完整的行情服务地址")?;
        ensure!(
            matches!(url.scheme(), "http" | "https")
                && url.has_host()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "请填写不带凭据、查询参数或片段的 HTTP 地址"
        );
        if self.kind == Kind::Mcp && url.scheme() == "http" {
            let local = match url.host() {
                Some(url::Host::Domain(host)) => host == "localhost",
                Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
                Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
                None => false,
            };
            ensure!(local, "远程 MCP 行情服务需要 HTTPS，本机回环地址支持 HTTP");
        }
        Ok(url)
    }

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
        ensure!(
            !self.symbols.is_empty() || self.kind.is_public() || self.kind.is_mcp(),
            "请填写股票池"
        );
        self.address = self.address.trim().to_owned();
        self.mcp_profile = self.mcp_profile.trim().to_owned();
        if !self.kind.is_mcp() {
            self.mcp_profile.clear();
        }
        if self.kind != Kind::Mcp || !self.mcp_profile.is_empty() {
            self.mcp_auth = McpAuth::XApiKey;
        }
        match self.kind {
            Kind::Http => {
                self.http_address()?;
            }
            Kind::Mcp if !self.mcp_profile.is_empty() => self.address.clear(),
            Kind::Mcp => self.address = self.http_address()?.into(),
            Kind::Cli => ensure!(
                std::path::Path::new(&self.address).is_absolute()
                    && std::path::Path::new(&self.address).is_file(),
                "请输入行情适配器可执行文件的绝对路径"
            ),
            Kind::Eastmoney | Kind::Tencent | Kind::Hithink | Kind::HithinkMcp | Kind::TdxMcp => {
                self.address.clear()
            }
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
        if !self.mcp_profile.is_empty() {
            return serde_json::to_string(&(
                &self.kind,
                "mcp-profile",
                &self.mcp_profile,
                &self.adjust,
            ))
            .unwrap();
        }
        if self.kind == Kind::Mcp && self.mcp_auth == McpAuth::Bearer {
            return serde_json::to_string(&(
                &self.kind,
                &self.address,
                &self.adjust,
                self.mcp_auth,
            ))
            .unwrap();
        }
        // Keep the existing SQLite keys for all sources that used the default auth mode.
        serde_json::to_string(&(&self.kind, &self.address, &self.adjust)).unwrap()
    }
    pub fn scope(&self) -> String {
        serde_json::to_string(&(STRATEGY, self.source_id(), &self.symbols)).unwrap()
    }
}

pub fn window(days: &[Date], now: DateTime<Utc>, time: NaiveTime) -> Result<Vec<Date>> {
    recent_sessions(days, now, time, LOOKBACK + 1)
}

pub fn recent_sessions(
    days: &[Date],
    now: DateTime<Utc>,
    time: NaiveTime,
    limit: usize,
) -> Result<Vec<Date>> {
    ensure!(limit > LOOKBACK, "至少需要 {} 个交易日", LOOKBACK + 1);
    let local = now.with_timezone(&shanghai());
    let eligible: BTreeSet<_> = days
        .iter()
        .copied()
        .filter(|d| *d < local.date_naive() || (*d == local.date_naive() && local.time() >= time))
        .collect();
    ensure!(
        eligible.len() > LOOKBACK,
        "交易日历不足，至少需要 {} 个已到期交易日",
        LOOKBACK + 1
    );
    let mut selected: Vec<_> = eligible.into_iter().rev().take(limit).collect();
    selected.reverse();
    Ok(selected)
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

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BreakoutRules {
    pub n: usize,
    pub m: usize,
    pub k: f64,
}

impl Default for BreakoutRules {
    fn default() -> Self {
        Self {
            n: LOOKBACK,
            m: 5,
            k: 2.0,
        }
    }
}

impl BreakoutRules {
    pub fn validate(self) -> Result<Self> {
        ensure!((1..=120).contains(&self.n), "前高窗口 N 应为 1–120 的整数");
        ensure!((1..=120).contains(&self.m), "均量窗口 M 应为 1–120 的整数");
        ensure!(
            (0.1..=20.0).contains(&self.k),
            "放量倍数 K 应在 0.1–20 之间"
        );
        Ok(self)
    }

    pub fn lookback(self) -> usize {
        self.n.max(self.m)
    }

    /// Both windows end at the previous trading day. Callers supply complete bars
    /// for at least lookback() days, with the target bar passed separately.
    pub fn evaluate(self, symbol: &str, history: &[Bar], today: Bar) -> Pick {
        let price_window = &history[history.len() - self.n..];
        let volume_window = &history[history.len() - self.m..];
        let sum: f64 = volume_window.iter().map(|bar| bar.volume).sum();
        let average_volume = if sum.is_finite() {
            sum / self.m as f64
        } else {
            // Finite individual volumes can overflow when added before division.
            let largest = volume_window
                .iter()
                .map(|bar| bar.volume)
                .fold(0.0, f64::max);
            let fraction: f64 = volume_window.iter().map(|bar| bar.volume / largest).sum();
            largest * (fraction / self.m as f64)
        };
        Pick {
            symbol: symbol.to_owned(),
            close: today.close,
            previous_high: price_window.iter().map(|bar| bar.high).fold(0.0, f64::max),
            volume: today.volume,
            average_volume,
        }
    }
}

impl Pick {
    #[cfg(test)]
    pub fn qualifies(&self) -> bool {
        self.qualifies_at(BreakoutRules::default().k)
    }

    pub fn price_pass(&self) -> bool {
        self.close > self.previous_high
    }

    pub fn volume_pass(&self, k: f64) -> bool {
        self.average_volume > 0.0 && self.volume >= k * self.average_volume
    }

    pub fn qualifies_at(&self, k: f64) -> bool {
        self.price_pass() && self.volume_pass(k)
    }
}

#[cfg(test)]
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
                    .copied()
                    .with_context(|| format!("等待行情：{symbol} 缺少 {date} 日线"))
            })
            .collect::<Result<_>>()?;
        assessments.push(BreakoutRules::default().evaluate(
            symbol,
            &rows[..LOOKBACK],
            rows[LOOKBACK],
        ));
    }
    Ok(assessments)
}
