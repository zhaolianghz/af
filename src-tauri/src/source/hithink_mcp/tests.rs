use super::*;
use crate::model::{Config, LOOKBACK, recent_sessions};
use crate::source::{account, tests::server};

fn day() -> Date {
    "2026-11-20".parse().unwrap()
}

fn millis(date: Date) -> i64 {
    date.and_hms_opt(0, 0, 0)
        .unwrap()
        .and_local_timezone(shanghai())
        .unwrap()
        .timestamp_millis()
}

fn bar(date: Date) -> Value {
    json!({"date_ms":millis(date),"open_price":9.64,"high_price":11.02,"low_price":9.62,
        "close_price":10.38,"volume":12043,"turnover":123522.02})
}

fn schema(name: &str) -> Value {
    let mut properties = json!({});
    let mut required = Vec::new();
    if name == BATCH || name == SINGLE {
        let code = if name == BATCH { "thscodes" } else { "thscode" };
        properties[code] = json!({"type":"string"});
        properties["interval"] = json!({"enum":["1d"]});
        properties["adjust"] =
            json!({"anyOf":[{"enum":["none", "forward", "backward"]},{"type":"null"}]});
        properties["start"] = json!({"type":"integer"});
        properties["end"] = json!({"type":"integer"});
        required.extend([code, "interval", "start", "end"]);
    } else if name == SNAPSHOT {
        properties["thscodes"] = json!({"type":"string"});
    }
    json!({"name":name, "inputSchema":{"type":"object", "properties":properties, "required":required}})
}

fn session(tools: Vec<Value>, calls: Vec<Value>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    server(session_replies(tools, calls))
}

fn session_replies(tools: Vec<Value>, calls: Vec<Value>) -> Vec<Value> {
    let mut replies = vec![
        json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26",
            "serverInfo":{"name":"fixture","version":"1"},"capabilities":{"tools":{}}}}),
        Value::Null,
        json!({"jsonrpc":"2.0","id":2,"result":{"tools":tools}}),
    ];
    replies.extend(
        calls
            .into_iter()
            .enumerate()
            .map(|(i, result)| json!({"jsonrpc":"2.0","id":i+3,"result":result})),
    );
    replies
}

fn fixture_source(cfg: &Config) -> Source<'_> {
    Source::with_key(cfg, Some("fixture-market-credential".into()))
}

fn text_json(payload: Value) -> Value {
    json!({"content":[{"type":"text","text":payload.to_string()}]})
}

fn tool_calls(requests: &[String]) -> Vec<(&str, Value)> {
    requests
        .iter()
        .filter_map(|request| {
            let message: Value = serde_json::from_str(request.lines().last()?).ok()?;
            (message["method"] == "tools/call").then_some((request.as_str(), message))
        })
        .collect()
}

#[test]
fn endpoint_and_key_identity_preserve_legacy_sources_and_isolate_custom_auth() {
    assert_eq!(Config::default().kind, Kind::Tencent);
    let mut old = serde_json::to_value(Config {
        kind: Kind::Hithink,
        ..Config::default()
    })
    .unwrap();
    assert!(old.get("mcp_auth").is_none());
    let rest: Config = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(rest.mcp_auth, McpAuth::XApiKey);
    old["kind"] = json!("hithink_mcp");
    old["address"] = json!("https://other.example/custom");
    old["mcp_auth"] = json!("bearer");
    let mut official: Config = serde_json::from_value(old).unwrap();
    official.normalize().unwrap();
    assert_eq!(
        official.mcp_url(),
        Some("https://fuyao.aicubes.cn/mcp/a-share")
    );
    assert!(official.address.is_empty());
    assert_eq!(account(&official), account(&rest));
    assert_eq!(official.mcp_auth, McpAuth::XApiKey);

    let mut custom = Config {
        kind: Kind::Mcp,
        ..Config::default()
    };
    for bad in [
        "https://me:test@example.test/a",
        "https://example.test/a?q=x",
        "https://example.test/a#fragment",
        "http://example.test/a",
        "file:///tmp/market",
        "http://localhost.example.test/a",
    ] {
        custom.address = bad.to_owned();
        assert!(custom.normalize().is_err(), "{bad}");
    }
    for good in [
        "https://example.test/a",
        "http://localhost:8080/a",
        "http://[::1]:8123/a",
        "http://127.1.2.3/a",
    ] {
        custom.address = good.to_owned();
        custom.normalize().unwrap();
        assert_eq!(custom.mcp_url(), Some(good));
    }
    custom.address = official.mcp_url().unwrap().into();
    custom.normalize().unwrap();
    let account_x = account(&custom).into_owned();
    assert_ne!(account_x, account(&official));
    let source = custom.source_id();
    let scope = custom.scope();
    assert_eq!(source, json!(["mcp", custom.address, "none"]).to_string());
    custom.mcp_auth = McpAuth::Bearer;
    assert_ne!(account_x, account(&custom));
    assert_eq!(
        custom.source_id(),
        json!(["mcp", custom.address, "none", "bearer"]).to_string()
    );
    assert_ne!(custom.scope(), scope);
    let http = Config {
        kind: Kind::Http,
        ..custom.clone()
    };
    assert_eq!(account(&http), http.address);
    assert_ne!(account(&http), account(&custom));
    for kind in [Kind::Hithink, Kind::HithinkMcp, Kind::Http, Kind::Cli] {
        let cfg = Config {
            kind,
            ..custom.clone()
        };
        assert_eq!(
            cfg.source_id(),
            json!([cfg.kind, cfg.address, cfg.adjust]).to_string()
        );
    }
}

#[test]
fn switching_custom_auth_refetches_calendar_and_daily_bars_for_the_same_screen() {
    let dates = std::iter::successors(Some(day()), Date::pred_opt)
        .filter(|d| chrono::Datelike::weekday(d).number_from_monday() <= 5)
        .take(LOOKBACK + 1)
        .collect::<Vec<_>>();
    let calendar = text_json(
        json!({"item":dates.iter().map(|d| json!({"date_ms":millis(*d)})).collect::<Vec<_>>()}),
    );
    let history = |close: f64| {
        let rows = dates
            .iter()
            .map(|d| {
                let mut row = bar(*d);
                row["close_price"] = json!(close);
                row
            })
            .collect::<Vec<_>>();
        text_json(
            json!({"interval":"1d","adjust":"none","item":[{"thscode":"600519.SH","item":rows}]}),
        )
    };
    let mut replies = Vec::new();
    for close in [10.0, 11.0] {
        replies.extend(session_replies(
            vec![schema(CALENDAR)],
            vec![calendar.clone()],
        ));
        replies.extend(session_replies(vec![schema(BATCH)], vec![history(close)]));
    }
    let (url, requests) = server(replies);
    let mut cfg = Config {
        kind: Kind::Mcp,
        address: format!("{url}/mcp"),
        symbols: vec!["600519.SH".into()],
        ..Config::default()
    };
    let now = "2026-11-20T08:31:00Z".parse().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let mut store = crate::store::Store::open(tmp.path()).unwrap();
    for mode in [McpAuth::XApiKey, McpAuth::Bearer] {
        cfg.mcp_auth = mode;
        store.save(cfg.clone(), "").unwrap();
        assert!(store.tick(now).unwrap().contains("筛选完成"));
        assert!(store.tick(now).unwrap().contains("已完成"));
    }
    let runs = store.view().unwrap()["runs"].as_array().unwrap().clone();
    assert_eq!(runs.len(), 2);
    for (run, close) in runs.iter().zip([11.0, 10.0]) {
        assert_eq!(run["history_tool"], BATCH);
        let review = store.review(run["id"].as_i64().unwrap()).unwrap();
        assert_eq!(review["metrics"][0]["close"], close);
    }
    let requests = requests.join().unwrap();
    let calls = tool_calls(&requests);
    let names: Vec<_> = calls
        .iter()
        .map(|(_, msg)| msg["params"]["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, [CALENDAR, BATCH, CALENDAR, BATCH]);
}

#[test]
fn discovery_is_anonymous_and_only_legacy_rest_requires_a_local_key() {
    let (url, requests) = session(vec![schema(CALENDAR), schema(SNAPSHOT)], vec![]);
    let cfg = Config {
        kind: Kind::Mcp,
        address: url,
        ..Config::default()
    };
    let catalog = Source::with_key(&cfg, None).mcp_catalog().unwrap();
    assert_eq!(
        catalog["capabilities"],
        json!({"calendar":true,"history":false,"snapshot":true,"universe":false,"question":false})
    );
    for request in requests.join().unwrap() {
        let headers = request.to_ascii_lowercase();
        assert!(!headers.contains("x-api-key:") && !headers.contains("authorization:"));
    }
    for kind in [
        Kind::Eastmoney,
        Kind::Tencent,
        Kind::HithinkMcp,
        Kind::TdxMcp,
    ] {
        let cfg = Config {
            kind,
            ..Config::default()
        };
        Source::with_key(&cfg, None).require_market_key().unwrap();
    }
    let legacy = Config {
        kind: Kind::Hithink,
        ..Config::default()
    };
    assert!(
        Source::with_key(&legacy, None)
            .require_market_key()
            .is_err()
    );
}

#[test]
fn single_history_without_batch_uses_the_negotiated_contract_and_keeps_raw_shares() {
    let when = day();
    let payload = json!({"code":0,"data":{"timestamp":millis(when),"item":[bar(when)]}});
    let (url, requests) = session(
        vec![schema(SINGLE)],
        vec![
            json!({"content":[],"structuredContent":{"result":payload}}),
            text_json(payload),
        ],
    );
    let cfg = Config {
        kind: Kind::Mcp,
        address: url,
        mcp_auth: McpAuth::Bearer,
        adjust: "backward".into(),
        symbols: vec!["000001.SZ".into(), "600519.SH".into()],
        ..Config::default()
    };
    let result = fixture_source(&cfg).bars(when, when).unwrap();
    assert_eq!(result.mcp_history_tool, Some(SINGLE));
    for s in &cfg.symbols {
        assert_eq!(result.series[s][&when].volume, 12043.);
        assert_eq!(result.mcp_rows[s][&when], bar(when));
    }
    let requests = requests.join().unwrap();
    let calls = tool_calls(&requests);
    assert_eq!(calls.len(), 2);
    for (symbol, (request, msg)) in cfg.symbols.iter().zip(calls) {
        assert!(
            request
                .to_ascii_lowercase()
                .contains("authorization: bearer fixture-market-credential")
        );
        assert!(!request.to_ascii_lowercase().contains("x-api-key:"));
        assert_eq!(msg["params"]["name"], SINGLE);
        assert_eq!(
            msg["params"]["arguments"],
            json!({"thscode":symbol, "interval":"1d",
            "adjust":"backward","start":millis(when),"end":millis(when)+86_399_999})
        );
    }
}

#[test]
fn batch_history_chunks_and_reports_business_errors_without_switching_sources() {
    let when = day();
    let symbols = (0..11).map(|i| format!("{i:06}.SZ")).collect::<Vec<_>>();
    let group = |s: &String| json!({"thscode":s,"item":[bar(when)]});
    let success = |syms: &[String]| {
        text_json(json!({"code":0,"data":{"interval":"1d","adjust":"forward",
        "item":syms.iter().map(group).collect::<Vec<_>>()}}))
    };
    let (url, requests) = session(
        vec![schema(SINGLE), schema(BATCH)],
        vec![success(&symbols[..10]), success(&symbols[10..])],
    );
    let cfg = Config {
        kind: Kind::Mcp,
        address: url,
        adjust: "forward".into(),
        symbols: symbols.clone(),
        ..Config::default()
    };
    let data = fixture_source(&cfg).bars(when, when).unwrap();
    assert_eq!(data.mcp_history_tool, Some(BATCH));
    assert_eq!(data.series.len(), 11);
    let requests = requests.join().unwrap();
    let calls = tool_calls(&requests);
    assert_eq!(calls.len(), 2);
    for (chunk, (request, msg)) in symbols.chunks(10).zip(calls) {
        assert!(
            request
                .to_ascii_lowercase()
                .contains("x-api-key: fixture-market-credential")
        );
        assert_eq!(msg["params"]["name"], BATCH);
        assert_eq!(msg["params"]["arguments"]["thscodes"], chunk.join(","));
    }

    let failed = text_json(json!({"code":2002,"data":null}));
    let (url, _requests) = session(vec![schema(BATCH), schema(SINGLE)], vec![failed]);
    let cfg = Config {
        address: url,
        ..cfg
    };
    let result = fixture_source(&cfg).bars(when, when);
    assert!(format!("{:#}", result.err().unwrap()).contains("2002"));

    let denied = json!({"isError":true,"content":[{"type":"text",
        "text":"历史行情权限不足 · fixture-market-credential"}]});
    let (url, requests) = session(vec![schema(SINGLE)], vec![denied]);
    let cfg = Config {
        address: url,
        ..cfg
    };
    let denied = fixture_source(&cfg)
        .bars(when, when)
        .err()
        .unwrap()
        .to_string();
    assert!(denied.contains("历史行情权限不足"));
    assert!(!denied.contains("fixture-market-credential"));
    assert_eq!(tool_calls(&requests.join().unwrap()).len(), 1);
}

#[test]
fn typed_market_arguments_require_disclosed_fields_and_compatible_types_and_enums() {
    let args = history_args(BATCH, &Config::default().symbols, "backward", 1, 2);
    let mut tool = schema(BATCH);
    let check = |t: &Value| check_arguments(&json!({"tools":[t]}), BATCH, &args);
    check(&tool).unwrap();
    tool["inputSchema"]["properties"]["start"]["type"] = json!("string");
    assert!(check(&tool).is_err());
    tool["inputSchema"]["properties"]["start"] =
        json!({"oneOf":[{"type":"number"},{"type":"integer"}]});
    assert!(check(&tool).is_err());
    tool = schema(BATCH);
    tool["inputSchema"]["properties"]["adjust"] = json!({"enum":["none","forward"]});
    assert!(check(&tool).is_err());
    tool = schema(BATCH);
    tool["inputSchema"]["required"] = json!(["extra"]);
    assert!(check(&tool).is_err());
    tool = schema(BATCH);
    tool["inputSchema"]["properties"]
        .as_object_mut()
        .unwrap()
        .remove("adjust");
    assert!(check(&tool).is_err());
    assert!(check_arguments(&json!({"tools":[]}), BATCH, &args).is_err());
}

#[test]
fn structured_and_text_results_require_one_unambiguous_business_success() {
    let payload = json!({"item":[]});
    let envelope = json!({"code":0,"data":payload});
    for wire in [
        text_json(payload.clone()),
        text_json(envelope.clone()),
        json!({"content":[],"structuredContent":envelope}),
        json!({"content":[],"structuredContent":{"result":envelope.to_string()}}),
    ] {
        assert_eq!(provider_payload(SINGLE, wire).unwrap(), payload);
    }
    let detail = json!({"isError":true,"content":[{"type":"text","text":
        format!("\n历史行情权限不足{}\n", "字".repeat(220))}]});
    let reason = provider_payload(SINGLE, detail).unwrap_err().to_string();
    assert!(reason.contains("历史行情权限不足"));
    assert!(!reason.contains('\n'));
    assert!(!reason.contains(&"字".repeat(200)));
    for wire in [
        json!({"isError":true,"content":[]}),
        json!({"content":[{"type":"text","text":"invalid"}]}),
        json!({"structuredContent":{"code":2003,"data":null},"content":text_json(payload.clone())["content"]}),
        text_json(json!({"code":2003,"data":null})),
        text_json(json!({"code":0})),
        text_json(json!({"code":0,"data":null})),
        json!({"content":[
            {"type":"text","text":"{}"},{"type":"text","text":"{}"}]}),
    ] {
        assert!(provider_payload(SINGLE, wire).is_err());
    }
}

#[test]
fn missing_duplicate_mismatched_or_out_of_window_history_cannot_become_bars() {
    let when = day();
    let s = "600519.SH";
    let symbols = vec![s.to_string()];
    let batch = |groups: Value| json!({"interval":"1d","adjust":"none","item":groups});
    let group = |code: &str, rows: Value| json!({"thscode":code,"item":rows});
    let mut foreign_row = bar(when);
    foreign_row["thscode"] = json!("000001.SZ");
    let mut bad_ohlc = bar(when);
    bad_ohlc["low_price"] = json!(10.71);
    for payload in [
        batch(json!([])),
        batch(json!([group(s, json!([]))])),
        batch(json!([group("000001.SZ", json!([bar(when)]))])),
        batch(json!([group(s, json!([bar(when), bar(when)]))])),
        batch(json!([
            group(s, json!([bar(when)])),
            group(s, json!([bar(when)]))
        ])),
        batch(json!([group(s, json!([bar(when.succ_opt().unwrap())]))])),
        batch(json!([group(s, json!([foreign_row]))])),
        batch(json!([group(s, json!([bad_ohlc]))])),
        json!({"interval":"1d","adjust":"forward","item":[]}),
        json!({"interval":"1w","adjust":"none","item":[]}),
    ] {
        assert!(
            collect_history(
                &mut MarketData::default(),
                payload,
                BATCH,
                &symbols,
                "none",
                when,
                when
            )
            .is_err()
        );
    }
    for bad in [
        json!({"thscode":"000001.SZ","item":[bar(when)]}),
        json!({"timestamp":null,"item":[]}),
        json!({"item":[{"date_ms":millis(when)}]}),
    ] {
        assert!(
            collect_history(
                &mut MarketData::default(),
                bad,
                SINGLE,
                &symbols,
                "none",
                when,
                when
            )
            .is_err()
        );
    }
}

#[test]
fn snapshot_uses_provider_time_and_share_units_and_keeps_missing_names_absent() {
    let symbols = vec!["000001.SZ".to_string(), "600519.SH".to_string()];
    let first = json!({"thscode":symbols[0],"last_price":10.38,"price_change_ratio_pct":1.72,
        "volume":12043,"turnover":123522.02});
    let second = json!({"thscode":symbols[1],"last_price":123.2, "name":"测试名称"});
    let rows = snapshot_rows(
        json!({"timestamp":millis(day())+123,"total":5000,"item":[second,first]}),
        &symbols,
    )
    .unwrap();
    assert_eq!(rows[0]["symbol"], symbols[0]);
    assert_eq!(rows[0]["as_of"], "2026-11-20T00:00:00.123+08:00");
    assert_eq!(rows[0]["volume"], 12043);
    assert_eq!(rows[0]["price_change_ratio_pct"], 1.72);
    assert!(rows[0].get("name").is_none());
    assert_eq!(rows[1]["name"], "测试名称");
    let timeless =
        snapshot_rows(json!({"timestamp":null,"item":[first,second]}), &symbols).unwrap();
    assert!(timeless[0].get("as_of").is_none());
    for items in [
        json!([first]),
        json!([first, first]),
        json!([first,second,
        {"thscode":"600000.SH","last_price":10}]),
        json!([first,{"thscode":symbols[1],"last_price":null}]),
    ] {
        assert!(snapshot_rows(json!({"item":items}), &symbols).is_err());
    }
}

#[test]
fn calendar_uses_shanghai_time_and_research_selects_only_mature_sessions() {
    let when = day();
    let previous = when.pred_opt().unwrap();
    let payload = json!({"item":[{"date":"20261120","date_ms":millis(when)},
        {"date_ms":millis(previous)}, {"date":"20261121"}]});
    assert_eq!(trading_days(payload, when).unwrap(), vec![previous, when]);
    assert!(
        trading_days(
            json!({"item":[{"date":"20261120","date_ms":millis(previous)}]}),
            when
        )
        .is_err()
    );
    assert!(trading_days(json!({"item":[]}), when).is_err());
    let sample: Vec<_> = (0..65)
        .map(|days| when - chrono::Duration::days(days))
        .collect();
    let before = "2026-11-20T08:29:59Z".parse().unwrap();
    let after = "2026-11-20T08:30:00Z".parse().unwrap();
    let cutoff = Config::default().time;
    assert_eq!(
        recent_sessions(&sample, before, cutoff, 60).unwrap().last(),
        Some(&previous)
    );
    let sessions = recent_sessions(&sample, after, cutoff, 60).unwrap();
    assert_eq!(sessions.len(), 60);
    assert_eq!(sessions.last(), Some(&when));
    assert!(recent_sessions(&sample[..LOOKBACK], after, cutoff, 60).is_err());
    assert_eq!(
        recent_sessions(&sample[..24], after, cutoff, 60)
            .unwrap()
            .len(),
        24
    );
}

fn universe_schema(name: &str) -> Value {
    let properties = match name {
        SNAPSHOT => {
            json!({"limit":{"type":"integer"},"offset":{"type":"integer"},"thscodes":{"type":"string"}})
        }
        "get_a_share_valuations_snapshot" => json!({"thscodes":{"type":"string"}}),
        "get_meta_tickers_list" => {
            json!({"asset_type":{"enum":["a-share"]},"limit":{"type":"integer"},"offset":{"type":"integer"}})
        }
        _ => unreachable!(),
    };
    json!({"name":name, "inputSchema":{"type":"object","properties":properties}})
}

#[test]
fn ai_universe_omits_watchlist_paginates_then_joins_valuation_batches_and_names() {
    let valuation_tool = "get_a_share_valuations_snapshot";
    let names_tool = "get_meta_tickers_list";
    let when = millis(day());
    let codes = (1..=102).map(|i| format!("{i:06}.SZ")).collect::<Vec<_>>();
    let quote_page = |range: &[String]| {
        text_json(json!({"timestamp":when,"total":102,
        "item":range.iter().map(|code| json!({"thscode":code,"last_price":13.8})).collect::<Vec<_>>()}))
    };
    let (url, requests) = session(
        [SNAPSHOT, valuation_tool, names_tool]
            .map(universe_schema)
            .to_vec(),
        vec![
            quote_page(&codes[..100]),
            quote_page(&codes[100..]),
            text_json(
                json!({"timestamp":when-123, "total":1, "item":[{"thscode":codes[99],"pe_ttm":-3.7,"name":"*ST测试"}]}),
            ),
            text_json(json!({"timestamp":null,"total":0,"item":[]})),
            text_json(
                json!({"item":[{"thscode":codes[101],"name":"测试名称","asset_type":"a-share"}]}),
            ),
        ],
    );
    let cfg = Config {
        kind: Kind::Mcp,
        address: url,
        mcp_auth: McpAuth::Bearer,
        symbols: Vec::new(),
        ..Config::default()
    };
    let result = fixture_source(&cfg)
        .ai_universe(true, &|_, _| Ok(()))
        .unwrap();
    assert_eq!((result.total, result.rows.len()), (102, 102));
    assert_eq!(result.rows[99].values["pe_ttm"], -3.7);
    assert_eq!(result.rows[99].valuation_ms, Some(when - 123));
    assert_eq!(result.rows[99].name.as_deref(), Some("*ST测试"));
    assert_eq!(result.rows[100].name, None);
    assert_eq!(result.rows[101].name.as_deref(), Some("测试名称"));
    let requests = requests.join().unwrap();
    let calls = tool_calls(&requests);
    let expected = [
        (SNAPSHOT, json!({"limit":100,"offset":0})),
        (SNAPSHOT, json!({"limit":100,"offset":100})),
        (valuation_tool, json!({"thscodes":codes[..100].join(",")})),
        (valuation_tool, json!({"thscodes":codes[100..].join(",")})),
        (
            names_tool,
            json!({"asset_type":"a-share","limit":1000,"offset":0}),
        ),
    ];
    assert_eq!(calls.len(), expected.len());
    for ((request, msg), (tool, args)) in calls.into_iter().zip(expected) {
        assert_eq!(msg["params"]["name"], tool);
        assert_eq!(msg["params"]["arguments"], args);
        assert!(
            request
                .to_ascii_lowercase()
                .contains("authorization: bearer fixture-market-credential")
        );
    }
}

#[test]
fn ai_universe_distinguishes_required_provider_errors_from_optional_missing_names() {
    let success = |total| {
        text_json(json!({"total":total,"timestamp":millis(day()),"item":[
        {"thscode":"920001.BJ","last_price":10.3}]}))
    };
    let bad = text_json(json!({"code":5002,"data":null}));
    let (url, requests) = session(
        vec![universe_schema(SNAPSHOT)],
        vec![success(101), bad.clone()],
    );
    let mut cfg = Config {
        kind: Kind::Mcp,
        address: url,
        ..Config::default()
    };
    let error = fixture_source(&cfg)
        .ai_universe(false, &|_, _| Ok(()))
        .err()
        .unwrap();
    assert!(format!("{error:#}").contains("5002"));
    assert_eq!(tool_calls(&requests.join().unwrap()).len(), 2);

    let (url, requests) = session(
        vec![
            universe_schema(SNAPSHOT),
            universe_schema("get_meta_tickers_list"),
        ],
        vec![success(1), bad],
    );
    cfg.address = url;
    let universe = fixture_source(&cfg)
        .ai_universe(false, &|_, _| Ok(()))
        .unwrap();
    assert_eq!(universe.rows.len(), 1);
    assert_eq!(universe.rows[0].name, None);
    assert_eq!(tool_calls(&requests.join().unwrap()).len(), 2);

    let (url, requests) = session(vec![universe_schema(SNAPSHOT)], vec![success(1)]);
    cfg.address = url;
    let universe = fixture_source(&cfg)
        .ai_universe(false, &|_, _| Ok(()))
        .unwrap();
    assert_eq!(universe.rows[0].symbol, "920001.BJ");
    assert_eq!(universe.rows[0].name, None);
    assert_eq!(tool_calls(&requests.join().unwrap()).len(), 1);
}

#[test]
fn ai_universe_preserves_cancellation_during_optional_name_enrichment() {
    let quote = text_json(json!({"total":1,"timestamp":millis(day()),"item":[
        {"thscode":"600000.SH","volume":10}]}));
    let (url, requests) = session(
        vec![
            universe_schema(SNAPSHOT),
            universe_schema("get_meta_tickers_list"),
        ],
        vec![quote],
    );
    let cfg = Config {
        kind: Kind::Mcp,
        address: url,
        ..Config::default()
    };
    let quote_read = std::cell::Cell::new(false);
    let result = fixture_source(&cfg).ai_universe(false, &|done, total| {
        if done == 1 && total == 1 && quote_read.replace(true) {
            anyhow::bail!("筛选已取消");
        }
        Ok(())
    });
    assert_eq!(result.err().unwrap().to_string(), "筛选已取消");
    assert_eq!(tool_calls(&requests.join().unwrap()).len(), 1);
}

#[test]
fn directory_recovers_quote_less_st_and_valuation_candidates_before_valuation_batches() {
    let names = "get_meta_tickers_list";
    let pe = "get_a_share_valuations_snapshot";
    let time = millis(day());
    let directory = text_json(json!({"item":[
        {"thscode":"920001.BJ","name":"*ST示例","asset_type":"a-share"},
        {"thscode":"000001.SZ","name":"甲","asset_type":"a-share"},
        {"thscode":"600000.SH","name":"乙","asset_type":"a-share"}
    ]}));
    let valuations = text_json(json!({"timestamp":time-100,"total":1,"item":[
        {"thscode":"920001.BJ","pe_ttm":7.0}
    ]}));
    for (quotes_present, needs_pe) in [(true, true), (false, true), (false, false)] {
        let snapshot = if quotes_present {
            text_json(json!({"total":3,"timestamp":time,"item":[
                {"thscode":"000001.SZ","last_price":10.3}, {"thscode":"600000.SH","last_price":null}
            ]}))
        } else {
            text_json(json!({"total":3,"timestamp":null,"item":[]}))
        };
        let mut tools = vec![universe_schema(SNAPSHOT), universe_schema(names)];
        let mut replies = vec![snapshot, directory.clone()];
        if needs_pe {
            tools.push(universe_schema(pe));
            replies.push(valuations.clone());
        }
        let (url, requests) = session(tools, replies);
        let cfg = Config {
            kind: Kind::Mcp,
            address: url,
            symbols: vec![],
            ..Config::default()
        };
        let universe = fixture_source(&cfg)
            .ai_universe(needs_pe, &|_, _| Ok(()))
            .unwrap();
        assert_eq!((universe.total, universe.rows.len()), (3, 3));
        assert_eq!(universe.start_ms, quotes_present.then_some(time));
        assert_eq!(universe.end_ms, universe.start_ms);
        assert_eq!(universe.rows[0].quote_ms, quotes_present.then_some(time));
        assert_eq!(universe.rows[1].quote_ms, None);
        let stock = &universe.rows[2];
        assert_eq!(stock.symbol, "920001.BJ");
        assert_eq!(stock.name.as_deref(), Some("*ST示例"));
        assert_eq!(stock.values.get("pe_ttm").copied(), needs_pe.then_some(7.0));
        assert!(!stock.values.contains_key("last_price"));
        assert_eq!(
            (stock.quote_ms, stock.valuation_ms),
            (None, needs_pe.then_some(time - 100))
        );
        let requests = requests.join().unwrap();
        let calls = tool_calls(&requests);
        assert_eq!(calls.len(), if needs_pe { 3 } else { 2 });
        assert_eq!(calls[0].1["params"]["name"], SNAPSHOT);
        assert_eq!(calls[1].1["params"]["name"], names);
        if needs_pe {
            assert_eq!(
                calls[2].1["params"]["arguments"]["thscodes"],
                "000001.SZ,600000.SH,920001.BJ"
            );
        }
    }
}

#[test]
fn sparse_quotes_without_a_directory_keep_known_identities_and_fail_if_none_remain() {
    let pe = "get_a_share_valuations_snapshot";
    let time = millis(day());
    let quote_id = text_json(json!({"total":3,"timestamp":null,"item":[
        {"thscode":"000001.SZ","name":"*ST测试","last_price":null}
    ]}));
    let quotes_empty = text_json(json!({"total":3,"timestamp":null,"item":[]}));
    let valuation = text_json(json!({"total":1,"timestamp":time,"item":[
        {"thscode":"000001.SZ","pe_ttm":5.5}
    ]}));
    let (url, requests) = session(
        [SNAPSHOT, pe].map(universe_schema).to_vec(),
        vec![quote_id, valuation],
    );
    let mut cfg = Config {
        kind: Kind::Mcp,
        address: url,
        ..Config::default()
    };
    let universe = fixture_source(&cfg)
        .ai_universe(true, &|_, _| Ok(()))
        .unwrap();
    assert_eq!((universe.total, universe.rows.len()), (3, 1));
    assert_eq!(universe.start_ms, None);
    assert_eq!(universe.rows[0].name.as_deref(), Some("*ST测试"));
    assert_eq!(universe.rows[0].values["pe_ttm"], 5.5);
    assert_eq!(tool_calls(&requests.join().unwrap()).len(), 2);

    let (url, requests) = session(vec![universe_schema(SNAPSHOT)], vec![quotes_empty]);
    cfg.address = url;
    let error = fixture_source(&cfg)
        .ai_universe(false, &|_, _| Ok(()))
        .err()
        .unwrap();
    assert!(format!("{error:#}").contains("无法从代码目录恢复股票身份"));
    assert_eq!(tool_calls(&requests.join().unwrap()).len(), 1);
}

#[test]
fn directory_recovery_reads_all_metadata_pages_for_an_empty_quote_feed() {
    let names = "get_meta_tickers_list";
    let codes: Vec<_> = (1..=1001)
        .map(|i| json!({"thscode":format!("{i:06}.SZ"),"name":format!("股票{i}")}))
        .collect();
    let empty_page = text_json(json!({"total":1001,"timestamp":null,"item":[]}));
    let mut replies = vec![empty_page; 11];
    replies.push(text_json(json!({"item":codes[..1000]})));
    replies.push(text_json(json!({"item":codes[1000..]})));
    let (url, requests) = session([SNAPSHOT, names].map(universe_schema).to_vec(), replies);
    let cfg = Config {
        kind: Kind::Mcp,
        address: url,
        ..Config::default()
    };
    let universe = fixture_source(&cfg)
        .ai_universe(false, &|_, _| Ok(()))
        .unwrap();
    assert_eq!((universe.total, universe.rows.len()), (1001, 1001));
    assert!(
        universe
            .rows
            .iter()
            .all(|r| r.quote_ms.is_none() && r.values.is_empty())
    );
    assert_eq!(
        universe.rows.last().unwrap().name.as_deref(),
        Some("股票1001")
    );
    let requests = requests.join().unwrap();
    let calls = tool_calls(&requests);
    assert_eq!(calls.len(), 13);
    assert_eq!(calls[11].1["params"]["arguments"]["offset"], 0);
    assert_eq!(calls[12].1["params"]["arguments"]["offset"], 1000);
}
