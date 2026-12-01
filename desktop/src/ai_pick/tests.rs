use super::*;
use crate::{Request, dispatch, store::Store};
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    time::Instant,
};

struct Fixture(Child);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn fixture(dir: &Path) -> (Fixture, String) {
    let mut child = Command::new("python3")
        .args([
            "-u",
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/ai_pick_fixture.py"),
        ])
        .arg(dir)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut base = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut base)
        .unwrap();
    assert!(base.starts_with("http://127.0.0.1:"));
    (Fixture(child), base.trim().to_owned())
}

fn invoke(dir: &Path, body: Value) -> Value {
    let response = dispatch(
        dir,
        Request {
            action: "aiPick".into(),
            id: Some(9),
            key: None,
            body: Some(body),
            config: None,
        },
        true,
    )
    .unwrap();
    assert_eq!(response["id"], 9);
    assert_eq!(response["action"], "aiPick");
    assert!(response.get("error").is_none(), "{response}");
    response["payload"].clone()
}

fn exercise(local: bool) {
    let dir = tempfile::tempdir().unwrap();
    let (_server, base) = fixture(dir.path());
    let initial = invoke(dir.path(), json!({"op":"state"}));
    assert!(initial["run"].is_null());
    crate::market_mcp::import(
        dir.path(),
        &json!({"mcpServers":{
            "本机测试行情":{"url":format!("{base}/mcp/a-share")}
        }}),
    )
    .unwrap();
    let prefs = invoke(
        dir.path(),
        json!({"op":"save","provider":if local {"local"} else {"compatible"},
        "base":format!("{base}/v1"),"model":"fixture","market":"mcp","marketProfile":"本机测试行情"}),
    );
    assert_eq!(prefs["settings"]["market"], "mcp");
    assert!(Store::open(dir.path()).unwrap().config().unwrap().is_none());
    let run = invoke(
        dir.path(),
        json!({"op":"start","prompt":"选出最新价低于20元且涨幅大于3%的股票"}),
    );
    // Replacing the name during planning must not switch this run away from its
    // captured loopback connection. The replacement has no live server.
    crate::market_mcp::import(
        dir.path(),
        &json!({"mcpServers":{
            "本机测试行情":{"url":"https://unavailable.example.invalid/mcp"}
        }}),
    )
    .unwrap();
    let start = Instant::now();
    let done = loop {
        let next = invoke(dir.path(), json!({"op":"poll","runId":run["id"]}));
        if !matches!(next["status"].as_str(), Some("planning" | "loading")) {
            break next;
        }
        assert!(start.elapsed() < Duration::from_secs(150));
        std::thread::sleep(Duration::from_millis(120));
    };
    assert_eq!(done["status"], "done", "{done}");
    assert!(done["criteria"].as_array().is_some_and(|r| !r.is_empty()));
    let result = &done["result"];
    assert_eq!(result["total"], 5);
    assert_eq!(result["missing"], 1);
    assert_eq!(result["evaluated"], 4);
    assert_eq!(result["matched"], 2, "{done}");
    let rows = result["candidates"].as_array().unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| r["symbol"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["000001.SZ", "920001.BJ"]
    );
    for r in rows {
        let reasons = r["reasons"].as_array().unwrap();
        assert!(reasons.len() >= 2, "{r}");
        let text = serde_json::to_string(reasons).unwrap();
        assert!(text.contains("20") && text.contains("3") && text.contains("%"));
        assert_eq!(r["quote_ms"], 1795158000000_i64);
    }
    assert_eq!(invoke(dir.path(), json!({"op":"state"}))["run"], done);
}

#[test]
fn ipc_runs_model_and_market_without_any_project_pool() {
    exercise(false);
}

#[test]
#[ignore = "requires packaged Qwen model via AF_PICK_LOCAL_MODEL_DIR"]
fn packaged_qwen_interprets_chinese_and_screens_the_fixture_universe() {
    exercise(true);
}

#[test]
fn cancelled_or_interrupted_workers_cannot_overwrite_a_new_run() {
    let dir = tempfile::tempdir().unwrap();
    let db = open(dir.path()).unwrap();
    let mut run = Run {
        id: 1,
        prompt: "测试".into(),
        status: Status::Loading,
        message: String::new(),
        model: String::new(),
        source: String::new(),
        criteria: vec![],
        loaded: 0,
        total: 0,
        started_at: String::new(),
        result: None,
        error_kind: None,
    };
    let lock = RunLock::acquire(dir.path(), 1).unwrap();
    write_run(&db, &run).unwrap();
    assert_eq!(
        invoke(dir.path(), json!({"op":"state"}))["run"]["status"],
        "loading"
    );
    assert_eq!(
        invoke(dir.path(), json!({"op":"cancel","runId":1}))["status"],
        "cancelled"
    );
    assert!(edit_running(dir.path(), 1, |r| r.status = Status::Done).is_err());
    run.id = 2;
    write_run(&db, &run).unwrap();
    drop(lock);
    assert_eq!(
        invoke(dir.path(), json!({"op":"state"}))["run"]["status"],
        "error"
    );
    assert!(edit_running(dir.path(), 1, |r| r.status = Status::Done).is_err());
}

#[test]
fn preferences_and_offline_boundary_do_not_require_a_watchlist() {
    let dir = tempfile::tempdir().unwrap();
    let state = invoke(
        dir.path(),
        json!({"op":"save","provider":"compatible","model":"","base":"https://example.org/v1","market":"official"}),
    );
    assert!(state["source"].as_str().unwrap().contains("同花顺"));
    assert!(
        call(
            dir.path(),
            &json!({"op":"start","prompt":"最新价大于10元"}),
            true
        )
        .unwrap_err()
        .to_string()
        .contains("模型名称")
    );
    invoke(
        dir.path(),
        json!({"op":"save","provider":"compatible","model":"m","base":"https://example.org/v1","market":"official"}),
    );
    assert!(
        call(
            dir.path(),
            &json!({"op":"start","prompt":"最新价大于10元"}),
            true
        )
        .unwrap_err()
        .to_string()
        .contains("离线")
    );
    assert!(call(dir.path(), &json!({"op":"save","provider":"compatible","base":"http://remote.invalid/v1","model":"m"}),false).is_err());
}

#[test]
fn saved_legacy_connections_and_builtins_resolve_without_a_pool() {
    let dir = tempfile::tempdir().unwrap();
    assert!(
        invoke(dir.path(), json!({"op":"state"}))["source"]
            .as_str()
            .unwrap()
            .contains("东方财富")
    );
    for (alias, market) in [("custom", "mcp"), ("official", "hithink_mcp")] {
        let saved = invoke(
            dir.path(),
            json!({"op":"save","market":alias,"marketUrl":"http://localhost:9000/mcp","marketAuth":"bearer"}),
        );
        assert_eq!(saved["settings"]["market"], market);
        if alias == "custom" {
            assert_eq!(saved["settings"]["marketUrl"], "http://localhost:9000/mcp");
        }
    }
    for (kind, label) in [("eastmoney", "东方财富"), ("tencent", "腾讯财经")] {
        let saved = invoke(dir.path(), json!({"op":"save","market":kind}));
        assert_eq!(saved["source"], label);
        assert_eq!(saved["settings"]["marketProfile"], "");
    }
    assert!(
        call(
            dir.path(),
            &json!({"op":"save","market":"mcp","marketProfile":"不存在"}),
            false
        )
        .is_err()
    );
}

#[test]
#[ignore = "requires packaged Qwen and live public market data"]
fn packaged_qwen_screens_the_live_public_a_share_market() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let run = call(
        dir.path(),
        &json!({"op":"start","prompt":"选出最新价大于1元的股票，按成交额从高到低取前3只"}),
        false,
    )?;
    let start = Instant::now();
    let done = loop {
        let next = call(dir.path(), &json!({"op":"poll","runId":run["id"]}), false)?;
        if !matches!(next["status"].as_str(), Some("planning" | "loading")) {
            break next;
        }
        ensure!(start.elapsed() < Duration::from_secs(300), "全市场选股超时");
        std::thread::sleep(Duration::from_millis(300));
    };
    ensure!(done["status"] == "done", "{}", done["message"]);
    let result = &done["result"];
    let rows = result["candidates"].as_array().context("缺少候选记录")?;
    ensure!(
        result["total"].as_u64().is_some_and(|n| n > 3000) && rows.len() == 3,
        "全市场覆盖或排名结果异常"
    );
    for row in rows {
        ensure!(
            row["reasons"].as_array().is_some_and(|r| !r.is_empty())
                && row["quote_ms"].as_i64().is_some(),
            "缺少行情证据"
        );
    }
    println!(
        "{}",
        json!({"source":done["source"],"model":done["model"],"total":result["total"],"evaluated":result["evaluated"],
        "missing":result["missing"],"matched":result["matched"],"candidates":rows,"criteria":done["criteria"]})
    );
    Ok(())
}
