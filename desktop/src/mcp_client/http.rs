use std::io;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail, ensure};
use futures_util::StreamExt;
use reqwest::{
    Client, Method, Response, StatusCode, Url,
    header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue},
};
use serde_json::{Value, json};
use sse_stream::SseByteStream;

use super::{Budget, LEGACY, MAX_BYTES, modern};

const SESSION_ID: &str = "mcp-session-id";
const VERSION: &str = "mcp-protocol-version";

pub(super) struct Endpoint {
    client: Client,
    url: Url,
    custom: HeaderMap,
    secrets: Vec<String>,
    session: Option<HeaderValue>,
    pub(super) version: Option<&'static str>,
    pub(super) catalog: Option<modern::Catalog>,
}

impl Endpoint {
    pub(super) fn new(config: &Value) -> Result<Self> {
        ensure!(config["transport"] == "http", "行情 MCP 连接需要 HTTP 传输");
        let url = Url::parse(config["url"].as_str().context("缺少行情 MCP 地址")?)
            .context("行情 MCP 地址格式错误")?;
        ensure!(
            matches!(url.scheme(), "https" | "http")
                && url.has_host()
                && url.username().is_empty()
                && url.password().is_none()
                && url.fragment().is_none(),
            "行情 MCP 需要有效的 HTTP(S) 地址"
        );
        let mut custom = HeaderMap::new();
        let mut secrets = Vec::new();
        if let Some(headers) = config.get("headers") {
            for (name, value) in headers.as_object().context("MCP headers 必须为对象")? {
                let name = HeaderName::from_bytes(name.as_bytes()).context("MCP 请求头名称无效")?;
                ensure!(
                    !matches!(
                        name.as_str(),
                        "host"
                            | "content-length"
                            | "transfer-encoding"
                            | "connection"
                            | "upgrade"
                            | "accept"
                            | "content-type"
                            | "last-event-id"
                    ) && !name.as_str().starts_with("mcp-"),
                    "MCP 配置不能覆盖传输协议请求头"
                );
                let value = value.as_str().context("MCP 请求头需要字符串值")?;
                if !value.is_empty() {
                    secrets.push(value.to_owned());
                }
                if let Some((scheme, token)) = value.split_once(' ')
                    && scheme.eq_ignore_ascii_case("bearer")
                    && !token.trim().is_empty()
                {
                    secrets.push(token.trim().to_owned());
                }
                let mut value = HeaderValue::from_str(value).context("MCP 请求头值无效")?;
                value.set_sensitive(true);
                custom.insert(name, value);
            }
        }
        secrets.sort_unstable_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        secrets.dedup();
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(8))
            .build()
            .map_err(network_error)?;
        Ok(Self {
            client,
            url,
            custom,
            secrets,
            session: None,
            version: Some(modern::VERSION),
            catalog: None,
        })
    }

    pub(super) fn is_modern(&self) -> bool {
        self.version == Some(modern::VERSION)
    }

    pub(super) fn has_session(&self) -> bool {
        self.session.is_some()
    }

    fn redact_text(&self, text: &mut String) {
        for secret in &self.secrets {
            if text.contains(secret) {
                *text = text.replace(secret, "[已隐藏]");
            }
        }
    }

    // A provider can echo its header back in nested content or metadata.
    // Preserve numeric quote data and protocol cursors on the wire.
    pub(super) fn redact(&self, value: &mut Value) {
        if self.secrets.is_empty() {
            return;
        }
        match value {
            Value::String(text) => self.redact_text(text),
            Value::Array(items) => items.iter_mut().for_each(|item| self.redact(item)),
            Value::Object(object) => {
                let keys: Vec<_> = object
                    .keys()
                    .filter(|key| self.secrets.iter().any(|s| key.contains(s)))
                    .cloned()
                    .collect();
                for mut key in keys {
                    if let Some(data) = object.remove(&key) {
                        self.redact_text(&mut key);
                        object.entry(key).or_insert(data);
                    }
                }
                object.values_mut().for_each(|item| self.redact(item));
            }
            _ => {}
        }
    }

    fn request(&self, method: Method) -> reqwest::RequestBuilder {
        let mut request = self
            .client
            .request(method, self.url.clone())
            .headers(self.custom.clone());
        if let Some(session) = &self.session {
            request = request.header(SESSION_ID, session);
        }
        if let Some(version) = self.version {
            request = request.header(VERSION, version);
        }
        request
    }

    async fn post(&self, msg: &Value) -> Result<Response> {
        let body = serde_json::to_vec(msg)?;
        ensure!(body.len() <= MAX_BYTES, "MCP 请求大小超过上限");
        let mut request = self.request(Method::POST);
        if self.is_modern() {
            request = request.headers(modern::headers(msg, self.catalog.as_ref())?);
        }
        let response = request
            .header(ACCEPT, "application/json, text/event-stream")
            .header(CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await
            .map_err(network_error)?;
        Ok(response)
    }

    pub(super) async fn control(&self, msg: &Value) -> Result<()> {
        let reply = checked_status(self.post(msg).await?)?;
        if reply.status() == StatusCode::OK {
            let bytes = control_body(reply).await?;
            if bytes.iter().all(u8::is_ascii_whitespace) {
                return Ok(());
            }
            // HiThink returns a chunked HTTP 200 JSON-RPC acknowledgement with
            // a server-generated ID for the client's ID-less notification.
            let ack: Value = serde_json::from_slice(&bytes).context("MCP 服务未确认协议通知")?;
            ensure!(ack["jsonrpc"] == "2.0", "MCP 服务未确认协议通知");
            if let Some(error) = ack.get("error") {
                return Err(self.rpc_error(error));
            }
            ensure!(
                msg.get("id").is_none() && ack["result"]["_notification_handled"] == true,
                "MCP 服务未确认协议通知"
            );
            return Ok(());
        }
        ensure!(
            reply.status() == StatusCode::ACCEPTED || reply.status() == StatusCode::NO_CONTENT,
            "MCP 服务未确认协议通知"
        );
        Ok(())
    }

    pub(super) async fn exchange(&mut self, msg: &Value, budget: &mut Budget) -> Result<Value> {
        let Some(id) = msg["id"].as_u64() else {
            self.control(msg).await?;
            return Ok(Value::Null);
        };
        let response = self.post(msg).await?;
        let status = response.status();
        let discovery_probe = self.is_modern() && id == 0 && msg["method"] == "server/discover";
        if matches!(status, StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND)
            || discovery_probe && status == StatusCode::METHOD_NOT_ALLOWED
        {
            let bytes = control_body(response).await?;
            let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            if discovery_probe
                && (status == StatusCode::NOT_FOUND && bytes.iter().all(u8::is_ascii_whitespace)
                    || legacy_probe_error(&body, status))
            {
                return Ok(Value::Null);
            }
            if let Some(error) = body.get("error") {
                bail!("MCP HTTP {status}（{}）", self.rpc_error(error));
            }
            bail!("MCP 行情请求失败（HTTP {status}）");
        }
        let response = checked_status(response)?;
        if msg["method"] == "initialize"
            && let Some(value) = response.headers().get(SESSION_ID)
        {
            let bytes = value.as_bytes();
            ensure!(
                !bytes.is_empty() && bytes.len() <= 4096 && bytes.iter().all(u8::is_ascii_graphic),
                "MCP 会话标识无效"
            );
            let mut value = value.clone();
            value.set_sensitive(true);
            self.session = Some(value);
        }
        self.receive(response, id, budget).await
    }

    async fn receive(&self, mut response: Response, id: u64, budget: &mut Budget) -> Result<Value> {
        let mut last_event = None;
        let mut retry_delay = Duration::from_millis(500);
        let mut resumes = 0;
        loop {
            let media = response
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .unwrap_or("")
                .split(';')
                .next()
                .unwrap_or("")
                .trim();
            let is_json = media.eq_ignore_ascii_case("application/json");
            ensure!(
                is_json || media.eq_ignore_ascii_case("text/event-stream"),
                "MCP 需要 application/json 或 text/event-stream 响应"
            );
            ensure!(
                response
                    .content_length()
                    .is_none_or(|n| n <= budget.bytes_left as u64),
                "MCP 响应大小超过上限"
            );
            let mut body = response.bytes_stream().map(|chunk| {
                let chunk = chunk.map_err(|_| {
                    io::Error::new(io::ErrorKind::ConnectionAborted, "MCP 响应流中断")
                })?;
                budget.bytes_left =
                    budget.bytes_left.checked_sub(chunk.len()).ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidData, "MCP 响应大小超过上限")
                    })?;
                Ok::<_, io::Error>(chunk)
            });
            if is_json {
                let mut bytes = Vec::new();
                while let Some(chunk) = body.next().await {
                    bytes.extend_from_slice(&chunk?);
                }
                let frame = serde_json::from_slice(&bytes).context("MCP 响应不是有效 JSON")?;
                return match self.frame(frame, id)? {
                    Frame::Result(result) => Ok(result),
                    _ => bail!("MCP JSON 响应未返回所请求的结果"),
                };
            }

            let mut events = SseByteStream::new(body);
            while let Some(event) = events.next().await {
                let event = match event {
                    Ok(event) => event,
                    Err(sse_stream::Error::Body(error))
                        if error
                            .downcast_ref::<io::Error>()
                            .is_some_and(|e| e.kind() == io::ErrorKind::ConnectionAborted) =>
                    {
                        break;
                    }
                    Err(error) => bail!("MCP 事件流读取失败（{error}）"),
                };
                if let Some(event_id) = event.id {
                    last_event = if event_id.is_empty() {
                        None
                    } else {
                        ensure!(event_id.len() <= 4096, "MCP 事件标识过长");
                        Some(HeaderValue::from_str(&event_id).context("MCP 事件标识无效")?)
                    };
                }
                if let Some(delay) = event.retry {
                    retry_delay = Duration::from_millis(delay);
                }
                if let Some(data) = event.data.filter(|s| !s.is_empty())
                    && matches!(event.event.as_deref(), None | Some("" | "message"))
                {
                    let frame = serde_json::from_str(&data).context("MCP 事件内容不是有效 JSON")?;
                    match self.frame(frame, id)? {
                        Frame::Result(result) => return Ok(result),
                        Frame::Reply(reply) => {
                            ensure!(!self.is_modern(), "MCP 事件流不能发起独立请求");
                            self.control(&reply).await?;
                        }
                        Frame::Notification => {}
                    }
                }
                tokio::task::yield_now().await;
            }

            ensure!(!self.is_modern(), "MCP 事件流在返回结果前已关闭");
            // A resumable SSE stream is continued with GET. Reposting tools/call
            // after an uncertain network result could execute the tool twice.
            let cursor = last_event
                .as_ref()
                .context("MCP 事件流在返回结果前已关闭")?;
            ensure!(resumes < 2, "MCP 事件流恢复超过上限");
            resumes += 1;
            tokio::time::sleep(retry_delay.min(super::OPERATION_TIMEOUT)).await;
            response = checked_status(
                self.request(Method::GET)
                    .header(ACCEPT, "text/event-stream")
                    .header("last-event-id", cursor)
                    .send()
                    .await
                    .map_err(network_error)?,
            )?;
        }
    }

    fn frame(&self, mut msg: Value, expected: u64) -> Result<Frame> {
        ensure!(msg["jsonrpc"] == "2.0", "MCP 响应不是 JSON-RPC 2.0 消息");
        if self.is_modern() && expected == 0 && legacy_probe_error(&msg, StatusCode::OK) {
            return Ok(Frame::Result(Value::Null));
        }
        if let Some(method) = msg["method"].as_str() {
            let Some(id) = msg.get("id") else {
                return Ok(Frame::Notification);
            };
            ensure!(
                id.is_i64() || id.is_u64() || id.is_string(),
                "MCP 服务端请求标识无效"
            );
            let reply = if method == "ping" {
                json!({"jsonrpc":"2.0","id":id,"result":{}})
            } else {
                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}})
            };
            return Ok(Frame::Reply(reply));
        }
        ensure!(
            msg["id"].as_u64() == Some(expected),
            "MCP 响应标识与请求不符"
        );
        match (msg.get("result"), msg.get("error")) {
            (Some(result), None) if result.is_object() => {
                if self.is_modern() {
                    ensure!(
                        result["resultType"] != "input_required",
                        "MCP 行情工具需要额外的交互输入"
                    );
                    ensure!(
                        result["resultType"] == "complete",
                        "MCP 返回了未知的结果类型"
                    );
                }
                Ok(Frame::Result(msg["result"].take()))
            }
            (None, Some(error)) => Err(self.rpc_error(error)),
            _ => bail!("MCP JSON-RPC 响应缺少有效结果"),
        }
    }

    fn rpc_error(&self, error: &Value) -> anyhow::Error {
        let Some(code) = error["code"].as_i64() else {
            return anyhow!("MCP 错误响应缺少错误码");
        };
        let mut message = error["message"].as_str().unwrap_or("").to_owned();
        self.redact_text(&mut message);
        let message: String = message
            .chars()
            .filter(|c| !c.is_control())
            .take(240)
            .collect();
        anyhow!("MCP JSON-RPC 错误 {code}（{message}）")
    }

    pub(super) async fn close(&self) {
        let _ = self.request(Method::DELETE).send().await;
    }
}

async fn control_body(mut response: Response) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        ensure!(
            bytes.len() + chunk.len() <= 64 * 1024,
            "MCP HTTP {}，控制响应超过上限",
            response.status()
        );
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn legacy_probe_error(message: &Value, status: StatusCode) -> bool {
    // HiThink uses 405 for an unsupported RPC method on its valid POST endpoint.
    // A bare 405 could instead mean POST itself is unavailable at this address.
    if status == StatusCode::METHOD_NOT_ALLOWED {
        return message["id"].as_u64() == Some(0)
            && message["error"]["code"].as_i64() == Some(-32601);
    }
    if !message["id"].is_null() && message["id"].as_u64() != Some(0) {
        return false;
    }
    let error = &message["error"];
    match error["code"].as_i64() {
        Some(-32022) => error["data"]["supported"]
            .as_array()
            .is_some_and(|versions| {
                versions
                    .iter()
                    .any(|v| v.as_str().is_some_and(|v| LEGACY.contains(&v)))
                    && !versions.iter().any(|v| v == modern::VERSION)
            }),
        Some(-32020 | -32021) => false,
        Some(-32601 | -32600 | -32002) => true,
        _ => status == StatusCode::BAD_REQUEST,
    }
}

enum Frame {
    Result(Value),
    Reply(Value),
    Notification,
}

fn checked_status(response: Response) -> Result<Response> {
    let status = response.status();
    match status {
        code if code.is_success() => Ok(response),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            bail!("MCP HTTP {status}，请检查行情密钥及接口权限")
        }
        StatusCode::TOO_MANY_REQUESTS => bail!("MCP HTTP {status}，行情服务已限流"),
        code if code.is_redirection() => bail!("MCP HTTP {status}，请使用最终服务地址"),
        _ => bail!("MCP 行情请求失败（HTTP {status}）"),
    }
}

fn network_error(error: reqwest::Error) -> anyhow::Error {
    if error.is_timeout() {
        anyhow!("MCP 行情连接超时")
    } else if error.is_connect() {
        anyhow!("无法连接 MCP 行情服务，请检查网络、地址和 TLS 证书")
    } else {
        anyhow!("MCP 行情 HTTP 请求失败")
    }
}
