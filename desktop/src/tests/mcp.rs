use crate::{Request, dispatch, lab};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, Command, Stdio},
};
use tempfile::tempdir;

struct Fixture(Child);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn fixture(dir: &Path) -> (Fixture, String) {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/hithink_mcp_fixture.py");
    let mut fixture = Fixture(
        Command::new("/usr/bin/python3")
            .arg(script)
            .arg(dir)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut line = String::new();
    BufReader::new(fixture.0.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert!(line.starts_with("http://127.0.0.1:"));
    (fixture, line.trim_end().to_owned())
}

#[test]
fn market_mcp_selects_with_history_then_replays_the_frozen_project_without_a_server() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    let (server, endpoint) = fixture(dir);
    let imported = dispatch(
        dir,
        serde_json::from_value(json!({"action":"mcpProfiles","id":2,"body":{
            "op":"import","config":{"mcpServers":{"测试服务":{"url":endpoint}}}
        }}))
        .unwrap(),
        true,
    )
    .unwrap();
    assert_eq!(imported["payload"][0]["name"], "测试服务");
    let cfg = json!({"kind":"mcp","address":"","mcp_profile":"测试服务","adjust":"none","time":"16:30:00",
        "symbols":["600519.SH","000001.SZ"]});
    let save = serde_json::from_value(json!({"action":"save","config":cfg})).unwrap();
    let saved = dispatch(dir, save, false).unwrap();
    let cfg = &saved["view"]["config"];
    let ipc = |action: &str, mut body: Value, offline: bool| {
        body["revision"] = imported["payload"][0]["revision"].clone();
        let req: Request =
            serde_json::from_value(json!({"action":action,"config":cfg,"body":body})).unwrap();
        dispatch(dir, req, offline)
    };
    let command = |a: Value| lab::command(dir, &a).unwrap();
    for action in ["mcpDiscover", "mcpSnapshot", "mcpCall", "mcpStudy"] {
        assert!(
            ipc(action, Value::Null, true)
                .unwrap_err()
                .to_string()
                .contains("离线")
        );
    }
    let mut stale = cfg.clone();
    stale["address"] = json!("https://former.example/mcp");
    let call = serde_json::from_value(json!({"action":"mcpCall","config":stale,
        "body":{"tool":"lookup_fixture_symbol","arguments":{"symbol":"600519.SH"}}}))
    .unwrap();
    assert!(
        dispatch(dir, call, false)
            .unwrap_err()
            .to_string()
            .contains("设置已更新")
    );
    assert!(ipc("mcpDiscover", json!({"publicPreset":true}), true).is_err());
    assert!(!dir.join("calls.jsonl").exists());
    let catalog = ipc("mcpDiscover", Value::Null, false).unwrap();
    assert_eq!(catalog["mcp"]["tools"].as_array().unwrap().len(), 4);
    assert_eq!(
        catalog["mcp"]["capabilities"],
        json!({"calendar":true,"history":true,"snapshot":true,"universe":true,"question":false})
    );
    let market = ipc("mcpSnapshot", Value::Null, false).unwrap();
    assert_eq!(market["mcp"]["snapshots"][0]["price"], 13.25);
    let manual = ipc(
        "mcpCall",
        json!({"tool":"lookup_fixture_symbol","arguments":{"symbol":"600519.SH"}}),
        false,
    )
    .unwrap();
    assert_eq!(
        manual["mcp"]["result"]["content"][0]["text"],
        "fixture/600519.SH"
    );
    assert!(ipc("mcpCall", json!({"tool":"absent","arguments":{}}), false).is_err());
    let runs = ipc("tick", Value::Null, false).unwrap();
    let run = &runs["view"]["runs"][0];
    assert_eq!(run["source"], "mcp");
    assert_eq!(run["mcp_profile"], "测试服务");
    assert!(run["endpoint"].is_null());
    assert_eq!(run["history_tool"], "get_a_share_prices_historical_batch");
    assert_eq!(run["picks"][0]["symbol"], "600519.SH");
    assert_eq!(run["picks"][0]["close"], 13.0);
    assert_eq!(run["picks"][0]["previous_high"], 10.0);
    assert_eq!(run["picks"][0]["average_volume"], 100.0);
    let before = command(json!({"op":"data.state"}));
    fs::write(dir.join("reject-history"), "").unwrap();
    assert!(ipc("mcpStudy", Value::Null, false).is_err());
    assert_eq!(command(json!({"op":"data.state"})), before);
    fs::remove_file(dir.join("reject-history")).unwrap();
    let captured = ipc("mcpStudy", Value::Null, false).unwrap();
    let mcp = &captured["mcp"];
    let project = &mcp["project"];
    let dataset = &mcp["dataset"];
    let days = dataset["days"].as_array().unwrap();
    assert_eq!(days.len(), 60);
    assert_eq!(dataset["source"], "mcp");
    assert_eq!(dataset["mcp_profile"], "测试服务");
    assert!(dataset["endpoint"].is_null());
    assert_eq!(dataset["coverage"]["valid"], 120);
    assert_eq!(dataset["ohlc"], true);
    assert_eq!(project["dataset"], dataset["id"]);
    assert_ne!(project["id"], before["active"]["id"]);
    crate::market_mcp::import(
        dir,
        &json!({"mcpServers":{"测试服务":{"url":"https://unavailable.example.invalid/mcp"}}}),
    )
    .unwrap();
    let stale_call = ipc(
        "mcpCall",
        json!({"tool":"lookup_fixture_symbol","arguments":{"symbol":"600519.SH"}}),
        false,
    )
    .unwrap_err();
    assert!(format!("{stale_call:#}").contains("配置"), "{stale_call:#}");
    drop(server);

    let end = days.last().unwrap();
    let bars =
        command(json!({"op":"data.bars","dataset":dataset["id"],"symbol":"600519.SH","limit":1}));
    assert_eq!(bars["rows"][0]["date"], *end);
    assert_eq!(bars["rows"][0]["raw"]["close_price"], 13.0);
    assert_eq!(bars["rows"][0]["low"], 8.5);
    let ctx = json!({"dataset":dataset["id"],"pool":project["pool"],"strategy":project["strategy"],
        "project":project["id"],"start":days[days.len()-20],"end":end,"coverage":"strict"});
    let session = command(json!({"op":"chat.create","project":project["id"],"name":"行情复盘"}));
    let proposal = command(json!({"op":"chat.ask","id":session["id"],"context":ctx,
        "text":"用这个股票池回放最近 20 个交易日，解释最后一天的入选结果"}));
    let trial = command(json!({"op":"chat.execute","id":session["id"],"message":proposal["id"]}));
    let result = command(json!({"op":"engine.artifact","id":trial["id"],"node":"explain"}));
    assert_eq!(result["source"], "mcp");
    assert_eq!(result["rows"][0]["symbol"], "600519.SH");
    assert_eq!(result["rows"][0]["conditions"][0]["actual"], 13.0);
    assert_eq!(result["rows"][0]["conditions"][1]["threshold"], 200.0);
    let draft = command(
        json!({"op":"flow.draft.save","project":project["id"],"name":"离线复跑","plan":proposal["plan"]}),
    );
    let version = command(json!({"op":"flow.publish","id":draft["id"],"trial":trial["id"]}));
    let rerun = command(json!({"op":"flow.run","project":project["id"],"version":version["id"]}));
    let replay = command(json!({"op":"engine.artifact","id":rerun["id"],"node":"explain"}));
    assert_eq!(
        replay["rows"][0]["conditions"],
        result["rows"][0]["conditions"]
    );
    assert_eq!(replay["context"]["dataset"], dataset["id"]);
}

#[test]
#[ignore = "online smoke check, only reads the anonymous official tool directory"]
fn discover_official_public_market_tools_before_configuring_a_key() {
    let dir = tempdir().unwrap();
    let req = serde_json::from_value(json!({"action":"mcpDiscover","body":{"publicPreset":true}}))
        .unwrap();
    let reply = dispatch(dir.path(), req, false).unwrap();
    let catalog = &reply["mcp"];
    let tools = catalog["tools"].as_array().unwrap();
    println!(
        "Official public catalog: MCP {}, {} tools, market capabilities {}",
        catalog["protocol_version"],
        tools.len(),
        catalog["capabilities"]
    );
    for tool in tools
        .iter()
        .filter_map(|t| t["name"].as_str())
        .filter(|n| n.contains("prices_") || n.contains("calendar_trading"))
    {
        println!("  {tool}");
    }
    assert_eq!(
        catalog["capabilities"],
        json!({"calendar":true,"history":true,"snapshot":true,"universe":true,"question":false})
    );
    assert!(
        crate::store::Store::open(dir.path())
            .unwrap()
            .config()
            .unwrap()
            .is_none()
    );
}
