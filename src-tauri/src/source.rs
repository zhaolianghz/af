use crate::model::{Bar, Config, Date, Kind, McpAuth, Series, shanghai};
use anyhow::{Context, Result, anyhow, bail, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

mod hithink_mcp;
mod public_history;
mod public_quotes;
pub(crate) use public_quotes::symbol as stock_symbol;
mod tdx_mcp;

const BASE: &str = "https://fuyao.aicubes.cn";
const SERVICE: &str = "AF Selector · Market Data";
const LIMIT: u64 = 16 * 1024 * 1024;

fn account(c: &Config) -> Cow<'_, str> {
    match c.kind {
        Kind::Hithink | Kind::HithinkMcp => Cow::Borrowed("hithink"),
        Kind::Mcp => {
            let mode = match c.mcp_auth {
                McpAuth::XApiKey => "x_api_key",
                McpAuth::Bearer => "bearer",
            };
            Cow::Owned(format!("mcp:{mode}:{}", c.address))
        }
        Kind::Http | Kind::Cli => Cow::Borrowed(&c.address),
        Kind::Eastmoney | Kind::Tencent | Kind::TdxMcp => Cow::Borrowed("public"),
    }
}
pub fn store_key(c: &Config, key: &str) -> Result<()> {
    if !key.is_empty()
        && c.mcp_profile.is_empty()
        && matches!(
            c.kind,
            Kind::Hithink | Kind::HithinkMcp | Kind::Mcp | Kind::Http
        )
    {
        #[cfg(target_os = "macos")]
        security_framework::passwords::set_generic_password(SERVICE, &account(c), key.as_bytes())
            .context("无法保存行情密钥到 macOS 钥匙串")?;
        #[cfg(not(target_os = "macos"))]
        bail!("当前系统未启用 macOS 钥匙串，请改用环境变量 HITHINK_FINANCE_API_KEY 配置密钥");
    }
    Ok(())
}
fn key(c: &Config) -> Result<Option<String>> {
    #[cfg(target_os = "macos")]
    {
        match security_framework::passwords::get_generic_password(SERVICE, &account(c)) {
            Ok(bytes) => Ok(Some(String::from_utf8(bytes)?)),
            Err(e) if e.code() == -25300 && c.kind.is_hithink() => {
                Ok(std::env::var("HITHINK_FINANCE_API_KEY")
                    .ok()
                    .filter(|k| !k.trim().is_empty()))
            }
            Err(e) if e.code() == -25300 => Ok(None),
            Err(e) => Err(e).context("无法读取行情密钥"),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        if !c.kind.is_hithink() {
            return Ok(None);
        }
        Ok(std::env::var("HITHINK_FINANCE_API_KEY")
            .ok()
            .filter(|k| !k.trim().is_empty()))
    }
}
fn read_json<T: DeserializeOwned>(r: impl Read) -> Result<T> {
    let mut buf = Vec::new();
    r.take(LIMIT + 1).read_to_end(&mut buf)?;
    ensure!(buf.len() as u64 <= LIMIT, "行情响应超过 16 MiB");
    serde_json::from_slice(&buf).context("行情源返回的 JSON 不符合协议")
}

fn cli(path: &str, request: &Value) -> Result<Value> {
    let mut input = tempfile::tempfile()?;
    serde_json::to_writer(&mut input, request)?;
    input.flush()?;
    input.rewind()?;
    let mut output = tempfile::tempfile()?;
    let mut child = Command::new(path)
        .stdin(input)
        .stdout(output.try_clone()?)
        .stderr(Stdio::null())
        .spawn()
        .context("无法启动行情适配器")?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "行情适配器退出，状态 {status}");
            output.rewind()?;
            return read_json(output);
        }
        if start.elapsed() > Duration::from_secs(45) || output.metadata()?.len() > LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            bail!("行情适配器超时或输出过大");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[derive(Deserialize)]
struct Envelope<T> {
    code: i64,
    data: Option<T>,
}
#[derive(Deserialize)]
struct Items<T> {
    item: Vec<T>,
}
#[derive(Deserialize)]
struct TradingDay {
    date: String,
}
#[derive(Deserialize)]
struct Batch {
    interval: String,
    adjust: String,
    item: Vec<Group>,
}
#[derive(Deserialize)]
struct Group {
    thscode: String,
    item: Vec<ThsBar>,
}
#[derive(Deserialize)]
struct ThsBar {
    date_ms: i64,
    high_price: f64,
    close_price: f64,
    volume: f64,
}

#[derive(Default)]
pub struct MarketData {
    pub series: Series,
    pub suspended: BTreeSet<String>,
    pub mcp_rows: BTreeMap<String, BTreeMap<Date, Value>>,
    pub mcp_history_tool: Option<&'static str>,
}

pub struct Source<'a> {
    cfg: &'a Config,
    agent: ureq::Agent,
    key: Option<String>,
    base: &'a str,
    profile: Option<Value>,
    dir: Option<PathBuf>,
}

pub fn official_public_catalog() -> Result<Value> {
    let cfg = Config {
        kind: Kind::HithinkMcp,
        ..Config::default()
    };
    Source::with_key(&cfg, None).mcp_catalog()
}

impl<'a> Source<'a> {
    pub fn new_at(cfg: &'a Config, dir: &Path) -> Result<Self> {
        Self::new_at_checked(cfg, dir, None)
    }
    pub fn new_at_checked(cfg: &'a Config, dir: &Path, revision: Option<&str>) -> Result<Self> {
        if !cfg.mcp_profile.is_empty() {
            let binding = crate::market_mcp::resolve_checked(dir, &cfg.mcp_profile, revision)?;
            return Self::from_profile(cfg, dir, binding);
        }
        if cfg.kind == Kind::Mcp {
            cfg.http_address()?;
        }
        let key = if cfg.kind.is_public() || matches!(cfg.kind, Kind::Cli | Kind::TdxMcp) {
            None
        } else {
            key(cfg)?
        };
        let source = Self::with_key(cfg, key);
        source.require_market_key()?;
        Ok(source)
    }
    pub fn from_profile(cfg: &'a Config, dir: &Path, binding: Value) -> Result<Self> {
        ensure!(
            cfg.kind.is_mcp() && !cfg.mcp_profile.is_empty(),
            "请选择已导入的 MCP 服务"
        );
        let mut source = Self::with_key(cfg, None);
        source.profile = Some(binding);
        source.dir = Some(dir.to_owned());
        Ok(source)
    }
    fn require_market_key(&self) -> Result<()> {
        // HTTP MCP authentication is supplied by the connection and enforced by the server.
        ensure!(
            self.cfg.kind != Kind::Hithink || self.key.is_some(),
            "旧版同花顺 REST 连接缺少凭据，请在行情设置切换到同花顺 MCP"
        );
        Ok(())
    }
    pub fn ai_universe(
        &self,
        valuations: bool,
        progress: &dyn Fn(usize, usize) -> Result<()>,
    ) -> Result<crate::ai_pick::Universe> {
        match self.cfg.kind {
            Kind::Eastmoney | Kind::Tencent => self.public_universe(progress),
            Kind::TdxMcp => self.tdx_universe(valuations, progress),
            _ => self.hithink_universe(valuations, progress),
        }
    }
    pub fn cache_id(&self) -> String {
        let id = self.cfg.source_id();
        if let Some(profile) = &self.profile {
            use sha2::{Digest, Sha256};
            return format!("{id}/{:x}", Sha256::digest(profile.to_string().as_bytes()));
        }
        id
    }
    fn with_key(cfg: &'a Config, key: Option<String>) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(40))
            .redirects(0)
            .build();
        Self {
            cfg,
            agent,
            key,
            base: BASE,
            profile: None,
            dir: None,
        }
    }
    fn http(&self, req: ureq::Request, body: Option<&Value>) -> Result<ureq::Response> {
        let req = if let Some(key) = &self.key {
            req.set("X-api-key", key)
        } else {
            req
        };
        match if let Some(b) = body {
            req.send_json(b)
        } else {
            req.call()
        } {
            Ok(r) if (200..300).contains(&r.status()) => Ok(r),
            Ok(r) | Err(ureq::Error::Status(_, r)) => bail!("行情服务返回 HTTP {}", r.status()),
            Err(ureq::Error::Transport(e)) => Err(anyhow!("无法连接行情服务：{}", e.kind())),
        }
    }
    fn ths<T: DeserializeOwned>(&self, path: &str, params: &[(&str, String)]) -> Result<T> {
        let mut req = self.agent.get(&format!("{}{path}", self.base));
        for (k, v) in params {
            req = req.query(k, v);
        }
        let env: Envelope<T> = read_json(self.http(req, None)?.into_reader())?;
        ensure!(
            env.code == 0,
            "同花顺业务错误 {}，请检查权限、额度和参数",
            env.code
        );
        env.data.context("同花顺响应缺少 data")
    }
    fn custom<T: DeserializeOwned>(&self, payload: Value) -> Result<T> {
        match self.cfg.kind {
            Kind::Http => read_json(
                self.http(self.agent.post(&self.cfg.address), Some(&payload))?
                    .into_reader(),
            ),
            Kind::Cli => Ok(serde_json::from_value(cli(&self.cfg.address, &payload)?)?),
            _ => bail!("当前行情源使用独立的行情协议"),
        }
    }
    pub fn calendar(&self, as_of: Date) -> Result<Vec<Date>> {
        if self.cfg.kind.is_public() {
            return self.public_calendar(as_of);
        }
        if self.cfg.kind.is_mcp() {
            return self.mcp_calendar(as_of);
        }
        if self.cfg.kind == Kind::Hithink {
            let days: Items<TradingDay> = self.ths("/api/a-share/calendar/trading-days", &[])?;
            return days
                .item
                .iter()
                .map(|day| Ok(Date::parse_from_str(&day.date, "%Y%m%d")?))
                .collect();
        }
        #[derive(Deserialize)]
        struct Calendar {
            as_of: Date,
            days: Vec<Date>,
        }
        let cal: Calendar = self.custom(json!({"op":"calendar","as_of":as_of}))?;
        ensure!(cal.as_of == as_of, "等待行情：交易日历未更新至 {as_of}");
        Ok(cal.days)
    }
    pub fn bars(&self, start: Date, end: Date) -> Result<MarketData> {
        if self.cfg.kind.is_public() {
            return self.public_bars(start, end);
        }
        if self.cfg.kind.is_mcp() {
            return self.mcp_bars(start, end);
        }
        let mut data = MarketData::default();
        for symbols in self.cfg.symbols.chunks(10) {
            if self.cfg.kind == Kind::Hithink {
                let stamp = |d: Date, h| {
                    d.and_hms_opt(h, 0, 0)
                        .unwrap()
                        .and_local_timezone(shanghai())
                        .unwrap()
                        .timestamp_millis()
                        .to_string()
                };
                let batch: Batch = self.ths(
                    "/api/a-share/prices/historical-batch",
                    &[
                        ("thscodes", symbols.join(",")),
                        ("start", stamp(start, 0)),
                        ("end", stamp(end, 23)),
                        ("interval", "1d".into()),
                        ("adjust", self.cfg.adjust.clone()),
                    ],
                )?;
                ensure!(
                    batch.interval == "1d" && batch.adjust == self.cfg.adjust,
                    "同花顺返回的周期或复权口径不一致"
                );
                for group in batch.item {
                    ensure!(
                        symbols.contains(&group.thscode),
                        "同花顺返回了股票池以外的数据"
                    );
                    for row in group.item {
                        let date = DateTime::<Utc>::from_timestamp_millis(row.date_ms)
                            .context("无效日期")?
                            .with_timezone(&shanghai())
                            .date_naive();
                        let bar = Bar {
                            close: row.close_price,
                            high: row.high_price,
                            volume: row.volume,
                        };
                        insert(&mut data.series, &group.thscode, date, bar, start, end)?;
                    }
                }
            } else {
                #[derive(Deserialize)]
                struct Row {
                    symbol: String,
                    date: Date,
                    #[serde(flatten)]
                    bar: Bar,
                }
                #[derive(Deserialize)]
                struct Response {
                    through: Date,
                    adjust: String,
                    bars: Vec<Row>,
                    #[serde(default)]
                    suspended: Vec<String>,
                }
                let resp: Response = self.custom(json!({"op":"bars","symbols":symbols,"start":start,"end":end,"adjust":self.cfg.adjust}))?;
                ensure!(resp.through == end, "等待行情：数据尚未就绪至 {end}");
                ensure!(resp.adjust == self.cfg.adjust, "复权口径不一致");
                for symbol in resp.suspended {
                    ensure!(symbols.contains(&symbol), "未知停牌代码");
                    data.suspended.insert(symbol);
                }
                for row in resp.bars {
                    ensure!(symbols.contains(&row.symbol), "行情源返回未请求的股票");
                    ensure!(
                        !(row.date == end && data.suspended.contains(&row.symbol)),
                        "同一股票在目标日同时存在日线和停牌标记"
                    );
                    insert(&mut data.series, &row.symbol, row.date, row.bar, start, end)?;
                }
            }
        }
        Ok(data)
    }
}
fn insert(
    series: &mut Series,
    symbol: &str,
    date: Date,
    bar: Bar,
    start: Date,
    end: Date,
) -> Result<()> {
    ensure!((start..=end).contains(&date), "日线超出请求区间");
    bar.validate()?;
    ensure!(
        series
            .entry(symbol.into())
            .or_default()
            .insert(date, bar)
            .is_none(),
        "重复日线 {symbol} {date}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        thread,
    };

    pub(super) fn server(replies: Vec<Value>) -> (String, thread::JoinHandle<Vec<String>>) {
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", socket.local_addr().unwrap());
        let handle = thread::spawn(move || {
            let mut requests = Vec::new();
            let mut replies = replies.into_iter();
            while !replies.as_slice().is_empty() {
                let (mut stream, _) = socket.accept().unwrap();
                let mut read = BufReader::new(&stream);
                let mut header = String::new();
                loop {
                    let mut line = String::new();
                    read.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    header.push_str(&line);
                }
                let len = header
                    .lines()
                    .filter_map(|l| l.split_once(':'))
                    .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                    .map(|(_, v)| v.trim().parse().unwrap())
                    .unwrap_or(0);
                let mut body = vec![0; len];
                read.read_exact(&mut body).unwrap();
                let message: Option<Value> = serde_json::from_slice(&body).ok();
                requests.push(format!("{header}{}", String::from_utf8(body).unwrap()));
                let mut reply = if message
                    .as_ref()
                    .is_some_and(|m| m["method"] == "server/discover")
                {
                    json!({"jsonrpc":"2.0","error":{"code":-32601,"message":"Method not found"}})
                } else {
                    replies.next().unwrap()
                };
                if reply["jsonrpc"] == "2.0" {
                    reply["id"] = message.unwrap()["id"].clone();
                }
                let (status, body) = if reply.is_null() {
                    ("202 Accepted", String::new())
                } else {
                    ("200 OK", reply.to_string())
                };
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                )
                .unwrap();
            }
            requests
        });
        (url, handle)
    }

    #[test]
    fn official_contract_auth_batch_date_and_business_error() {
        let date: Date = "2026-11-20".parse().unwrap();
        let ms = date
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_local_timezone(shanghai())
            .unwrap()
            .timestamp_millis();
        let (url, worker) = server(vec![
            json!({"code":0,"data":{"item":[{"date":"20261120"}]}}),
            json!({"code":0,"data":{"interval":"1d","adjust":"none","item":[{"thscode":"600519.SH","item":[{"date_ms":ms,"high_price":11,"close_price":10,"volume":1200}]}]}}),
            json!({"code":2002,"data":null}),
        ]);
        let cfg = Config {
            kind: Kind::Hithink,
            symbols: vec!["000001.SZ".into(), "600519.SH".into()],
            ..Config::default()
        };
        let src = Source {
            cfg: &cfg,
            agent: ureq::agent(),
            key: Some("test-only".into()),
            base: &url,
            profile: None,
            dir: None,
        };
        assert_eq!(src.calendar(date).unwrap(), vec![date]);
        assert_eq!(
            src.bars(date, date).unwrap().series["600519.SH"][&date].volume,
            1200.
        );
        assert!(src.calendar(date).unwrap_err().to_string().contains("2002"));
        let reqs = worker.join().unwrap();
        assert!(reqs[0].contains("GET /api/a-share/calendar/trading-days"));
        assert!(reqs[1].contains("GET /api/a-share/prices/historical-batch?"));
        assert!(reqs[1].to_lowercase().contains("x-api-key: test-only"));
        assert!(reqs[1].contains("adjust=none"));
    }
    #[test]
    fn custom_http_checks_coverage_date_and_explicit_suspension() {
        let date: Date = "2026-11-20".parse().unwrap();
        let (url, worker) = server(vec![
            json!({"as_of":date,"days":[date]}),
            json!({"adjust":"none","through":date,"bars":[],"suspended":["600519.SH"]}),
            json!({"adjust":"none","through":"2026-11-19","bars":[]}),
        ]);
        let cfg = Config {
            kind: Kind::Http,
            address: url,
            symbols: vec!["000001.SZ".into(), "600519.SH".into()],
            ..Config::default()
        };
        let src = Source {
            cfg: &cfg,
            agent: ureq::agent(),
            key: None,
            base: BASE,
            profile: None,
            dir: None,
        };
        assert_eq!(src.calendar(date).unwrap(), vec![date]);
        assert!(
            src.bars(date, date)
                .unwrap()
                .suspended
                .contains("600519.SH")
        );
        assert!(src.bars(date, date).is_err());
        let reqs = worker.join().unwrap();
        assert!(reqs[0].starts_with("POST "));
        assert!(reqs[1].contains("\"op\":\"bars\""));
    }
}
