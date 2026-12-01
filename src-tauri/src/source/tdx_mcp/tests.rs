use super::*;
use crate::{
    model::{Config, Kind},
    source::tests::server,
};

fn tool(name: &str, properties: Value, required: &[&str]) -> Value {
    json!({"name":name,"inputSchema":{"type":"object","properties":properties,"required":required}})
}

fn local_tools() -> Vec<Value> {
    vec![
        tool(
            STOCK_LIST,
            json!({"market":{"type":"integer"}}),
            &["market"],
        ),
        tool(
            CALENDAR,
            json!({"market":{"type":"string"},"start_time":{"type":"string"},"end_time":{"type":"string"}}),
            &["market", "start_time", "end_time"],
        ),
        tool(
            KLINE,
            json!({"stock_list":{"type":"array","items":{}},"period":{"type":"string"},"count":{"type":"integer"},
            "start_time":{"type":"string"},"end_time":{"type":"string"},"dividend_type":{"type":"string"},
            "field_list":{"type":"array","items":{}},"fill_data":{"type":"boolean"}}),
            &["stock_list"],
        ),
        tool(
            STOCK_INFO,
            json!({"stock_code":{"type":"string"}}),
            &["stock_code"],
        ),
        tool(
            SNAPSHOT,
            json!({"stock_code":{"type":"string"}}),
            &["stock_code"],
        ),
    ]
}

fn result(data: Value) -> Value {
    json!({"content":[{"type":"text","text":json!({"success":true,"data":data}).to_string()}]})
}

fn fixture_server(
    tools: Vec<Value>,
    results: Vec<Value>,
) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let mut replies = vec![
        json!({"jsonrpc":"2.0","result":{"protocolVersion":"2025-03-26","serverInfo":{"name":"fixture","version":"1"},
            "capabilities":{"tools":{}}}}),
        Value::Null,
        json!({"jsonrpc":"2.0","result":{"tools":tools}}),
    ];
    replies.extend(
        results
            .into_iter()
            .map(|result| json!({"jsonrpc":"2.0","result":result})),
    );
    server(replies)
}

fn fixture(
    cfg: &Config,
    tools: Vec<Value>,
    results: Vec<Value>,
) -> (Source<'_>, std::thread::JoinHandle<Vec<String>>) {
    let (url, handle) = fixture_server(tools, results);
    let mut source = Source::with_key(cfg, None);
    source.profile = Some(json!({"transport":"http","url":url,"headers":{}}));
    (source, handle)
}

#[test]
fn local_terminal_reads_the_complete_three_exchange_directory_and_only_dated_unadjusted_bars() {
    let as_of: Date = "2026-11-22".parse().unwrap();
    let previous = "2026-11-19";
    let day = "2026-11-20";
    let tools = local_tools();
    let config = Config {
        kind: Kind::TdxMcp,
        ..Config::default()
    };
    let (source, requests) = fixture(
        &config,
        tools,
        vec![
            result(json!([20261119, "20261120"])),
            result(json!([
                "000001.SZ",
                "600519.SH",
                "000001.SH",
                "510300.SH",
                "200012.SZ"
            ])),
            result(json!(["920001.BJ", "899050.BJ", "430300.BJ", "832566.BJ"])),
            // The SDK can wrap the tool's serialized JSON in structuredContent.result.
            json!({"content":[],"structuredContent":{"result":json!({"success":true,"data":{
            "000001.SZ":[{"date":previous,"Close":"10.0","ForwardFactor":"1.2"},
                {"date":day,"Close":"10.5","Open":10.1,"High":10.7,"Low":9.9,"Volume":300217,"Amount":"315.05","ForwardFactor":1.2}],
            "600519.SH":[{"date":previous,"Close":1600,"ForwardFactor":1.1},{"date":day,"Close":1550,"Volume":225000,"ForwardFactor":1.15}]
        }}).to_string()}}),
            result(json!({"ErrorId":"0","Name":"平安银行"})),
            result(json!({"ErrorId":"0","Name":"贵州茅台"})),
            result(json!({"ErrorId":"0","Name":"纬达光电"})),
        ],
    );
    let progress = std::cell::RefCell::new(Vec::new());
    let u = source
        .with_market_session(|session| {
            let catalog = session.discover()?;
            assert!(has_universe_tools(&catalog));
            local_universe(session, &catalog, as_of, true, &|done, total| {
                progress.borrow_mut().push((done, total));
                Ok(())
            })
        })
        .unwrap();
    assert_eq!((u.total, u.rows.len()), (3, 3));
    assert_eq!(u.rows[0].symbol, "000001.SZ");
    assert_eq!(u.rows[0].name.as_deref(), Some("平安银行"));
    assert_eq!(u.rows[0].values["last_price"], 10.5);
    assert_eq!(u.rows[0].values["price_change_ratio_pct"], 5.);
    assert_eq!(u.rows[0].values["turnover"], 3_150_500.);
    assert_eq!(u.rows[0].values["volume"], 300_217.);
    let stamp = day
        .parse::<Date>()
        .unwrap()
        .and_hms_opt(15, 0, 0)
        .unwrap()
        .and_local_timezone(shanghai())
        .unwrap()
        .timestamp_millis();
    assert_eq!((u.start_ms, u.end_ms), (Some(stamp), Some(stamp)));
    assert_eq!(u.rows[1].quote_ms, Some(stamp));
    assert!(!u.rows[1].values.contains_key("prev_price"));
    assert_eq!(u.rows[2].quote_ms, None);
    assert!(u.rows[2].values.is_empty());
    assert_eq!(progress.borrow().last(), Some(&(3, 3)));
    let calls = requests
        .join()
        .unwrap()
        .into_iter()
        .filter_map(|s| {
            let message: Value = serde_json::from_str(s.lines().last()?).ok()?;
            (message["method"] == "tools/call").then(|| message["params"].clone())
        })
        .collect::<Vec<_>>();
    assert_eq!(
        calls
            .iter()
            .map(|c| c["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            CALENDAR, STOCK_LIST, STOCK_LIST, KLINE, STOCK_INFO, STOCK_INFO, STOCK_INFO
        ]
    );
    assert_eq!(calls[1]["arguments"], json!({"market":0}));
    assert_eq!(calls[2]["arguments"], json!({"market":3}));
    assert_eq!(
        calls[3]["arguments"]["stock_list"],
        json!(["000001.SZ", "600519.SH", "920001.BJ"])
    );
    assert_eq!(calls[3]["arguments"]["dividend_type"], "none");
    assert_eq!(calls[3]["arguments"]["fill_data"], false);
    assert_eq!(calls[3]["arguments"]["start_time"], "20261119");
    assert_eq!(calls[3]["arguments"]["end_time"], "20261120");
}

#[test]
fn single_combined_directory_traverses_every_batch_with_no_name_lookups_for_price_screens() {
    let config = Config {
        kind: Kind::TdxMcp,
        ..Config::default()
    };
    let today = Utc::now().with_timezone(&shanghai()).date_naive();
    let day = (today - Days::new(3)).format("%Y-%m-%d").to_string();
    let previous = (today - Days::new(4)).format("%Y-%m-%d").to_string();
    let mut list: Vec<_> = (1..=101).map(|i| format!("{i:06}.SZ")).collect();
    list.extend(["600000.SH".into(), "920001.BJ".into()]);
    let (source, handle) = fixture(
        &config,
        local_tools(),
        vec![
            result(json!([previous, day])),
            result(json!(list)),
            result(json!({"000001.SZ":[{"date":day,"Close":"6","Volume":"300"}]})),
            result(json!({"920001.BJ":[{"date":day,"Close":3.5,"Volume":1500}]})),
        ],
    );
    let steps = std::cell::RefCell::new(Vec::new());
    let universe = source
        .ai_universe(false, &|done, total| {
            steps.borrow_mut().push((done, total));
            Ok(())
        })
        .unwrap();
    assert_eq!((universe.rows.len(), universe.total), (103, 103));
    assert_eq!(
        universe
            .rows
            .iter()
            .filter(|r| r.quote_ms.is_some())
            .count(),
        2
    );
    assert!(steps.borrow().contains(&(100, 103)));
    assert_eq!(steps.borrow().last(), Some(&(103, 103)));
    let messages = handle.join().unwrap();
    assert_eq!(
        messages
            .iter()
            .filter(|m| m.contains("\"name\":\"tdx_stock_list\""))
            .count(),
        1
    );
    assert_eq!(
        messages
            .iter()
            .filter(|m| m.contains("\"name\":\"tdx_kline\""))
            .count(),
        2
    );
    assert!(
        !messages
            .iter()
            .any(|m| m.contains("\"name\":\"tdx_stock_info\""))
    );
}

#[test]
fn official_single_instrument_query_cannot_become_a_market_wide_screen() {
    let config = Config {
        kind: Kind::TdxMcp,
        ..Config::default()
    };
    let wenda = tool(
        WENDA,
        json!({"question":{"type":"string","minLength":1},"range":{"type":"string","default":"AG"},
        "page":{"anyOf":[{"type":"string"},{"type":"number"}],"default":"1"},
        "size":{"anyOf":[{"type":"string"},{"type":"number"}],"default":"10"}}),
        &["question"],
    );
    let (source, requests) = fixture(&config, vec![wenda.clone()], vec![]);
    let error = source
        .ai_universe(false, &|_, _| Ok(()))
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains(WENDA) && error.contains("单个品种"));
    assert!(
        !requests
            .join()
            .unwrap()
            .iter()
            .any(|r| r.contains("\"method\":\"tools/call\""))
    );

    // Exercise the same registry and native command used by the question form.
    let dir = tempfile::tempdir().unwrap();
    let answer = json!({"content":[{"type":"text","text":"测试服务返回的原文"}]});
    let (url, requests) = fixture_server(vec![wenda], vec![answer.clone()]);
    let imported = crate::market_profiles(
        dir.path(),
        &json!({"op":"import","kind":"tdx_mcp",
        "config":{"mcpServers":{"wenda-test":{"url":url}}}}),
        false,
    )
    .unwrap();
    let response = crate::market_profiles(
        dir.path(),
        &json!({"op":"askTdx","name":"wenda-test","kind":"tdx_mcp","revision":imported[0]["revision"],
        "question":"贵州茅台600519最新行情"}),
        false,
    )
    .unwrap();
    assert_eq!(response, answer);
    let calls: Vec<_> = requests
        .join()
        .unwrap()
        .into_iter()
        .filter_map(|s| {
            let message: Value = serde_json::from_str(s.lines().last()?).ok()?;
            (message["method"] == "tools/call").then(|| message["params"].clone())
        })
        .collect();
    assert_eq!(
        calls,
        [
            json!({"name":WENDA,"arguments":{"question":"贵州茅台600519最新行情","range":"AG","page":1,"size":10}})
        ]
    );

    let (source, requests) = fixture(&config, local_tools(), vec![]);
    let error = source
        .ai_universe(true, &|_, _| Ok(()))
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("估值"));
    assert!(
        !requests
            .join()
            .unwrap()
            .iter()
            .any(|r| r.contains("\"method\":\"tools/call\""))
    );
}

#[test]
#[ignore = "requires the public Tongdaxin MCP endpoint; discovery only"]
fn official_catalog_negotiates_without_credentials_and_advertises_the_documented_question() {
    let cfg = Config {
        kind: Kind::TdxMcp,
        ..Config::default()
    };
    let catalog = Source::with_key(&cfg, None).mcp_catalog().unwrap();
    assert_eq!(catalog["server_info"]["name"], "wenda-mcp-server");
    assert_eq!(catalog["capabilities"]["question"], true);
    check_arguments(
        &catalog,
        WENDA,
        &json!({"question":"贵州茅台600519最新行情","range":"AG","page":1,"size":10}),
    )
    .unwrap();
}

#[test]
fn incomplete_directories_stale_bars_and_duplicates_keep_their_meaning() {
    let prev: Date = "2026-11-19".parse().unwrap();
    let day: Date = "2026-11-20".parse().unwrap();
    assert_eq!(date(&json!("2026-11-20 15:00")).unwrap(), day);
    let mut directory = Directory::new();
    add_directory(
        &mut directory,
        &json!(["600000.SH", "000001.SZ", "920001.BJ"]),
        false,
    )
    .unwrap();
    assert!(add_directory(&mut directory, &json!(["600000.SH"]), false).is_err());
    assert!(add_directory(&mut directory, &json!(["000002.SZ"]), true).is_err());
    assert!(add_directory(&mut directory, &json!(["not-a-code"]), false).is_err());
    for placeholder in ["", "--", "600000", "600000.SH"] {
        assert!(stock_name(&json!({"Name":placeholder}), "600000.SH").is_none());
    }
    assert!(check_identity(&json!({"Code":"600001.SH"}), "600000.SH").is_err());
    for rows in [
        json!([{"date":prev,"Close":10}]),
        json!([{"date":day,"Close":"10","Volume":0}]),
        json!([]),
    ] {
        let r = quote("600000.SH", None, Some(&rows), prev, day).unwrap();
        assert!(r.quote_ms.is_none() && r.values.is_empty());
    }
    assert!(
        quote(
            "600000.SH",
            None,
            Some(&json!([{"date":day},{"date":day}])),
            prev,
            day
        )
        .is_err()
    );
    assert!(
        quote(
            "600000.SH",
            None,
            Some(&json!([{"date":"2026-11-18","Close":5}])),
            prev,
            day
        )
        .is_err()
    );
    assert!(
        quote(
            "600000.SH",
            None,
            Some(&json!([{"date":day,"Close":"NaN"}])),
            prev,
            day
        )
        .is_err()
    );
    assert!(trading_days(&json!(["20261120", "20261120"]), prev, day).is_err());
}

#[test]
fn fixed_pool_discovers_and_reads_local_calendar_history_and_snapshot_through_normal_entry_points()
{
    let day: Date = "2026-11-20".parse().unwrap();
    let config = Config {
        kind: Kind::TdxMcp,
        adjust: "forward".into(),
        symbols: vec!["600000.SH".into()],
        ..Config::default()
    };
    let (source, handle) = fixture(&config, local_tools(), vec![]);
    let capabilities = source.mcp_catalog().unwrap()["capabilities"].clone();
    for key in ["universe", "calendar", "history", "snapshot"] {
        assert_eq!(capabilities[key], true);
    }
    assert_eq!(capabilities["question"], false);
    handle.join().unwrap();

    let (source, handle) = fixture(
        &config,
        local_tools(),
        vec![result(json!([20261119, "20261120"]))],
    );
    let (days, tool) = source.mcp_calendar_with_tool(day).unwrap();
    assert_eq!(days.last(), Some(&day));
    assert_eq!(tool, CALENDAR);
    handle.join().unwrap();

    let raw = json!({"date":"2026-11-20","Open":"10.2","High":11.,"Low":10.1,"Close":10.8,"Volume":"12500","Amount":"13.4"});
    let (source, handle) = fixture(
        &config,
        local_tools(),
        vec![result(json!({"600000.SH":[raw]}))],
    );
    let data = source.bars(day, day).unwrap();
    assert_eq!(data.mcp_history_tool, Some(KLINE));
    assert_eq!(data.series["600000.SH"][&day].volume, 12500.);
    assert_eq!(data.mcp_rows["600000.SH"][&day]["source_record"], raw);
    assert_eq!(data.mcp_rows["600000.SH"][&day]["turnover"], 134000.);
    let sent = handle.join().unwrap();
    assert!(
        sent.iter()
            .any(|s| s.contains("\"dividend_type\":\"front\""))
    );

    let (source, handle) = fixture(
        &config,
        local_tools(),
        vec![result(json!({"ErrorId":"0","Now":"10.8",
        "LastClose":"10.0","Open":"10.2","Max":"11.0","Min":"10.1","Volume":"125","Amount":"13.4"}))],
    );
    let snap = source.mcp_snapshot().unwrap();
    assert_eq!(snap["tool"], SNAPSHOT);
    let row = &snap["snapshots"][0];
    assert_eq!(row["volume"], 12500.);
    assert_eq!(row["turnover"], 134000.);
    assert_eq!(row["price"], 10.8);
    assert!((row["price_change_ratio_pct"].as_f64().unwrap() - 8.).abs() < 1e-10);
    assert!(row.get("as_of").is_none());
    handle.join().unwrap();
}
