use super::*;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    thread::{self, JoinHandle},
    time::Duration,
};

fn condition(field: &str, op: &str, value: f64) -> Value {
    json!({ "field": field, "op": op, "value": value })
}

fn response(filter: Value, sort: Value, limit: Value) -> Value {
    json!({ "status": "ok", "filter": filter, "sort": sort, "limit": limit })
}

fn plan(filter: Value, sort: Value, limit: Value) -> Plan {
    Plan::parse(&response(filter, sort, limit).to_string(), None).unwrap()
}

fn row(symbol: &str, name: Option<&str>, values: &[(&str, f64)]) -> Row {
    Row {
        symbol: symbol.into(),
        name: name.map(str::to_owned),
        values: values
            .iter()
            .map(|(key, value)| (key.to_string(), *value))
            .collect(),
        quote_ms: Some(1770249600000),
        valuation_ms: None,
    }
}

fn chat(message: Value) -> String {
    json!({ "choices": [{ "finish_reason": "stop", "message": { "content": message.to_string() } }] }).to_string()
}

// A real HTTP exchange tests the same synchronous client used by the desktop button.
fn model_server(
    status: &str,
    extra_headers: &str,
    body: String,
) -> (String, JoinHandle<(String, Value)>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1/", listener.local_addr().unwrap());
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra_headers}Connection: close\r\n\r\n{body}",
        body.len()
    );
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(&mut socket);
        let mut headers = String::new();
        loop {
            let mut line = String::new();
            assert!(reader.read_line(&mut line).unwrap() > 0);
            if line == "\r\n" {
                break;
            }
            headers.push_str(&line);
        }
        let size: usize = headers
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .unwrap()
            .1
            .trim()
            .parse()
            .unwrap();
        let mut request = vec![0; size];
        reader.read_exact(&mut request).unwrap();
        socket.write_all(response.as_bytes()).unwrap();
        (headers, serde_json::from_slice(&request).unwrap())
    });
    (base, server)
}

#[test]
fn chat_completions_passes_the_original_request_and_executes_the_model_plan() {
    let user = "涨幅超过 3%，成交额至少一亿，按成交额取第一名";
    let filter = json!({"all":[condition("price_change_ratio_pct", "gt", 3.0), condition("turnover", "gte", 100_000_000.0)]});
    let reply = response(
        filter,
        json!([{"field":"turnover","direction":"desc"}]),
        json!(1),
    );
    let (base, server) = model_server("200 OK", "", chat(reply));
    let plan = interpret(&base, "local-model", Some("example-test-key"), user).unwrap();
    let (headers, body) = server.join().unwrap();
    assert!(headers.starts_with("POST /v1/chat/completions HTTP/1.1"));
    assert!(
        headers
            .to_lowercase()
            .contains("authorization: bearer example-test-key")
    );
    assert_eq!(body["model"], "local-model");
    assert_eq!(body["response_format"]["type"], "json_object");
    assert_eq!(body["stream"], false);
    assert_eq!(body["messages"][1], json!({"role":"user","content":user}));
    assert!(!body.to_string().contains("example-test-key"));
    assert!(!plan.needs_valuations());
    let stocks = [
        row(
            "600002.SH",
            Some("甲"),
            &[("price_change_ratio_pct", 3.5), ("turnover", 100_000_000.0)],
        ),
        row(
            "000001.SZ",
            Some("乙"),
            &[
                ("price_change_ratio_pct", 4.0),
                ("turnover", 120_000_000.0),
                ("last_price", 9.36),
            ],
        ),
        row(
            "830001.BJ",
            Some("丙"),
            &[("price_change_ratio_pct", 3.0), ("turnover", 150_000_000.0)],
        ),
    ];
    let result = plan.screen(&stocks).unwrap();
    assert_eq!(result["evaluated"], 3);
    assert_eq!(result["missing"], 0);
    assert_eq!(result["matched"], 2);
    assert_eq!(result["candidates"].as_array().unwrap().len(), 1);
    let winner = &result["candidates"][0];
    assert_eq!(winner["symbol"], "000001.SZ");
    assert_eq!(winner["price"], 9.36);
    assert_eq!(winner["quote_ms"], stocks[1].quote_ms.unwrap());
    assert_eq!(winner["reasons"][0], "涨跌幅 4% > 3%");
    assert_eq!(winner["reasons"][1], "成交额 120000000元 ≥ 100000000元");
    assert!(
        winner["reasons"][2]
            .as_str()
            .unwrap()
            .contains("第 1 名 ≤ 限定的前 1 名")
    );
}

#[test]
fn boolean_groups_preserve_unknown_and_only_show_successful_branches() {
    let filter = json!({"any":[
        {"all":[condition("pe_ttm","gt",0.0),condition("turnover","gt",100.0)]},
        condition("last_price","lt",5.0)
    ]});
    let plan = plan(filter, json!([]), Value::Null);
    assert!(plan.needs_valuations());
    assert!(!plan.has_sort());
    assert!(plan.describe()[0].contains(" 或 "));
    let stocks = [
        row("A", None, &[("turnover", 50.0), ("last_price", 10.0)]),
        row("B", None, &[("pe_ttm", 2.0), ("last_price", 4.0)]),
        row(
            "C",
            None,
            &[("pe_ttm", 2.0), ("turnover", 200.0), ("last_price", 10.0)],
        ),
        row("D", None, &[("turnover", 200.0), ("last_price", 10.0)]),
        row("E", None, &[("pe_ttm", -1.0), ("turnover", 200.0)]),
        row(
            "F",
            None,
            &[("pe_ttm", 2.0), ("turnover", 50.0), ("last_price", 4.0)],
        ),
        row(
            "G",
            None,
            &[("pe_ttm", 2.0), ("turnover", 200.0), ("last_price", 4.0)],
        ),
    ];
    let result = plan.screen(&stocks).unwrap();
    assert_eq!(result["evaluated"], 5);
    assert_eq!(result["missing"], 2);
    assert_eq!(result["matched"], 4);
    let hits = result["candidates"].as_array().unwrap();
    assert_eq!(
        hits.iter()
            .map(|h| h["symbol"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["B", "C", "F", "G"]
    );
    assert_eq!(hits[0]["reasons"], json!(["最新价 4元 < 5元"]));
    assert_eq!(hits[2]["reasons"], json!(["最新价 4元 < 5元"]));
    assert_eq!(hits[1]["reasons"].as_array().unwrap().len(), 2);
    assert_eq!(hits[3]["reasons"].as_array().unwrap().len(), 3);
}

#[test]
fn sort_only_counts_unrankable_stocks_and_breaks_lexicographic_ties_by_symbol() {
    let sort = json!([{"field":"price_change_ratio_pct","direction":"desc"},{"field":"turnover","direction":"asc"}]);
    let plan = plan(Value::Null, sort, json!(3));
    assert!(plan.has_sort());
    let stocks = [
        row(
            "D",
            None,
            &[("price_change_ratio_pct", 4.0), ("turnover", 90.0)],
        ),
        row(
            "B",
            None,
            &[("price_change_ratio_pct", 5.0), ("turnover", 100.0)],
        ),
        row("C", None, &[("price_change_ratio_pct", 6.0)]),
        row(
            "A",
            None,
            &[("price_change_ratio_pct", 5.0), ("turnover", 100.0)],
        ),
        row(
            "E",
            None,
            &[("price_change_ratio_pct", f64::NAN), ("turnover", 1.0)],
        ),
        row(
            "F",
            None,
            &[("price_change_ratio_pct", 5.0), ("turnover", 40.0)],
        ),
    ];
    let result = plan.screen(&stocks).unwrap();
    assert_eq!(result["evaluated"], 4);
    assert_eq!(result["predicate_missing"], 0);
    assert_eq!(result["sort_missing"], 2);
    assert_eq!(result["missing"], 2);
    assert_eq!(result["matched"], 4);
    assert_eq!(result["sort_only"], true);
    assert_eq!(result["rankable"], 4);
    assert_eq!(result["ranking_complete"], false);
    let hits = result["candidates"].as_array().unwrap();
    assert_eq!(
        hits.iter()
            .map(|h| h["symbol"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["F", "A", "B"]
    );
    assert!(
        hits[0]["reasons"][0]
            .as_str()
            .unwrap()
            .contains("成交额 40元（从低到高）")
    );
    assert_eq!(hits[0]["rank"], 1);
}

#[test]
fn known_filter_matches_without_order_values_remain_visible_when_there_is_no_cutoff() {
    let sort = json!([{"field":"pb_mrq","direction":"asc"}]);
    let plan = plan(condition("volume", "gte", 0.0), sort, Value::Null);
    assert!(plan.needs_valuations());
    let stocks = [
        row("A", None, &[("volume", 0.0)]),
        row("B", None, &[("volume", 200.0), ("pb_mrq", 2.5)]),
        row("C", None, &[("pb_mrq", 2.5)]),
        row("D", None, &[("volume", f64::INFINITY)]),
    ];
    let result = plan.screen(&stocks).unwrap();
    assert_eq!(result["evaluated"], 1);
    assert_eq!(result["missing"], 3);
    assert_eq!(result["matched"], 2);
    let hits = result["candidates"].as_array().unwrap();
    assert_eq!(hits[0]["symbol"], "B");
    assert_eq!(hits[1]["symbol"], "A");
    assert!(hits[1]["rank"].is_null());
    assert_eq!(hits[1]["reasons"][0], "成交量 0股 ≥ 0股");
    assert!(
        hits[1]["reasons"][1]
            .as_str()
            .unwrap()
            .contains("未参与排序")
    );
}

#[test]
fn st_uses_the_name_prefix_and_an_absent_name_stays_unknown() {
    let filter = condition("is_st", "eq", 0.0);
    let plan = plan(filter, json!([]), Value::Null);
    assert!(!plan.needs_valuations());
    let stocks = [
        row("A", Some("普通名称"), &[("is_st", 1.0)]),
        row("B", Some("*ST某某"), &[]),
        row("C", Some("SST某某"), &[]),
        row("D", Some("XDst某某"), &[]),
        row("E", None, &[("is_st", 0.0)]),
        row("F", Some("  "), &[]),
        row("G", Some("某ST科技"), &[]),
    ];
    let result = plan.screen(&stocks).unwrap();
    assert_eq!(result["evaluated"], 5);
    assert_eq!(result["missing"], 2);
    assert_eq!(result["matched"], 2);
    assert_eq!(result["candidates"][0]["symbol"], "A");
    assert_eq!(result["candidates"][1]["symbol"], "G");
    assert_eq!(
        result["candidates"][0]["reasons"][0],
        "ST 标记 0（非 ST） = 0（非 ST）"
    );
}

#[test]
fn thresholds_have_exact_open_or_closed_bounds_and_keep_negative_valuations() {
    let mut negative = row("A", None, &[("pe_ttm", -2.0)]);
    negative.valuation_ms = Some(1770180000000);
    let stocks = [
        negative,
        row("B", None, &[("pe_ttm", 10.0)]),
        row("C", None, &[("pe_ttm", 10.00000001)]),
    ];
    for (op, expected) in [
        ("lt", 1),
        ("lte", 2),
        ("eq", 1),
        ("ne", 2),
        ("gt", 1),
        ("gte", 2),
    ] {
        let result = plan(condition("pe_ttm", op, 10.0), json!([]), Value::Null)
            .screen(&stocks)
            .unwrap();
        assert_eq!(result["matched"], expected);
        if op == "lt" {
            assert_eq!(
                result["candidates"][0]["valuation_ms"],
                stocks[0].valuation_ms.unwrap()
            );
            assert_eq!(
                result["candidates"][0]["reasons"][0],
                "滚动市盈率（TTM） -2倍 < 10倍"
            );
        } else if op == "gt" {
            assert_eq!(
                result["candidates"][0]["reasons"][0],
                "滚动市盈率（TTM） 10.00000001倍 > 10倍"
            );
        }
    }
}

#[test]
fn entire_invalid_or_unsupported_plan_fails_before_scanning() {
    let valid = condition("last_price", "gt", 1.0);
    let bad_filters = [
        json!({"any":[valid,condition("yield","gt",2.0)]}),
        json!({"all":[]}),
        json!({"all":[valid],"field":"last_price","op":"gt","value":1}),
        condition("volume", "contains", 0.0),
        condition("is_st", "eq", 2.0),
        condition("is_st", "gt", 0.0),
        json!({"all":vec![valid.clone();MAX_CONDITIONS+1]}),
    ];
    for filter in bad_filters {
        let error =
            Plan::parse(&response(filter, json!([]), Value::Null).to_string(), None).unwrap_err();
        assert!(is_clarification(&error));
    }
    let mut nested = valid.clone();
    for _ in 0..MAX_DEPTH {
        nested = json!({"any":[nested]});
    }
    assert!(Plan::parse(&response(nested, json!([]), Value::Null).to_string(), None).is_err());
    let sorts = json!([{"field":"volume","direction":"asc"},{"field":"volume","direction":"desc"}]);
    for reply in [
        response(valid.clone(), sorts, Value::Null),
        response(valid.clone(), json!([]), json!(2)),
        response(Value::Null, json!([]), Value::Null),
        response(
            valid.clone(),
            json!([{"field":"volume","direction":"asc"}]),
            json!(0),
        ),
        response(
            valid.clone(),
            json!([{"field":"volume","direction":"asc"}]),
            json!(MAX_LIMIT + 1),
        ),
        json!({"status":"ok","filter":valid,"sort":[]}),
        json!({"status":"ok","filter":valid,"sort":[],"limit":null,"symbols":["invented"]}),
        response(
            json!({"field":"last_price","op":"gt","value":1,"sql":"select 1"}),
            json!([]),
            Value::Null,
        ),
    ] {
        assert!(Plan::parse(&reply.to_string(), None).is_err());
    }
}

#[test]
fn local_model_and_remote_clarification_use_the_same_schema() {
    let prompt = "看便宜的股票";
    let message = "对于“便宜”，请指定估值指标和阈值。";
    let error = interpret_local(prompt, |system, original| {
        assert_eq!(original, prompt);
        for metric in METRICS {
            assert!(system.contains(metric.key));
        }
        Ok(json!({"status":"clarify","message":message}).to_string())
    })
    .unwrap_err();
    assert!(is_clarification(&error));
    assert_eq!(error.to_string(), message);
    let (base, server) = model_server(
        "200 OK",
        "",
        chat(json!({"status":"clarify","message":message})),
    );
    let error = interpret(&base, "model", None, prompt).unwrap_err();
    assert_eq!(error.to_string(), message);
    assert!(
        !server
            .join()
            .unwrap()
            .0
            .to_lowercase()
            .contains("authorization:")
    );
    for invalid in ["".to_owned(), "股".repeat(4_001)] {
        assert!(
            interpret_local(&invalid, |_, _| panic!("invalid input reached the model")).is_err()
        );
    }
}

#[test]
fn credentials_and_untrusted_http_bodies_do_not_enter_errors_or_redirects() {
    let secret = "test-confidential-value";
    let sink = TcpListener::bind("127.0.0.1:0").unwrap();
    sink.set_nonblocking(true).unwrap();
    let location = format!("Location: http://{}/other\r\n", sink.local_addr().unwrap());
    let (base, server) = model_server("302 Found", &location, secret.to_owned());
    let error = interpret(&base, "model", Some(secret), "现价低于 5 元").unwrap_err();
    server.join().unwrap();
    assert!(error.to_string().contains("302"));
    assert!(!error.to_string().contains(secret));
    assert_eq!(
        sink.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    let (base, server) = model_server("401 Unauthorized", "", secret.to_owned());
    let error = interpret(&base, "model", Some(secret), "现价低于 5 元").unwrap_err();
    server.join().unwrap();
    assert!(error.to_string().contains("401"));
    assert!(!error.to_string().contains(secret));
    let invalid_urls = [
        format!("http://user:{secret}@localhost/v1"),
        format!("http://localhost/v1?key={secret}"),
        "http://example.org/v1".to_owned(),
    ];
    for url in invalid_urls {
        let error = interpret(&url, "model", Some(secret), "条件").unwrap_err();
        assert!(!error.to_string().contains(secret));
    }
    let error = Plan::parse(
        &json!({"status":"clarify","message":secret}).to_string(),
        Some(secret),
    )
    .unwrap_err();
    assert!(!error.to_string().contains(secret));
}

#[test]
fn truncated_and_oversized_provider_responses_return_model_errors() {
    for body in [
        json!({"choices":[{"message":{"content":"{}"},"finish_reason":"length"}]}).to_string(),
        json!({"choices":[]}).to_string(),
        json!({"choices":[{"message":{"content":null, "refusal":"text"}}]}).to_string(),
        "x".repeat(128 * 1024 + 2),
    ] {
        let (base, server) = model_server("200 OK", "", body);
        let error = interpret(&base, "model", None, "只看非 ST").unwrap_err();
        assert!(!is_clarification(&error));
        server.join().unwrap();
    }
}

fn local_reply(user: &str, filter: Value, sort: Value, limit: Value) -> Result<Plan> {
    let model_reply = response(filter, sort, limit).to_string();
    interpret_local(user, |_, _| Ok(model_reply))
}

#[test]
fn incomplete_but_well_formed_real_model_replies_cannot_broaden_the_scan() {
    let price = condition("last_price", "lt", 20.0);
    let change = condition("price_change_ratio_pct", "gt", 3.0);
    let amount = condition("turnover", "gt", 100_000_000.0);
    let amount_inclusive = condition("turnover", "gte", 100_000_000.0);
    let pe_range = json!({"all":[condition("pe_ttm","gt",0.0),condition("pe_ttm","lt",20.0)]});
    let ranking = json!([{"field":"turnover","direction":"desc"}]);
    let query = "选出涨幅超过3%、成交额大于1亿元的A股，按成交额从高到低列前10只";
    let omitted_top = local_reply(
        query,
        json!({"all":[change,amount]}),
        json!([]),
        Value::Null,
    )
    .unwrap_err();
    assert!(is_clarification(&omitted_top));
    assert!(omitted_top.to_string().contains("10"));
    let wrong_boundary = local_reply(
        query,
        json!({"all":[change,amount_inclusive]}),
        ranking.clone(),
        json!(10),
    )
    .unwrap_err();
    assert!(wrong_boundary.to_string().contains("成交额 > 100000000元"));
    let historical = "找出过去20天突破均线且今天涨幅超过3%的股票";
    let error = local_reply(
        historical,
        json!({"all":[change,amount_inclusive]}),
        json!([]),
        Value::Null,
    )
    .unwrap_err();
    assert!(error.to_string().contains("历史行情"));
    let omitted_st = local_reply(
        "排除ST，筛市盈率在0到20倍之间的股票",
        pe_range.clone(),
        json!([]),
        Value::Null,
    )
    .unwrap_err();
    assert!(omitted_st.to_string().contains("ST"));
    let wrong_and = local_reply(
        "最新价低于20元且涨幅大于3%",
        json!({"any":[price,change]}),
        json!([]),
        Value::Null,
    )
    .unwrap_err();
    assert!(is_clarification(&wrong_and));
    let wrong_or = local_reply(
        "最新价低于20元或涨幅大于3%",
        json!({"all":[price,change]}),
        json!([]),
        Value::Null,
    )
    .unwrap_err();
    assert!(wrong_or.to_string().contains("或"));
    let extra = local_reply(
        "选出涨幅超过3%的股票",
        json!({"all":[change,amount]}),
        json!([]),
        Value::Null,
    )
    .unwrap_err();
    assert!(extra.to_string().contains("成交额"));

    assert!(
        local_reply(
            "选出最新价低于20元且涨幅大于3%的股票",
            json!({"all":[price,change]}),
            json!([]),
            Value::Null
        )
        .is_ok()
    );
    assert!(local_reply(query, json!({"all":[change,amount]}), ranking, json!(10)).is_ok());
    assert!(
        local_reply(
            "排除ST，筛市盈率在0到20倍之间的股票",
            json!({"all":[condition("is_st","eq",0.0),pe_range]}),
            json!([]),
            Value::Null
        )
        .is_ok()
    );
}

#[test]
fn cloud_and_local_models_share_scope_checks_before_any_market_request() {
    let ignored = response(
        condition("turnover", "gt", 100_000_000.0),
        json!([]),
        Value::Null,
    );
    for (query, unsupported) in [
        ("只看半导体行业且成交额大于一亿的股票", "行业"),
        ("找有利好消息、成交额超过一亿的股", "公告或资讯"),
        ("筛20日涨幅居前、成交额超过一亿的股", "历史行情"),
    ] {
        let (base, server) = model_server("200 OK", "", chat(ignored.clone()));
        let error = interpret(&base, "model", None, query).unwrap_err();
        assert!(is_clarification(&error));
        assert!(error.to_string().contains(unsupported), "{error}");
        server.join().unwrap();
    }
    assert!(
        local_reply(
            "不限行业，成交额大于一亿",
            condition("turnover", "gt", 1e8),
            json!([]),
            Value::Null
        )
        .is_ok()
    );
    let clarify = interpret_local("找过去20天突破均线的股票", |_, _| {
        Ok(json!({"status":"clarify","message":"请指定均线周期。"}).to_string())
    })
    .unwrap_err();
    assert!(clarify.to_string().contains("历史行情"));
}

#[test]
fn explicit_units_count_direction_and_rank_field_are_checked_without_guessing_a_plan() {
    let drop = condition("price_change_ratio_pct", "lt", -2.5);
    let volume = condition("volume", "gte", 1_500_000.0);
    let sort = json!([{"field":"turnover","direction":"desc"}]);
    let filter = json!({"all":[drop,volume]});
    let prompt = "跌幅超过百分之二点五、成交量至少一万五千手，按成交额从高到低取前十二只";
    assert!(local_reply(prompt, filter.clone(), sort.clone(), json!(12)).is_ok());
    for wrong_sort in [
        json!([{"field":"volume","direction":"desc"}]),
        json!([{"field":"turnover","direction":"asc"}]),
    ] {
        let error = local_reply(prompt, filter.clone(), wrong_sort, json!(12)).unwrap_err();
        assert!(error.to_string().contains("排序"));
    }
    assert!(local_reply(prompt, filter.clone(), sort.clone(), json!(10)).is_err());
    assert!(
        local_reply(
            "成交额在1到2亿元之间",
            json!({"all":[condition("turnover","gte",1e8),condition("turnover","lte",2e8)]}),
            json!([]),
            Value::Null
        )
        .is_ok()
    );
    assert!(
        local_reply(
            "成交额在1到2亿元之间",
            condition("turnover", "gte", 1e8),
            json!([]),
            Value::Null
        )
        .is_err()
    );
    assert!(
        local_reply(
            "按成交额大于2,500,000元筛选",
            condition("turnover", "gt", 2_500_000.0),
            json!([]),
            Value::Null
        )
        .is_ok()
    );
    assert!(
        local_reply(
            "跌幅从高到低列前5只",
            Value::Null,
            json!([{"field":"price_change_ratio_pct","direction":"asc"}]),
            json!(5)
        )
        .is_ok()
    );
    assert!(local_reply("找涨幅超过3%的股票", drop, sort, json!(10)).is_err());
}
