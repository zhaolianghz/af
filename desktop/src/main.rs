mod agent;
mod model;
mod source;
mod store;
#[cfg(test)]
mod tests;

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
}

fn dispatch(dir: &Path, req: Request) -> Result<Value> {
    let mut store = Store::open(dir)?;
    if req.action == "review" {
        let id = req.id.context("缺少筛选记录")?;
        return Ok(json!({"action":"review","id":id,"snapshot":store.review(id)?}));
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
            let cfg = store.config()?.context("请先保存行情源")?;
            let now = Utc::now();
            let src = source::Source::new(&cfg)?;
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
        "tick" => store.tick(Utc::now())?,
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
    Ok(json!({"view":store.view()?,"enabled":agent::enabled(),"notice":notice,"action":req.action}))
}

fn gui() -> Result<()> {
    let dir = store::home()?;
    let event_loop = EventLoopBuilder::<Value>::with_user_event().build();
    let window = WindowBuilder::new()
        .with_title("AF Selector · 研究工作台")
        .with_inner_size(LogicalSize::new(1250, 820))
        .with_min_inner_size(LogicalSize::new(860, 600))
        .build(&event_loop)?;
    let proxy = event_loop.create_proxy();
    let (sender, receiver) = mpsc::channel::<Request>();
    std::thread::spawn(move || {
        for req in receiver {
            let action = req.action.clone();
            let reply = dispatch(&dir, req).unwrap_or_else(|error| {
                json!({
                    "action": action,
                    "error": format!("{error:#}"),
                    "view": Store::open(&dir).and_then(|s| s.view()).ok(),
                    "enabled": agent::enabled()
                })
            });
            if proxy.send_event(reply).is_err() {
                break;
            }
        }
    });
    let send = sender.clone();
    let web = WebViewBuilder::new()
        .with_html(
            include_str!("index.html")
                .replace("/* WORKBENCH_CSS */", include_str!("workbench.css"))
                .replace("// WORKBENCH_JS", include_str!("workbench.js")),
        )
        .with_navigation_handler(|url| url == "about:blank")
        .with_ipc_handler(move |r| {
            if let Ok(req) = serde_json::from_str(r.body()) {
                let _ = send.send(req);
            }
        })
        .build(&window)?;
    let auto_path = store::home()?;
    let wake = event_loop.create_proxy();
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
    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(msg) if msg["refresh"] == true => {
                let _ = sender.send(Request {
                    action: "state".into(),
                    id: None,
                    config: None,
                    key: None,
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
        None => gui(),
        Some("--tick") => {
            println!("{}", Store::open(&store::home()?)?.tick(Utc::now())?);
            Ok(())
        }
        Some("--state") => {
            println!("{}", Store::open(&store::home()?)?.view()?);
            Ok(())
        }
        _ => bail!("用法：af-desktop [--tick | --state]"),
    }
}
