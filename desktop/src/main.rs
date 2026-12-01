#![allow(
    dead_code,
    unused_imports,
    unused_variables,
    clippy::too_many_arguments,
    clippy::collapsible_if,
    clippy::useless_format,
    clippy::bool_assert_comparison,
    clippy::len_zero
)]

mod agent;
mod ai;
mod ai_pick;
mod backtest;
mod ipc;
mod lab;
mod market;
mod market_mcp;
mod mcp_client;
mod memory;
mod model;
mod source;
mod storage;
mod store;
#[cfg(test)]
mod tests;
mod trade;

use anyhow::{Context, Result, bail};
use chrono::Utc;
use model::{Config, shanghai, window};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::Path, sync::mpsc, time::Duration};
use store::Store;
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    window::WindowBuilder,
};
use wry::WebViewBuilder;

#[derive(Deserialize)]
struct Request {
    action: String,
    id: Option<i64>,
    config: Option<Config>,
    key: Option<String>,
    body: Option<Value>,
}

fn connection_revision<'a>(cfg: &Config, body: &'a Value) -> Result<Option<&'a str>> {
    if cfg.mcp_profile.is_empty() {
        return Ok(None);
    }
    Ok(Some(
        body["revision"]
            .as_str()
            .filter(|r| !r.is_empty())
            .context("行情 MCP 配置已更新，请重新发现服务工具")?,
    ))
}

fn mcp_command(dir: &Path, store: &Store, req: &Request) -> Result<Value> {
    let body = req.body.as_ref().unwrap_or(&Value::Null);
    if req.action == "mcpDiscover" && body["publicPreset"] == true {
        return source::official_public_catalog();
    }
    let expected = req
        .config
        .as_ref()
        .context("请重新载入已保存的 MCP 行情设置")?;
    let cfg = store
        .checked_config(Some(expected))?
        .context("请先在行情与调度保存 MCP 行情源")?;
    anyhow::ensure!(cfg.kind.is_mcp(), "已保存的行情源未使用 MCP");
    let src = source::Source::new_at_checked(&cfg, dir, connection_revision(&cfg, body)?)?;
    if req.action == "mcpDiscover" {
        return src.mcp_catalog();
    }
    match req.action.as_str() {
        "mcpSnapshot" => src.mcp_snapshot(),
        "mcpCall" => {
            let tool = body["tool"].as_str().context("请选择已发现的 MCP 工具")?;
            let result = src.mcp_call(tool, &body["arguments"])?;
            Ok(json!({"tool":tool,"result":result}))
        }
        "mcpStudy" => lab::capture_mcp_study(dir, &cfg, &src, Utc::now()),
        _ => bail!("未知 MCP 操作"),
    }
}

fn market_profiles(dir: &Path, body: &Value, offline: bool) -> Result<Value> {
    let op = body["op"].as_str().unwrap_or_default();
    match op {
        "list" => market_mcp::list(dir),
        "import" => market_mcp::import(dir, &body["config"]),
        "discover" | "askTdx" => {
            let kind = match body["kind"].as_str() {
                Some("tdx_mcp") => model::Kind::TdxMcp,
                Some("mcp") => model::Kind::Mcp,
                Some("hithink_mcp") => model::Kind::HithinkMcp,
                _ => bail!("请选择行情 MCP 服务类型"),
            };
            let cfg = Config {
                kind,
                mcp_profile: body["name"].as_str().unwrap_or_default().to_owned(),
                symbols: Vec::new(),
                ..Config::default()
            };
            anyhow::ensure!(
                !offline,
                "离线窗口可以管理配置，请在常规窗口连接实际 MCP 服务"
            );
            anyhow::ensure!(
                cfg.kind != model::Kind::Mcp || !cfg.mcp_profile.is_empty(),
                "请选择已导入的 MCP 服务"
            );
            let src = source::Source::new_at_checked(&cfg, dir, connection_revision(&cfg, body)?)?;
            if op == "discover" {
                return src.mcp_catalog();
            }
            anyhow::ensure!(cfg.kind == model::Kind::TdxMcp, "请选择通达信问小达 MCP");
            let question = body["question"].as_str().unwrap_or_default().trim();
            anyhow::ensure!(
                !question.is_empty() && question.chars().count() <= 500,
                "请输入 1 至 500 字的单只证券行情问题"
            );
            src.mcp_call(
                "tdx_wenda_quotes",
                &json!({"question":question,"range":"AG","page":1,"size":10}),
            )
        }
        _ => bail!("未知的行情 MCP 配置操作"),
    }
}

fn dispatch(dir: &Path, req: Request, offline: bool) -> Result<Value> {
    if req.action == "mcpProfiles" {
        let result = market_profiles(dir, req.body.as_ref().unwrap_or(&Value::Null), offline);
        return Ok(match result {
            Ok(payload) => json!({"action":"mcpProfiles","id":req.id,"payload":payload}),
            Err(err) => json!({"action":"mcpProfiles","id":req.id,"error":format!("{err:#}")}),
        });
    }
    if req.action == "aiPick" {
        let result = ai_pick::call(dir, req.body.as_ref().unwrap_or(&Value::Null), offline);
        return Ok(match result {
            Ok(payload) => json!({"action":"aiPick","id":req.id,"payload":payload}),
            Err(err) => json!({"action":"aiPick","id":req.id,"error":format!("{err:#}")}),
        });
    }
    if req.action == "lab" {
        let result = lab::call(dir, req.body.as_ref().context("缺少研究指令")?);
        return Ok(match result {
            Ok(payload) => json!({"action":"lab","id":req.id,"payload":payload}),
            Err(err) => json!({"action":"lab","id":req.id,"error":format!("{err:#}")}),
        });
    }
    let mut store = Store::open(dir)?;
    if req.action == "review" {
        let id = req.id.context("缺少筛选记录")?;
        return Ok(json!({"action":"review","id":id,"snapshot":store.review(id)?}));
    }
    anyhow::ensure!(
        !offline || req.action == "state",
        "本次窗口以离线模式启动。在线行情设置在常规启动时可用。"
    );
    if matches!(
        req.action.as_str(),
        "mcpDiscover" | "mcpSnapshot" | "mcpCall" | "mcpStudy"
    ) {
        let result = mcp_command(dir, &store, &req)?;
        return Ok(json!({"action":req.action,"mcp":result}));
    }
    let notice = match req.action.as_str() {
        "state" => String::new(),
        "save" => {
            store.save(
                req.config.context("缺少配置")?,
                req.key.as_deref().unwrap_or_default(),
            )?;
            "设置已保存".into()
        }
        "test" => {
            let cfg = store
                .checked_config(req.config.as_ref())?
                .context("请先保存行情源")?;
            let now = Utc::now();
            let src = source::Source::new_at(&cfg, dir)?;
            let days = window(
                &src.calendar(now.with_timezone(&shanghai()).date_naive())?,
                now,
                cfg.time,
            )?;
            let day = *days.last().unwrap();
            let result = src.bars(day, day)?;
            let available = cfg
                .symbols
                .iter()
                .filter(|s| result.series.get(*s).is_some_and(|b| b.contains_key(&day)))
                .count();
            format!(
                "连接成功 · {day} 日线覆盖 {available}/{} 只，确认停牌 {} 只",
                cfg.symbols.len(),
                result.suspended.len()
            )
        }
        "tick" => store.tick_for(Utc::now(), req.config.as_ref())?,
        "enable" | "disable" => {
            if req.action == "enable" && store.config()?.is_none() {
                bail!("请先保存行情源");
            }
            agent::change(req.action == "enable")?;
            if req.action == "enable" {
                "已启用后台筛选"
            } else {
                "已关闭后台筛选"
            }
            .into()
        }
        _ => bail!("未知操作"),
    };
    Ok(
        json!({"view":store.view()?,"offline":offline,"enabled":agent::enabled(),"notice":notice,"action":req.action}),
    )
}

fn gui(offline: bool, start_page: &str) -> Result<()> {
    let dir = store::home()?;
    let _ = storage::init_databases(&dir);

    // Initialize Tokio multi-threaded runtime
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("初始化 Tokio 异步运行时失败")?;

    let event_bus = std::sync::Arc::new(ipc::EventBus::new(256));

    let event_loop = EventLoopBuilder::<Value>::with_user_event().build();
    let window = WindowBuilder::new()
        .with_title("AF Selector · 炒股与量化工作台")
        .with_inner_size(LogicalSize::new(1280, 840))
        .with_min_inner_size(LogicalSize::new(900, 620))
        .build(&event_loop)?;
    let proxy = event_loop.create_proxy();

    // Legacy request channel
    let (legacy_sender, legacy_receiver) = mpsc::channel::<Request>();
    // Unified RPC request channel
    let (rpc_sender, mut rpc_receiver) = tokio::sync::mpsc::unbounded_channel::<ipc::RpcRequest>();

    let legacy_dir = dir.clone();
    let legacy_proxy = proxy.clone();
    std::thread::spawn(move || {
        for req in legacy_receiver {
            let action = req.action.clone();
            let reply = dispatch(&legacy_dir, req, offline).unwrap_or_else(|error| {
                json!({
                    "action": action,
                    "error": format!("{error:#}"),
                    "view": Store::open(&legacy_dir).and_then(|s| s.view()).ok(),
                    "enabled": agent::enabled()
                })
            });
            if legacy_proxy.send_event(reply).is_err() {
                break;
            }
        }
    });

    let rpc_dir = dir.clone();
    let rpc_proxy = proxy.clone();
    rt.spawn(async move {
        while let Some(req) = rpc_receiver.recv().await {
            let id = req.id;
            let d_clone = rpc_dir.clone();
            let res = tokio::task::spawn_blocking(move || ipc::RpcRouter::handle(&d_clone, req))
                .await
                .unwrap_or_else(|e| {
                    ipc::RpcResponse::failure(id, "INTERNAL_ERROR", &e.to_string())
                });
            let _ = rpc_proxy.send_event(json!({
                "__rpc": true,
                "res": serde_json::to_value(&res).unwrap_or(Value::Null)
            }));
        }
    });

    // 150ms batch merger flusher task
    let bus_flusher = event_bus.clone();
    let batch_proxy = proxy.clone();
    rt.spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(150));
        loop {
            interval.tick().await;
            let batch = bus_flusher.flush_batch();
            if !batch.is_empty() {
                let _ = batch_proxy.send_event(json!({
                    "__batch": true,
                    "batch": batch
                }));
            }
        }
    });

    let send_legacy = legacy_sender.clone();
    let send_rpc = rpc_sender.clone();

    let web = WebViewBuilder::new()
        .with_html(
            include_str!("index.html")
                .replace(
                    r#"data-start-page="liveDesk""#,
                    &format!(r#"data-start-page="{start_page}""#),
                )
                .replace("<!-- AI_PICK -->", include_str!("ai_pick.html"))
                .replace("/* AI_PICK_CSS */", include_str!("ai_pick.css"))
                .replace("// MARKET_PROFILES_JS", include_str!("market_profiles.js"))
                .replace(
                    "<!-- MARKET_PROFILES -->",
                    include_str!("market_profiles.html"),
                )
                .replace("// AI_PICK_JS", include_str!("ai_pick.js"))
                .replace("<!-- RESEARCH -->", include_str!("research.html"))
                .replace("<!-- STUDIO -->", include_str!("studio.html"))
                .replace("/* RESEARCH_CSS */", include_str!("research.css"))
                .replace("/* STUDIO_CSS */", include_str!("studio.css"))
                .replace("// RESEARCH_JS", include_str!("research.js"))
                .replace("// SKILLS_JS", include_str!("skills.js"))
                .replace("// STUDIO_JS", include_str!("studio.js"))
                .replace("/* WORKBENCH_CSS */", include_str!("workbench.css"))
                .replace("// WORKBENCH_JS", include_str!("workbench.js")),
        )
        .with_navigation_handler(|url| url == "about:blank")
        .with_ipc_handler(move |r| {
            let body = r.body();
            // Check if it's an RPC request
            if let Ok(rpc) = serde_json::from_str::<ipc::RpcRequest>(body) {
                if !rpc.op.is_empty() {
                    let _ = send_rpc.send(rpc);
                    return;
                }
            }
            if let Ok(req) = serde_json::from_str::<Request>(body) {
                let _ = send_legacy.send(req);
            }
        })
        .build(&window)?;

    let auto_path = store::home()?;
    let wake = event_loop.create_proxy();
    if !offline {
        std::thread::spawn(move || {
            loop {
                if let Ok(mut s) = Store::open(&auto_path) {
                    let _ = s.tick(Utc::now());
                }
                if wake.send_event(json!({"refresh":true})).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_secs(300));
            }
        });
    }

    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(msg) if msg.get("__rpc").is_some() => {
                let res = &msg["res"];
                let _ = web.evaluate_script(&format!(
                    "if (window.__af_rpc_reply) window.__af_rpc_reply({res});"
                ));
            }
            Event::UserEvent(msg) if msg.get("__batch").is_some() => {
                let batch = &msg["batch"];
                let _ = web.evaluate_script(&format!(
                    "if (window.__af_dispatch_batch) window.__af_dispatch_batch({batch});"
                ));
            }
            Event::UserEvent(msg) if msg["refresh"] == true => {
                let _ = legacy_sender.send(Request {
                    action: "state".into(),
                    id: None,
                    config: None,
                    key: None,
                    body: None,
                });
            }
            Event::UserEvent(msg) => {
                let _ = web.evaluate_script(&format!("window.receive({msg})"));
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => *flow = ControlFlow::Exit,
            _ => {}
        }
    })
}

fn main() -> Result<()> {
    match std::env::args().nth(1).as_deref() {
        None => gui(false, "liveDesk"),
        Some("--harness") => gui(false, "assistant"),
        Some("--offline") => gui(true, "desk"),
        Some("--lab") => {
            let request: Value = serde_json::from_reader(std::io::stdin().lock())
                .context("请在标准输入提供 JSON 研究指令")?;
            println!("{}", lab::command(&store::home()?, &request)?);
            Ok(())
        }
        Some("--tick") => {
            println!("{}", Store::open(&store::home()?)?.tick(Utc::now())?);
            Ok(())
        }
        Some("--state") => {
            println!("{}", Store::open(&store::home()?)?.view()?);
            Ok(())
        }
        Some("--rpc") => {
            let request: ipc::RpcRequest = serde_json::from_reader(std::io::stdin().lock())
                .context("请在标准输入提供 JSON RPC 指令")?;
            let dir = store::home()?;
            let op = if request.op.starts_with("lab.") {
                request.payload["op"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned()
            } else {
                request.op.clone()
            };
            let mut reply = ipc::RpcRouter::handle(&dir, request);
            if let Some(data) = &reply.data
                && let Err(error) = lab::wait_for_run(&dir, Some(&op), data)
            {
                reply = ipc::RpcResponse::failure(reply.id, "RPC_ERROR", &format!("{error:#}"));
            }
            println!("{}", serde_json::to_string(&reply)?);
            Ok(())
        }
        _ => bail!("用法：af-desktop [--harness | --offline | --tick | --state | --lab | --rpc]"),
    }
}
