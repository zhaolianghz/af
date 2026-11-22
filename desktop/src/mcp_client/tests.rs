use super::*;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread;

#[derive(Clone, Debug)]
struct Request {
    verb: String,
    headers: BTreeMap<String, String>,
    body: Value,
}

struct Reply {
    status: u16,
    media: &'static str,
    body: String,
    headers: Vec<(String, String)>,
    keep_open: bool,
}

impl Reply {
    fn new(status: u16, media: &'static str, body: impl Into<String>) -> Self {
        Self {
            status,
            media,
            body: body.into(),
            headers: Vec::new(),
            keep_open: false,
        }
    }

    fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }

    fn result(request: &Request, result: Value) -> Self {
        let response = json!({"jsonrpc":"2.0","id":request.body["id"],"result":result});
        Self::new(200, "application/json; charset=utf-8", response.to_string())
    }

    fn initialize(request: &Request, stateful: bool) -> Option<Self> {
        if request.verb == "DELETE" {
            return Some(Self::new(204, "text/plain", ""));
        }
        match request.body["method"].as_str() {
            Some("server/discover") => Some(Self::new(400, "text/plain", "Missing session ID")),
            Some("initialize") => {
                let init = Self::result(
                    request,
                    json!({
                        "protocolVersion":"2025-06-18", "capabilities":{"tools":{}},
                        "serverInfo":{"name":"market-fixture","version":"1","title":"行情测试"}
                    }),
                );
                Some(if stateful {
                    init.header("Mcp-Session-Id", "fixture-session")
                } else {
                    init
                })
            }
            Some("notifications/initialized" | "notifications/cancelled") | None => {
                Some(Self::new(202, "text/plain", ""))
            }
            _ => None,
        }
    }
}

struct Fixture {
    url: String,
    seen: Arc<Mutex<Vec<Request>>>,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Fixture {
    fn new(handler: impl Fn(&Request) -> Reply + Send + 'static) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/mcp/a-share", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let received = Arc::clone(&seen);
        let stopping = Arc::clone(&stop);
        let worker = thread::spawn(move || {
            let mut open_streams = Vec::new();
            while !stopping.load(Ordering::Acquire) {
                let (mut stream, _) = match listener.accept() {
                    Ok(connection) => connection,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                    Err(error) => panic!("{error}"),
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let request = read_request(&mut stream);
                received.lock().unwrap().push(request.clone());
                let reply = handler(&request);
                let mut head = format!(
                    "HTTP/1.1 {} Fixture\r\nContent-Type: {}\r\nConnection: close\r\n",
                    reply.status, reply.media
                );
                let chunked = reply.headers.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("transfer-encoding")
                        && value.eq_ignore_ascii_case("chunked")
                });
                if !reply.keep_open
                    && !chunked
                    && !reply
                        .headers
                        .iter()
                        .any(|(h, _)| h.eq_ignore_ascii_case("content-length"))
                {
                    head.push_str(&format!("Content-Length: {}\r\n", reply.body.len()));
                }
                for (name, value) in reply.headers {
                    head.push_str(&format!("{name}: {value}\r\n"));
                }
                let _ = write!(stream, "{head}\r\n");
                if chunked {
                    if !reply.body.is_empty() {
                        let _ = write!(stream, "{:X}\r\n{}\r\n", reply.body.len(), reply.body);
                    }
                    if !reply.keep_open {
                        let _ = stream.write_all(b"0\r\n\r\n");
                    }
                } else {
                    let _ = stream.write_all(reply.body.as_bytes());
                }
                if reply.keep_open {
                    open_streams.push(stream);
                }
            }
        });
        Self {
            url,
            seen,
            stop,
            worker: Some(worker),
        }
    }

    fn config(&self) -> Value {
        json!({"transport":"http","url":self.url,"headers":{"X-api-key":"fixture-token"}})
    }

    fn requests(&self) -> Vec<Request> {
        self.seen.lock().unwrap().clone()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let stopped = self.worker.take().unwrap().join();
        if !thread::panicking() {
            stopped.unwrap();
        }
    }
}

fn read_request(stream: &mut TcpStream) -> Request {
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    reader.read_line(&mut first).unwrap();
    let verb = first.split_whitespace().next().unwrap().to_owned();
    let mut headers = BTreeMap::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        if line.trim().is_empty() {
            break;
        }
        let (name, value) = line.split_once(':').unwrap();
        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
    }
    let length = headers
        .get("content-length")
        .map_or(0, |v| v.parse().unwrap());
    let mut bytes = vec![0; length];
    reader.read_exact(&mut bytes).unwrap();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    Request {
        verb,
        headers,
        body,
    }
}

#[test]
fn one_session_negotiates_paginates_and_preserves_wire_results() {
    let fixture = Fixture::new(|req| {
        if let Some(reply) = Reply::initialize(req, true) {
            return reply;
        }
        match req.body["method"].as_str() {
            Some("tools/list") if req.body["params"].get("cursor").is_none() => Reply::result(
                req,
                json!({"tools":[{
                    "name":"quotes","inputSchema":{"type":"object","required":["symbol"]},
                    "description":"行情", "annotations":{"readOnlyHint":true,"vendorHint":4},
                    "_meta":{"fixture":"full-schema"},"vendorExtension":[1,2]
                }],"nextCursor":""}),
            ),
            Some("tools/list") => {
                let result = json!({"tools":[{"name":"history","inputSchema":{"type":"object"}}]});
                Reply::new(
                    200,
                    "text/event-stream; charset=UTF-8",
                    format!(
                        ": heartbeat\r\n\r\nid: prelude\r\ndata:\r\n\r\nevent: message\r\ndata: {{\"jsonrpc\":\"2.0\",\r\ndata: \"id\":{},\"result\":{result}}}\r\n\r\n",
                        req.body["id"]
                    ),
                )
            }
            Some("tools/call") if req.body["params"]["name"] == "quotes" => {
                let ping = json!({"jsonrpc":"2.0","id":"peer-10","method":"ping"});
                let progress =
                    json!({"jsonrpc":"2.0","method":"notifications/progress","params":{}});
                let reply = json!({"jsonrpc":"2.0","id":req.body["id"],"result":{
                    "content":[{"type":"text","text":"fixture price"}],
                    "structuredContent":{"last":11.8}, "_meta":{"date":"fixture"}}});
                let mut stream = Reply::new(
                    200,
                    "text/event-stream",
                    format!("data: {progress}\n\ndata: {ping}\n\ndata: {reply}\n\n"),
                );
                // The result must be usable before the server closes its stream.
                stream.keep_open = true;
                stream
            }
            Some("tools/call") => Reply::result(req, json!({"content":[],"isError":true})),
            _ => Reply::new(400, "text/plain", ""),
        }
    });
    with_session(&fixture.config(), false, &|| Ok(()), |session| {
        let catalog = session.discover()?;
        assert_eq!(catalog["protocol_version"], "2025-06-18");
        assert_eq!(catalog["server_info"]["title"], "行情测试");
        assert_eq!(catalog["tools"][0]["annotations"]["vendorHint"], 4);
        assert_eq!(
            catalog["tools"][0]["inputSchema"]["required"],
            json!(["symbol"])
        );
        assert_eq!(catalog["tools"][0]["vendorExtension"], json!([1, 2]));
        assert_eq!(catalog["tools"][1]["name"], "history");
        let result = session.invoke("quotes", &json!({"symbol":"fixture"}))?;
        assert_eq!(result["content"][0]["text"], "fixture price");
        assert_eq!(result["structuredContent"]["last"], 11.8);
        assert_eq!(result["_meta"]["date"], "fixture");
        assert_eq!(session.invoke("history", &json!({}))?["isError"], true);
        Ok(())
    })
    .unwrap();
    let received = fixture.requests();
    let methods: Vec<_> = received
        .iter()
        .map(|r| r.body["method"].as_str().unwrap_or(&r.verb))
        .collect();
    assert_eq!(
        methods,
        [
            "server/discover",
            "initialize",
            "notifications/initialized",
            "tools/list",
            "tools/list",
            "tools/call",
            "POST",
            "tools/call",
            "DELETE"
        ]
    );
    assert_eq!(received[0].headers["mcp-protocol-version"], modern::VERSION);
    assert_eq!(received[0].headers["mcp-method"], "server/discover");
    assert_eq!(received[1].body["params"]["protocolVersion"], LEGACY[0]);
    assert_eq!(received[1].body["params"]["capabilities"], json!({}));
    assert!(!received[1].headers.contains_key("mcp-protocol-version"));
    assert!(received[1].body["params"].get("_meta").is_none());
    assert!(!received[0].headers.contains_key("mcp-session-id"));
    assert_eq!(received[4].body["params"]["cursor"], "");
    assert_eq!(received[6].body["id"], "peer-10");
    assert_eq!(received[6].body["result"], json!({}));
    for r in received.iter().skip(2) {
        assert!(!r.headers.contains_key("mcp-method"));
        assert_eq!(r.headers["mcp-session-id"], "fixture-session");
        assert_eq!(r.headers["mcp-protocol-version"], "2025-06-18");
        assert_eq!(r.headers["x-api-key"], "fixture-token");
        if r.verb == "POST" {
            assert_eq!(r.headers["accept"], "application/json, text/event-stream");
            assert_eq!(r.headers["content-type"], "application/json");
        }
    }
}

#[test]
fn offline_precancel_and_redirect_never_contact_another_endpoint() {
    let target = Fixture::new(|_| Reply::new(418, "text/plain", ""));
    let config = target.config();
    assert!(
        with_session(&config, true, &|| Ok(()), |s| s.discover())
            .unwrap_err()
            .to_string()
            .contains("离线")
    );
    assert!(
        with_session(&config, false, &|| bail!("already cancelled"), |s| s
            .discover())
        .is_err()
    );
    let url = target.url.clone();
    let source = Fixture::new(move |req| {
        Reply::initialize(req, false)
            .unwrap_or_else(|| Reply::new(307, "text/plain", "").header("Location", &url))
    });
    let error = with_session(&source.config(), false, &|| Ok(()), |s| {
        s.invoke("quotes", &json!({}))
    })
    .unwrap_err();
    assert!(error.to_string().contains("307"));
    assert!(target.requests().is_empty());
    let requests = source.requests();
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.body["method"] == "tools/call")
            .count(),
        1
    );
    assert!(!requests.iter().any(|r| r.verb == "DELETE"));
}

#[test]
fn sse_resumes_with_get_without_reposting_a_tool_call() {
    let fixture = Fixture::new(|req| {
        if req.verb == "GET" {
            assert_eq!(req.headers["last-event-id"], "next-quote");
            assert_eq!(req.headers["mcp-session-id"], "fixture-session");
            assert_eq!(req.headers["mcp-protocol-version"], "2025-06-18");
            return Reply::new(
                200,
                "text/event-stream",
                "data: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"content\":[]}}\n\n",
            );
        }
        Reply::initialize(req, true).unwrap_or_else(|| {
            Reply::new(
                200,
                "text/event-stream",
                "id: next-quote\nretry: 0\ndata:\n\n",
            )
        })
    });
    with_session(&fixture.config(), false, &|| Ok(()), |s| {
        s.invoke("quotes", &json!({}))
    })
    .unwrap();
    let requests = fixture.requests();
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.body["method"] == "tools/call")
            .count(),
        1
    );
    assert_eq!(requests.iter().filter(|r| r.verb == "GET").count(), 1);
}

#[test]
fn stalled_response_is_cancellable_and_session_is_released() {
    let in_call = Arc::new(AtomicBool::new(false));
    let called = Arc::clone(&in_call);
    let fixture = Fixture::new(move |req| {
        Reply::initialize(req, true).unwrap_or_else(|| {
            called.store(true, Ordering::Release);
            let mut reply = Reply::new(200, "text/event-stream", ": pending\n\n");
            reply.keep_open = true;
            reply
        })
    });
    let start = std::time::Instant::now();
    let error = with_session(
        &fixture.config(),
        false,
        &|| {
            ensure!(!in_call.load(Ordering::Acquire), "fixture cancelled");
            Ok(())
        },
        |s| s.invoke("quotes", &json!({})),
    )
    .unwrap_err();
    assert!(start.elapsed() < Duration::from_secs(3));
    assert_eq!(error.to_string(), "fixture cancelled");
    let received = fixture.requests();
    assert_eq!(received[4].body["method"], "notifications/cancelled");
    assert_eq!(
        received[4].body["params"]["requestId"],
        received[3].body["id"]
    );
    assert_eq!(received.last().unwrap().verb, "DELETE");
}

#[test]
fn handles_bad_pages_oversize_responses_and_rpc_errors() {
    let fixture = Fixture::new(|req| {
        Reply::initialize(req, false).unwrap_or_else(|| match req.body["method"].as_str() {
            Some("tools/list") => Reply::result(req, json!({"tools":[],"nextCursor":"loop"})),
            _ => match req.body["params"]["name"].as_str() {
                Some("large") => {
                    Reply::new(200, "application/json", "").header("Content-Length", "9000000")
                }
                Some("wrong_id") => Reply::new(
                    200,
                    "application/json",
                    r#"{"jsonrpc":"2.0","id":42,"result":{}}"#,
                ),
                _ => Reply::new(
                    200,
                    "application/json",
                    json!({"jsonrpc":"2.0","id":req.body["id"],
                    "error":{"code":-32602,"message":"bad fixture-token argument"}})
                    .to_string(),
                ),
            },
        })
    });
    with_session(&fixture.config(), false, &|| Ok(()), |session| {
        assert!(session.discover().unwrap_err().to_string().contains("游标"));
        assert!(
            session
                .invoke("large", &json!({}))
                .unwrap_err()
                .to_string()
                .contains("上限")
        );
        assert!(
            session
                .invoke("wrong_id", &json!({}))
                .unwrap_err()
                .to_string()
                .contains("标识")
        );
        let error = session.invoke("error", &json!({})).unwrap_err().to_string();
        assert!(error.contains("-32602") && !error.contains("fixture-token"));
        Ok(())
    })
    .unwrap();
}

#[test]
fn reflected_secrets_are_scrubbed_after_pagination_and_tool_calls() {
    let fixture = Fixture::new(|req| {
        if req.body["method"] == "initialize" {
            return Reply::result(
                req,
                json!({
                    "serverInfo":{"name":"mock","version":"1","title":"test fixture-token"},
                    "capabilities":{"tools":{}}, "protocolVersion":"2025-11-25"
                }),
            );
        }
        if let Some(reply) = Reply::initialize(req, false) {
            return reply;
        }
        match req.body["method"].as_str() {
            Some("tools/list") if req.body["params"].get("cursor").is_none() => {
                Reply::result(req, json!({"tools":[],"nextCursor":"fixture-token"}))
            }
            Some("tools/list") => {
                assert_eq!(req.body["params"]["cursor"], "fixture-token");
                Reply::result(
                    req,
                    json!({"tools":[{"name":"quote","inputSchema":{"type":"object"},
                    "description":"fixture-token","_meta":{"echo fixture-bearer":"header"}}]}),
                )
            }
            _ => Reply::result(
                req,
                json!({"content":[{"type":"text","text":"bearer fixture-bearer"}],
                "isError":true,"structuredContent":{"echo fixture-token":[19.5,"fixture-bearer"]}}),
            ),
        }
    });
    let mut config = fixture.config();
    config["headers"]["Authorization"] = json!("Bearer fixture-bearer");
    with_session(&config, false, &|| Ok(()), |session| {
        let catalog = session.discover()?;
        let result = session.invoke("quote", &json!({}))?;
        for visible in [catalog.to_string(), result.to_string()] {
            assert!(!visible.contains("fixture-token") && !visible.contains("fixture-bearer"));
        }
        assert_eq!(result["structuredContent"]["echo [已隐藏]"][0], 19.5);
        Ok(())
    })
    .unwrap();
}

#[test]
fn unsupported_protocol_stops_before_calling_tools_and_expired_calls_are_not_retried() {
    let unknown = Fixture::new(|req| {
        if req.body["method"] == "server/discover" {
            return Reply::new(400, "text/plain", "not initialized");
        }
        if req.verb == "DELETE" {
            return Reply::new(204, "text/plain", "");
        }
        Reply::result(req, json!({"protocolVersion":"unsupported"})).header("Mcp-Session-Id", "old")
    });
    let error = with_session(&unknown.config(), false, &|| Ok(()), |s| s.discover()).unwrap_err();
    assert!(error.to_string().contains("协议版本"));
    assert_eq!(unknown.requests().len(), 3);
    assert_eq!(unknown.requests()[2].verb, "DELETE");

    let expired = Fixture::new(|req| {
        Reply::initialize(req, true).unwrap_or_else(|| Reply::new(404, "application/json", ""))
    });
    let error = with_session(&expired.config(), false, &|| Ok(()), |s| {
        s.invoke("quote", &json!({}))
    })
    .unwrap_err();
    assert!(error.to_string().contains("404"));
    let requests = expired.requests();
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.body["method"] == "initialize")
            .count(),
        1
    );
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.body["method"] == "tools/call")
            .count(),
        1
    );
}

fn modern_discovery(req: &Request) -> Reply {
    Reply::result(
        req,
        json!({
            "resultType":"complete", "supportedVersions":[modern::VERSION],
            "capabilities":{"tools":{}}, "cacheScope":"private", "ttlMs":0,
            "_meta":{"io.modelcontextprotocol/serverInfo":{"name":"modern-fixture","version":"1"}}
        }),
    )
}

#[test]
fn modern_only_server_receives_routing_headers_and_stateless_requests() {
    let fixture = Fixture::new(|req| {
        assert_eq!(req.verb, "POST");
        assert_eq!(req.headers["mcp-protocol-version"], modern::VERSION);
        assert!(!req.headers.contains_key("mcp-session-id"));
        assert_eq!(
            req.body["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"],
            modern::VERSION
        );
        assert_eq!(
            req.body["params"]["_meta"]["io.modelcontextprotocol/clientInfo"]["name"],
            "af-desktop"
        );
        assert_eq!(
            req.body["params"]["_meta"]["io.modelcontextprotocol/clientCapabilities"],
            json!({})
        );
        assert_eq!(
            req.body["method"].as_str(),
            Some(req.headers["mcp-method"].as_str())
        );
        match req.body["method"].as_str() {
            Some("server/discover") => modern_discovery(req),
            Some("tools/list") => Reply::result(
                req,
                json!({
                    "resultType":"complete", "cacheScope":"private", "ttlMs":0, "tools":[
                        {"name":"行情","inputSchema":{"type":"object","properties":{
                            "market":{"type":"string","x-mcp-header":"Venue"},
                            "data":{"type":"object","properties":{
                                "x/y~z":{"type":"integer","x-mcp-header":"Depth"},
                                "live":{"type":"boolean","x-mcp-header":"Live"},
                                "unused":{"type":"string","x-mcp-header":"Optional"} }}}}},
                        {"name":"invalid","inputSchema":{"type":"object","anyOf":[{"properties":{
                            "a":{"type":"string","x-mcp-header":"hidden"}}}]}},
                        {"name":"duplicate","inputSchema":{"type":"object","properties":{
                            "a":{"type":"string","x-mcp-header":"X"},"b":{"type":"string","x-mcp-header":"x"}}}}
                    ]
                }),
            ),
            Some("tools/call") => {
                assert_eq!(req.headers["mcp-name"], "=?base64?6KGM5oOF?=");
                assert_eq!(req.headers["mcp-param-venue"], "=?base64?5LiK5rW3?=");
                assert_eq!(req.headers["mcp-param-depth"], "20");
                assert_eq!(req.headers["mcp-param-live"], "false");
                assert!(!req.headers.contains_key("mcp-param-optional"));
                let wire = json!({"jsonrpc":"2.0","id":req.body["id"],"result":{
                    "resultType":"complete","content":[],"structuredContent":[{"last":12.6}]}});
                Reply::new(
                    200,
                    "text/event-stream",
                    format!(": keepalive\n\ndata: {wire}\n\n"),
                )
            }
            _ => panic!("unexpected modern method"),
        }
    });
    with_session(&fixture.config(), false, &|| Ok(()), |session| {
        let catalog = session.discover()?;
        assert_eq!(catalog["protocol_version"], modern::VERSION);
        assert_eq!(catalog["server_info"]["name"], "modern-fixture");
        assert_eq!(catalog["tools"].as_array().unwrap().len(), 1);
        let result = session.invoke(
            "行情",
            &json!({"market":"上海","data":{"x/y~z":20,"live":false}}),
        )?;
        assert_eq!(result["structuredContent"][0]["last"], 12.6);
        assert!(session.invoke("invalid", &json!({})).is_err());
        assert!(
            session
                .invoke("行情", &json!({"data":{"x/y~z":9007199254740992_i64}}))
                .is_err()
        );
        Ok(())
    })
    .unwrap();
    let requests = fixture.requests();
    let methods: Vec<_> = requests
        .iter()
        .map(|r| r.body["method"].as_str().unwrap())
        .collect();
    assert_eq!(methods, ["server/discover", "tools/list", "tools/call"]);
}

#[test]
fn typed_modern_errors_and_credential_errors_never_fall_back_to_initialize() {
    for (status, code) in [
        (400, -32020),
        (400, -32021),
        (400, -32022),
        (404, -32021),
        (404, -32001),
        (401, -32000),
        (403, -32601),
        (429, -32000),
    ] {
        let fixture = Fixture::new(move |req| {
            Reply::new(status,"application/json", json!({
            "jsonrpc":"2.0", "id":req.body["id"], "error":{"code":code, "message":"rejected fixture-token",
                "data":{"supported":["2030-01-01"]}}
        }).to_string())
        });
        let error = with_session(&fixture.config(), false, &|| Ok(()), |s| s.discover())
            .unwrap_err()
            .to_string();
        assert!(error.contains(&status.to_string()) && !error.contains("fixture-token"));
        if status == 400 || status == 404 {
            assert!(error.contains(&code.to_string()));
        }
        assert_eq!(fixture.requests().len(), 1);
    }
}

#[test]
fn hithink_405_method_not_found_negotiates_once_and_does_not_retry_a_tool_call() {
    let fixture = Fixture::new(|request| {
        match request.body["method"].as_str() {
        Some("server/discover") => Reply::new(
            405,
            "application/json",
            r#"{"error":{"code":-32601,"message":"Method not supported: server/discover"},"id":0}"#,
        ),
        Some("notifications/initialized") => Reply::new(200, "application/json",
            "{\"result\":{\"_notification_handled\":true},\"jsonrpc\":\"2.0\",\"id\":\"66ab4018-e847-4599-a60f-af834177afd1\"}\n")
            .header("Transfer-Encoding", "chunked"),
        Some("tools/list") => Reply::result(
            request,
            json!({"tools":[{
            "name":"get_a_share_prices_snapshot","inputSchema":{"type":"object"}}]}),
        ),
        Some("tools/call") => Reply::new(
            405,
            "application/json",
            json!({"id":request.body["id"],
            "error":{"code":-32601,"message":"Method not supported: tools/call"}})
            .to_string(),
        ),
        _ => Reply::initialize(request, false).unwrap(),
    }
    });
    with_session(&fixture.config(), false, &|| Ok(()), |session| {
        let catalog = session.discover()?;
        assert_eq!(catalog["tools"][0]["name"], "get_a_share_prices_snapshot");
        let error = session
            .invoke("get_a_share_prices_snapshot", &json!({}))
            .unwrap_err();
        assert!(error.to_string().contains("405"));
        Ok(())
    })
    .unwrap();
    let requests = fixture.requests();
    let methods: Vec<_> = requests
        .iter()
        .map(|r| r.body["method"].as_str().unwrap())
        .collect();
    assert_eq!(
        methods,
        [
            "server/discover",
            "initialize",
            "notifications/initialized",
            "tools/list",
            "tools/call"
        ]
    );
    assert_eq!(requests[0].body["id"], 0);
    assert!(!requests[1].headers.contains_key("mcp-method"));
}

#[test]
fn failed_notification_acknowledgements_stop_before_discovery() {
    for (status, body, expected) in [
        (403, "forbidden", "403"),
        (502, "upstream unavailable", "502"),
        (
            200,
            r#"{"jsonrpc":"2.0","error":{"code":-32603,"message":"bad fixture-token"}}"#,
            "-32603",
        ),
        (
            200,
            r#"{"jsonrpc":"2.0","result":{"_notification_handled":false}}"#,
            "未确认",
        ),
    ] {
        let fixture = Fixture::new(move |req| {
            if req.body["method"] == "notifications/initialized" {
                Reply::new(status, "application/json", body).header("Transfer-Encoding", "chunked")
            } else {
                Reply::initialize(req, false).unwrap()
            }
        });
        let error = with_session(&fixture.config(), false, &|| Ok(()), |s| s.discover())
            .unwrap_err()
            .to_string();
        assert!(error.contains(expected) && !error.contains("fixture-token"));
        assert_eq!(fixture.requests().len(), 3);
    }
}

#[test]
fn uncorrelated_or_unrelated_405_never_downgrades_the_probe() {
    for body in [
        r#"{"error":{"code":-32601,"message":"Method not found"},"id":12}"#,
        r#"{"error":{"code":-32601,"message":"Method not found"},"id":null}"#,
        r#"{"error":{"code":-32600,"message":"Invalid request"},"id":0}"#,
        "",
    ] {
        let fixture = Fixture::new(move |_| Reply::new(405, "application/json", body));
        let error =
            with_session(&fixture.config(), false, &|| Ok(()), |s| s.discover()).unwrap_err();
        assert!(error.to_string().contains("405"));
        assert_eq!(fixture.requests().len(), 1);
    }
}

#[test]
fn empty_404_from_the_probe_attempts_one_legacy_handshake() {
    let fixture = Fixture::new(|request| match request.body["method"].as_str() {
        Some("server/discover") => Reply::new(404, "application/json", ""),
        Some("tools/list") => Reply::result(request, json!({"tools":[]})),
        _ => Reply::initialize(request, false).unwrap(),
    });
    let catalog = with_session(&fixture.config(), false, &|| Ok(()), |s| s.discover()).unwrap();
    assert_eq!(catalog["protocol_version"], "2025-06-18");
    let requests = fixture.requests();
    let methods: Vec<_> = requests
        .iter()
        .map(|r| r.body["method"].as_str().unwrap())
        .collect();
    assert_eq!(
        methods,
        [
            "server/discover",
            "initialize",
            "notifications/initialized",
            "tools/list"
        ]
    );
}

#[test]
fn modern_partial_outcomes_do_not_repeat_calls_or_resume_with_get() {
    let fixture = Fixture::new(|req| match req.body["method"].as_str() {
        Some("server/discover") => modern_discovery(req),
        Some("tools/list") => Reply::result(
            req,
            json!({"resultType":"complete","ttlMs":0,"cacheScope":"private",
            "tools":[{"name":"quote","inputSchema":{"type":"object"}}]}),
        ),
        Some("tools/call") if req.body["params"]["arguments"]["interrupt"] == true => {
            Reply::new(200, "text/event-stream", "id: ignored-by-modern\ndata:\n\n")
        }
        Some("tools/call") => Reply::result(
            req,
            json!({"resultType":"input_required","inputRequests":{
            "approval":{"method":"elicitation/create","params":{}}}}),
        ),
        _ => panic!("unexpected modern method"),
    });
    with_session(&fixture.config(), false, &|| Ok(()), |s| {
        let error = s.invoke("quote", &json!({})).unwrap_err().to_string();
        assert!(error.contains("交互输入"));
        assert!(s.invoke("quote", &json!({"interrupt":true})).is_err());
        Ok(())
    })
    .unwrap();
    let requests = fixture.requests();
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.body["method"] == "tools/call")
            .count(),
        2
    );
    assert!(requests.iter().all(|r| r.verb == "POST"));
}
