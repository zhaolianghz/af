mod local_model;
mod plan;

use crate::{
    model::{Config, Kind, McpAuth},
    source::Source,
};
use anyhow::{Context, Result, bail, ensure};
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Debug)]
pub struct Row {
    pub symbol: String,
    pub name: Option<String>,
    pub values: BTreeMap<String, f64>,
    pub quote_ms: Option<i64>,
    pub valuation_ms: Option<i64>,
}

pub struct Universe {
    pub rows: Vec<Row>,
    pub total: usize,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Market {
    #[default]
    Auto,
    Eastmoney,
    Tencent,
    #[serde(alias = "official")]
    HithinkMcp,
    TdxMcp,
    #[serde(alias = "custom")]
    Mcp,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Provider {
    Local,
    Compatible,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct Settings {
    provider: Provider,
    base: String,
    model: String,
    market: Market,
    market_profile: String,
    market_url: String,
    market_auth: McpAuth,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            provider: if local_model::available() {
                Provider::Local
            } else {
                Provider::Compatible
            },
            base: "http://localhost:11434/v1".into(),
            model: String::new(),
            market: Market::Auto,
            market_profile: String::new(),
            market_url: String::new(),
            market_auth: McpAuth::XApiKey,
        }
    }
}

impl Settings {
    fn validate(&mut self) -> Result<()> {
        self.base = self.base.trim().trim_end_matches('/').to_string();
        self.model = self.model.trim().to_owned();
        ensure!(
            self.model.len() <= 200 && !self.model.chars().any(char::is_control),
            "请填写模型服务中实际可用的模型名称"
        );
        if self.provider == Provider::Compatible || !self.base.is_empty() {
            let url = checked_endpoint(&self.base).context("请填写有效的模型服务地址")?;
            self.base = url.as_str().trim_end_matches('/').to_string();
        }
        self.market_url = self.market_url.trim().to_owned();
        self.market_profile = self.market_profile.trim().to_owned();
        if !matches!(
            self.market,
            Market::Mcp | Market::HithinkMcp | Market::TdxMcp
        ) {
            self.market_profile.clear();
        }
        if !matches!(self.market, Market::Mcp) || !self.market_profile.is_empty() {
            self.market_url.clear();
            self.market_auth = McpAuth::default();
        } else if !self.market_url.is_empty() {
            self.market_url = self.custom_config().http_address()?.into();
        }
        Ok(())
    }

    fn custom_config(&self) -> Config {
        Config {
            kind: Kind::Mcp,
            address: self.market_url.clone(),
            mcp_auth: self.market_auth,
            symbols: Vec::new(),
            ..Config::default()
        }
    }

    fn market_source(&self) -> Result<Config> {
        let kind = match self.market {
            Market::Auto | Market::Eastmoney => Kind::Eastmoney,
            Market::Tencent => Kind::Tencent,
            Market::HithinkMcp => Kind::HithinkMcp,
            Market::TdxMcp => Kind::TdxMcp,
            Market::Mcp => Kind::Mcp,
        };
        if kind == Kind::Mcp && self.market_profile.is_empty() {
            let cfg = self.custom_config();
            ensure!(!cfg.address.is_empty(), "请先导入并选择行情 MCP 配置");
            cfg.http_address()?;
            return Ok(cfg);
        }
        Ok(Config {
            kind,
            symbols: Vec::new(),
            mcp_profile: self.market_profile.clone(),
            ..Config::default()
        })
    }

    fn label(&self, config: &Config) -> String {
        if matches!(self.market, Market::Auto) {
            "自动 · 东方财富优先，腾讯财经备用".into()
        } else {
            source_name(config)
        }
    }
}

fn source_name(config: &Config) -> String {
    let label = match config.kind {
        Kind::Eastmoney => "东方财富",
        Kind::Tencent => "腾讯财经",
        Kind::HithinkMcp => "同花顺 MCP",
        Kind::TdxMcp => "通达信 MCP",
        _ => "自定义行情 MCP",
    };
    if !config.mcp_profile.is_empty() {
        format!("{label} · {}", config.mcp_profile)
    } else if config.kind == Kind::Mcp {
        format!("{label} · {}", config.address)
    } else {
        label.into()
    }
}

fn local_market(market: &Config, binding: Option<&Value>) -> Result<bool> {
    if let Some(cfg) = binding {
        return Ok(cfg["transport"] == "http"
            && cfg["url"]
                .as_str()
                .and_then(|s| url::Url::parse(s).ok())
                .is_some_and(|u| loopback(&u)));
    }
    Ok(market.kind == Kind::Mcp && loopback(&market.http_address()?))
}

fn loopback(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(name)) => {
            name.trim_end_matches('.').eq_ignore_ascii_case("localhost")
        }
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

fn checked_endpoint(base: &str) -> Result<url::Url> {
    let url = url::Url::parse(base)?;
    ensure!(
        url.has_host()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && (url.scheme() == "https" || (url.scheme() == "http" && loopback(&url))),
        "远程模型服务需使用 HTTPS，本机可使用 HTTP；请单独填写密钥"
    );
    Ok(url)
}

const MODEL_SERVICE: &str = "AF Selector · AI Model";

fn model_key(base: &str) -> Result<Option<String>> {
    #[cfg(target_os = "macos")]
    {
        match security_framework::passwords::get_generic_password(MODEL_SERVICE, base) {
            Ok(bytes) => Ok(Some(String::from_utf8(bytes)?)),
            Err(e) if e.code() == -25300 => Ok(None),
            Err(e) => Err(e).context("无法读取此模型服务的钥匙串凭据"),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = base;
        Ok(std::env::var("LLM_API_KEY")
            .or_else(|_| std::env::var("OPENAI_API_KEY"))
            .ok()
            .filter(|k| !k.trim().is_empty()))
    }
}

fn open(dir: &Path) -> Result<Connection> {
    fs::create_dir_all(dir)?;
    let db = Connection::open(dir.join("ai-picks.sqlite"))?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS preferences (id INTEGER PRIMARY KEY CHECK(id=1), data TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS last_run (id INTEGER PRIMARY KEY CHECK(id=1), data TEXT NOT NULL);",
    )?;
    Ok(db)
}

fn settings(db: &Connection) -> Result<Settings> {
    let data: Option<String> = db
        .query_row("SELECT data FROM preferences WHERE id=1", [], |r| r.get(0))
        .optional()?;
    Ok(match data {
        Some(raw) => serde_json::from_str(&raw)?,
        None => Settings::default(),
    })
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Status {
    Planning,
    Loading,
    Done,
    Error,
    Cancelled,
}
impl Status {
    fn active(self) -> bool {
        matches!(self, Self::Planning | Self::Loading)
    }
}

#[derive(Serialize, Deserialize)]
struct Run {
    id: i64,
    prompt: String,
    status: Status,
    message: String,
    model: String,
    source: String,
    criteria: Vec<String>,
    loaded: usize,
    total: usize,
    started_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error_kind: Option<String>,
}

fn last(db: &Connection) -> Result<Option<Run>> {
    let raw: Option<String> = db
        .query_row("SELECT data FROM last_run WHERE id=1", [], |r| r.get(0))
        .optional()?;
    raw.map(|v| serde_json::from_str(&v).context("无法读取上次 AI 选股记录"))
        .transpose()
}

fn write_run(db: &Connection, run: &Run) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO last_run(id,data) VALUES (1,?1)",
        [serde_json::to_string(run)?],
    )?;
    Ok(())
}

// The lock belongs to a single generation. Cancelling and immediately starting another
// query is safe even while the old HTTP request finishes. A crashed app releases the lock.
struct RunLock {
    _file: File,
    path: PathBuf,
}
impl RunLock {
    fn path(dir: &Path, id: i64) -> PathBuf {
        dir.join(format!("ai-pick-{id}.lock"))
    }
    fn acquire(dir: &Path, id: i64) -> Result<Self> {
        let path = Self::path(dir, id);
        let file = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)?;
        file.try_lock().context("AI 选股运行记录正被占用")?;
        Ok(Self { _file: file, path })
    }
}
impl Drop for RunLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

// Called in a write transaction, so liveness checks cannot race the worker's final write.
fn current(dir: &Path, db: &Connection) -> Result<Option<Run>> {
    let Some(mut run) = last(db)? else {
        return Ok(None);
    };
    if run.status.active() {
        let path = RunLock::path(dir, run.id);
        let orphan = match File::open(&path) {
            Ok(file) => match file.try_lock() {
                Ok(()) => true,
                Err(std::fs::TryLockError::WouldBlock) => false,
                Err(e) => return Err(e.into()),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
            Err(e) => return Err(e.into()),
        };
        if orphan {
            run.status = Status::Error;
            run.message = "上次筛选在完成前中断，可以重新运行。".into();
            write_run(db, &run)?;
            let _ = fs::remove_file(path);
        }
    }
    Ok(Some(run))
}

fn text<'a>(body: &'a Value, key: &str) -> &'a str {
    body[key].as_str().unwrap_or_default().trim()
}

fn edit_running(dir: &Path, id: i64, edit: impl FnOnce(&mut Run)) -> Result<()> {
    let mut db = open(dir)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut run = last(&tx)?
        .filter(|r| r.id == id && r.status.active())
        .context("此轮筛选已结束")?;
    edit(&mut run);
    write_run(&tx, &run)?;
    Ok(tx.commit()?)
}

fn execute(
    dir: &Path,
    id: i64,
    prefs: Settings,
    market: Config,
    binding: Option<Value>,
    prompt: &str,
) -> Result<()> {
    let db = open(dir)?;
    let check = || {
        ensure!(
            last(&db)?.is_some_and(|r| r.id == id && r.status.active()),
            "本次筛选已结束"
        );
        Ok(())
    };
    let plan = match prefs.provider {
        Provider::Compatible => {
            let key = model_key(&prefs.base)?;
            plan::interpret_checked(&prefs.base, &prefs.model, key.as_deref(), prompt, &check)?
        }
        Provider::Local => plan::interpret_local(prompt, |instructions, user| {
            local_model::complete(instructions, user, &check)
        })?,
    };
    edit_running(dir, id, |r| {
        r.criteria = plan.describe();
        r.status = Status::Loading;
        r.message = "已理解条件，正在读取全 A 股行情。".into();
    })?;
    let fetch = |config: &Config, binding: Option<Value>| -> Result<Universe> {
        let src = match binding {
            Some(profile) => Source::from_profile(config, dir, profile)?,
            None => Source::new_at(config, dir)?,
        };
        let progress = |loaded, total| {
            edit_running(dir, id, |r| {
                r.loaded = loaded;
                r.total = total;
                if total > 0 && loaded == total {
                    r.message = "正在核对行情字段与股票资料。".into();
                }
            })
        };
        if config.kind == Kind::TdxMcp {
            src.tdx_universe_named(plan.needs_valuations(), plan.needs_names(), &progress)
        } else {
            src.ai_universe(plan.needs_valuations(), &progress)
        }
    };
    let mut fallback = false;
    let universe = match fetch(&market, binding) {
        Err(primary) if matches!(prefs.market, Market::Auto) => {
            check()?;
            let secondary = Config {
                kind: Kind::Tencent,
                symbols: vec![],
                ..Config::default()
            };
            edit_running(dir, id, |r| {
                r.source = source_name(&secondary);
                r.loaded = 0;
                r.total = 0;
                r.message = "东方财富暂不可用，正在从腾讯财经重新查询全市场。".into();
            })?;
            fallback = true;
            fetch(&secondary, None).with_context(|| {
                format!("两个内置行情源均未完成查询。东方财富：{primary:#}。腾讯财经")
            })?
        }
        result => result?,
    };
    ensure!(
        universe.rows.len() <= universe.total,
        "行情覆盖数与全市场目录不符"
    );
    let mut result = plan.screen(&universe.rows)?;
    let unidentified = universe.total - universe.rows.len();
    let missing_quotes = universe.total
        - universe
            .rows
            .iter()
            .filter(|row| row.quote_ms.is_some())
            .count();
    if fallback {
        result["fallback_from"] = json!("东方财富");
    }
    result["missing_quotes"] = json!(missing_quotes);
    result["missing"] =
        json!(result["missing"].as_u64().context("缺少筛选覆盖统计")? + unidentified as u64);
    if unidentified > 0 && plan.has_sort() {
        result["ranking_complete"] = json!(false);
    }
    result["start_ms"] = json!(universe.start_ms);
    result["end_ms"] = json!(universe.end_ms);
    result["total"] = json!(universe.total);
    edit_running(dir, id, |r| {
        r.status = Status::Done;
        r.message = if result["missing"].as_u64().unwrap_or(0) > 0 {
            "筛选完成，部分股票缺少判断或排序所需的数据。".into()
        } else {
            "筛选完成。".into()
        };
        r.loaded = universe.total;
        r.total = universe.total;
        r.result = Some(result);
    })
}

fn state(dir: &Path, db: &mut Connection, offline: bool) -> Result<Value> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let prefs = settings(&tx)?;
    let source = prefs.label(&prefs.market_source()?);
    let run = current(dir, &tx)?;
    tx.commit()?;
    Ok(
        json!({"settings":prefs,"source":source,"offline":offline,"localAvailable":local_model::available(),"localModel":local_model::NAME,"mcpProfiles":crate::market_mcp::list(dir)?,"run":run}),
    )
}

fn start(dir: &Path, db: &mut Connection, body: &Value, offline: bool) -> Result<Value> {
    let prompt = text(body, "prompt").to_owned();
    ensure!(
        !prompt.is_empty() && prompt.chars().count() <= 2000,
        "请输入 1 至 2000 字的选股条件"
    );
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let previous = current(dir, &tx)?;
    ensure!(
        !previous.as_ref().is_some_and(|r| r.status.active()),
        "已有筛选正在执行，可以查看进度或取消"
    );
    let mut prefs = settings(&tx)?;
    prefs.validate()?;
    match prefs.provider {
        Provider::Local => ensure!(
            local_model::available(),
            "本地模型未安装，请打开连接设置选择可用模型服务"
        ),
        Provider::Compatible => ensure!(
            !prefs.model.is_empty(),
            "请在连接设置填写模型服务中实际可用的模型名称"
        ),
    }
    let market = prefs.market_source()?;
    // Use the same resolved transport for the entire run, including the offline boundary.
    let binding = if market.mcp_profile.is_empty() {
        None
    } else {
        Some(crate::market_mcp::resolve(dir, &market.mcp_profile)?)
    };
    if offline {
        let local_market = local_market(&market, binding.as_ref())?;
        ensure!(
            local_market
                && (prefs.provider == Provider::Local || loopback(&checked_endpoint(&prefs.base)?)),
            "当前窗口以离线模式启动。请常规打开工作台以查询在线行情，或连接本机模型和本机行情 MCP。"
        );
    }
    let id = previous.map_or(1, |r| r.id + 1);
    let lock = RunLock::acquire(dir, id)?;
    let run = Run {
        id,
        prompt: prompt.clone(),
        status: Status::Planning,
        message: "大模型正在解析选股条件。".into(),
        model: if prefs.provider == Provider::Local {
            local_model::NAME.to_owned()
        } else {
            prefs.model.clone()
        },
        source: source_name(&market),
        criteria: vec![],
        loaded: 0,
        total: 0,
        started_at: Utc::now().to_rfc3339(),
        result: None,
        error_kind: None,
    };
    write_run(&tx, &run)?;
    tx.commit()?;
    let dir = dir.to_owned();
    let worker_dir = dir.clone();
    let launched = std::thread::Builder::new()
        .name("ai-stock-screen".into())
        .spawn(move || {
            let _lock = lock;
            if let Err(err) = execute(&worker_dir, id, prefs, market, binding, &prompt) {
                let _ = edit_running(&worker_dir, id, |r| {
                    r.error_kind = Some(
                        if plan::is_clarification(&err) {
                            "clarification"
                        } else if r.status == Status::Loading {
                            "market"
                        } else {
                            "model"
                        }
                        .to_owned(),
                    );
                    r.status = Status::Error;
                    r.message = format!("{err:#}");
                });
            }
        });
    if let Err(e) = launched {
        edit_running(&dir, id, |r| {
            r.status = Status::Error;
            r.message = "无法启动筛选线程".into()
        })?;
        return Err(e.into());
    }
    Ok(serde_json::to_value(run)?)
}

pub fn call(dir: &Path, body: &Value, offline: bool) -> Result<Value> {
    let mut db = open(dir)?;
    match text(body, "op") {
        "state" => state(dir, &mut db, offline),
        "start" => start(dir, &mut db, body, offline),
        "save" => {
            let mut prefs: Settings = serde_json::from_value(body.clone())?;
            prefs.validate()?;
            let model_secret = text(body, "modelKey");
            if !prefs.market_profile.is_empty() {
                crate::market_mcp::require_profile(dir, &prefs.market_profile)?;
            }
            prefs.market_source()?;
            if !model_secret.is_empty() {
                ensure!(
                    prefs.provider == Provider::Compatible,
                    "请切换到自定义模型服务再保存模型密钥"
                );
                #[cfg(target_os = "macos")]
                security_framework::passwords::set_generic_password(
                    MODEL_SERVICE,
                    &prefs.base,
                    model_secret.as_bytes(),
                )
                .context("无法将模型密钥保存到钥匙串")?;
                #[cfg(not(target_os = "macos"))]
                bail!("当前系统未启用 macOS 钥匙串，请通过环境变量配置模型密钥");
            }
            db.execute(
                "INSERT OR REPLACE INTO preferences(id,data) VALUES (1,?1)",
                params![serde_json::to_string(&prefs)?],
            )?;
            state(dir, &mut db, offline)
        }
        "poll" | "cancel" => {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let id = body["runId"].as_i64().context("缺少筛选编号")?;
            let mut run = current(dir, &tx)?
                .filter(|r| r.id == id)
                .context("已有更新的筛选，请重新打开 AI 选股")?;
            if text(body, "op") == "cancel" && run.status.active() {
                run.status = Status::Cancelled;
                run.message = "已取消本次筛选。".into();
                write_run(&tx, &run)?;
            }
            tx.commit()?;
            Ok(serde_json::to_value(run)?)
        }
        _ => bail!("未知 AI 选股操作"),
    }
}

#[cfg(test)]
mod tests;
