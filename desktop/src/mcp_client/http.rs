use std::io;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail, ensure};
use futures_util::StreamExt;
use reqwest::{
    Client, Method, Response, StatusCode, Url,
    header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue},
};
use serde_json::Value;
use sse_stream::SseByteStream;

use super::{
    Budget, MAX_BYTES, modern,
    protocol::{Frame, Protocol, legacy_probe_error},
};

const SESSION_ID: &str = "mcp-session-id";
const VERSION: &str = "mcp-protocol-version";

pub(super) struct Endpoint {
    client: Client,
    url: Url,
    custom: HeaderMap,
    session: Option<HeaderValue>,
}

impl Endpoint {
    pub(super) fn new(config: &Value) -> Result<(Self, Protocol)> {
        let raw = config["url"].as_str().context("缺少行情 MCP 地址")?;
        let url = http_url(raw)?;
        let mut custom = HeaderMap::new();
        let mut secrets = super::redact::Credentials::default();
        secrets.url(raw, &url);
        if let Some(headers) = config.get("headers") {
            for (name, value) in headers.as_object().context("MCP headers 必须为对象")? {
                let value = value.as_str().context("MCP 请求头需要字符串值")?;
                let (name, header) = http_header(name, value)?;
                secrets.header(name.as_str(), value);
                ensure!(
                    custom.insert(name, header).is_none(),
                    "MCP 配置含重复请求头"
                );
            }
        }
        let mut client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(8));
        if url.scheme() == "http" {
            // Plain HTTP is restricted to loopback. Never route it through a remote proxy.
            client = client.no_proxy();
        }
        let client = client.build().map_err(network_error)?;
        Ok((
            Self {
                client,
                url,
                custom,
                session: None,
            },
            Protocol::new(secrets),
        ))
    }

    pub(super) fn has_session(&self) -> bool {
        self.session.is_some()
    }

    fn request(&self, method: Method, protocol: &Protocol) -> reqwest::RequestBuilder {
        let mut request = self
            .client
            .request(method, self.url.clone())
            .headers(self.custom.clone());
        if let Some(session) = &self.session {
            request = request.header(SESSION_ID, session);
        }
        if let Some(version) = protocol.version {
            request = request.header(VERSION, version);
        }
        request
    }

    async fn post(&self, msg: &Value, protocol: &Protocol) -> Result<Response> {
        let body = serde_json::to_vec(msg)?;
        ensure!(body.len() <= MAX_BYTES, "MCP 请求大小超过上限");
        let mut request = self.request(Method::POST, protocol);
        if protocol.is_modern() {
            request = request.headers(modern::headers(msg, protocol.catalog.as_ref())?);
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

    pub(super) async fn control(&self, msg: &Value, protocol: &Protocol) -> Result<()> {
        let reply = checked_status(self.post(msg, protocol).await?)?;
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
                return Err(protocol.rpc_error(error));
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

    pub(super) async fn exchange(
        &mut self,
        msg: &Value,
        budget: &mut Budget,
        protocol: &Protocol,
    ) -> Result<Value> {
        let Some(id) = msg["id"].as_u64() else {
            self.control(msg, protocol).await?;
            return Ok(Value::Null);
        };
        let response = self.post(msg, protocol).await?;
        let status = response.status();
        let discovery_probe = protocol.is_modern() && id == 0 && msg["method"] == "server/discover";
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
                bail!("MCP HTTP {status}（{}）", protocol.rpc_error(error));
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
        self.receive(response, id, budget, protocol).await
    }

    async fn receive(
        &self,
        mut response: Response,
        id: u64,
        budget: &mut Budget,
        protocol: &Protocol,
    ) -> Result<Value> {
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
                return match protocol.frame(frame, id)? {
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
                    Err(_) => bail!("MCP 事件流读取失败"),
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
                    match protocol.frame(frame, id)? {
                        Frame::Result(result) => return Ok(result),
                        Frame::Reply(reply) => {
                            ensure!(!protocol.is_modern(), "MCP 事件流不能发起独立请求");
                            self.control(&reply, protocol).await?;
                        }
                        Frame::Notification => {}
                    }
                }
                tokio::task::yield_now().await;
            }

            ensure!(!protocol.is_modern(), "MCP 事件流在返回结果前已关闭");
            // A resumable SSE stream is continued with GET. Reposting tools/call
            // after an uncertain network result could execute the tool twice.
            let cursor = last_event
                .as_ref()
                .context("MCP 事件流在返回结果前已关闭")?;
            ensure!(resumes < 2, "MCP 事件流恢复超过上限");
            resumes += 1;
            tokio::time::sleep(retry_delay.min(super::OPERATION_TIMEOUT)).await;
            response = checked_status(
                self.request(Method::GET, protocol)
                    .header(ACCEPT, "text/event-stream")
                    .header("last-event-id", cursor)
                    .send()
                    .await
                    .map_err(network_error)?,
            )?;
        }
    }

    pub(super) async fn close(&self, protocol: &Protocol) {
        let _ = self.request(Method::DELETE, protocol).send().await;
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

pub(crate) fn http_url(raw: &str) -> Result<Url> {
    let url = Url::parse(raw).map_err(|_| anyhow!("行情 MCP 地址格式错误"))?;
    let loopback = match url.host() {
        Some(url::Host::Domain(host)) => {
            host.trim_end_matches('.').eq_ignore_ascii_case("localhost")
        }
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => {
            ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|ip| ip.is_loopback())
        }
        None => false,
    };
    ensure!(
        url.has_host()
            && (url.scheme() == "https" || url.scheme() == "http" && loopback)
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none(),
        "行情 MCP 需要 HTTPS 地址，本机回环服务可使用 HTTP；地址不能包含用户名、密码或片段"
    );
    Ok(url)
}

pub(crate) fn http_header(name: &str, value: &str) -> Result<(HeaderName, HeaderValue)> {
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
    let mut value = HeaderValue::from_str(value).context("MCP 请求头值无效")?;
    value.set_sensitive(true);
    Ok((name, value))
}
