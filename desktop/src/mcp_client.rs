//! Streamable HTTP and stdio tools client for MCP 2026-07-28 and the 2025 handshake revisions.
//! A quote batch can discover and call tools on one negotiated connection.

mod http;
mod modern;
mod protocol;
mod redact;
mod stdio;
pub(crate) use http::{http_header, http_url};
use protocol::Protocol;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::{Value, json};
use tokio::runtime::{Builder, Runtime};
use tokio::time::{Instant, sleep_until, timeout};

const LEGACY: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26"];
const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_PAGES: usize = 64;
const MAX_TOOLS: usize = 4096;
const OPERATION_TIMEOUT: Duration = Duration::from_secs(45);
const CLEANUP_TIMEOUT: Duration = Duration::from_millis(750);

struct Budget {
    deadline: Instant,
    bytes_left: usize,
}

impl Budget {
    fn new() -> Self {
        Self {
            deadline: Instant::now() + OPERATION_TIMEOUT,
            bytes_left: MAX_BYTES,
        }
    }
}

pub(crate) struct Session<'a> {
    runtime: &'a Runtime,
    transport: Transport,
    protocol: Protocol,
    poll: &'a dyn Fn() -> Result<()>,
    next_id: u64,
    server_info: Value,
    has_tools: bool,
}

pub(crate) fn with_session<T>(
    config: &Value,
    offline: bool,
    poll: &dyn Fn() -> Result<()>,
    action: impl FnOnce(&mut Session<'_>) -> Result<T>,
) -> Result<T> {
    ensure!(!offline, "离线模式下无法连接 MCP 行情服务");
    poll()?;
    let runtime = Builder::new_current_thread().enable_all().build()?;
    let (transport, protocol) = {
        let _entered = runtime.enter();
        match config["transport"].as_str() {
            Some("http") => {
                let (wire, protocol) = http::Endpoint::new(config)?;
                (Transport::Http(wire), protocol)
            }
            Some("stdio") => {
                let (wire, protocol) = stdio::Endpoint::new(config)?;
                (Transport::Stdio(wire), protocol)
            }
            _ => bail!("MCP 支持 Streamable HTTP 与 stdio 传输"),
        }
    };
    let result = {
        let mut session = Session {
            runtime: &runtime,
            transport,
            protocol,
            poll,
            next_id: 0,
            server_info: Value::Null,
            has_tools: false,
        };
        session.initialize().and_then(|()| action(&mut session))
    };
    // The operating system's blocking DNS resolver can outlive a cancelled
    // request. The caller must not wait for it after dropping the connection.
    runtime.shutdown_background();
    result
}

impl Session<'_> {
    fn initialize(&mut self) -> Result<()> {
        let mut budget = Budget::new();
        let mut discovery = self.request("server/discover", json!({}), &mut budget)?;
        if !discovery.is_null() {
            let supported = discovery["supportedVersions"]
                .as_array()
                .context("MCP 服务未声明支持的协议版本")?;
            if supported.iter().any(|v| v == modern::VERSION) {
                ensure!(
                    discovery["capabilities"].is_object(),
                    "MCP 服务缺少能力声明"
                );
                self.has_tools = discovery["capabilities"]["tools"].is_object();
                self.server_info = discovery["_meta"]
                    .get_mut("io.modelcontextprotocol/serverInfo")
                    .map(Value::take)
                    .unwrap_or(Value::Null);
                self.protocol.redact(&mut self.server_info);
                return Ok(());
            }
            ensure!(
                supported
                    .iter()
                    .any(|v| v.as_str().is_some_and(|v| LEGACY.contains(&v))),
                "MCP 行情服务没有兼容的协议版本"
            );
        }
        // No modern metadata or routing headers belong on a legacy handshake.
        self.protocol.version = None;
        let mut init = self.request(
            "initialize",
            json!({
                "protocolVersion": LEGACY[0],
                "capabilities": {},
                "clientInfo": {"name": "af-desktop", "version": env!("CARGO_PKG_VERSION")}
            }),
            &mut budget,
        )?;
        let version = init["protocolVersion"]
            .as_str()
            .context("MCP 缺少协议版本")?;
        self.protocol.version = Some(
            LEGACY
                .iter()
                .copied()
                .find(|v| *v == version)
                .context("MCP 行情服务返回了不支持的协议版本")?,
        );
        ensure!(
            init["serverInfo"]["name"].is_string()
                && init["serverInfo"]["version"].is_string()
                && init["capabilities"].is_object(),
            "MCP 初始化响应缺少服务信息或能力声明"
        );
        self.has_tools = init["capabilities"]["tools"].is_object();
        self.server_info = init["serverInfo"].take();
        self.protocol.redact(&mut self.server_info);
        self.exchange(
            json!({"jsonrpc":"2.0", "method":"notifications/initialized"}),
            &mut budget,
        )?;
        Ok(())
    }

    pub(crate) fn discover(&mut self) -> Result<Value> {
        let mut tools = Vec::new();
        let mut headers = modern::Catalog::new();
        if self.has_tools {
            let mut budget = Budget::new();
            let mut cursors = HashSet::new();
            let mut names = HashSet::new();
            let mut params = json!({});
            loop {
                ensure!(cursors.len() < MAX_PAGES, "MCP 工具目录分页超过上限");
                let mut page = self.request("tools/list", params, &mut budget)?;
                let entries = page["tools"]
                    .as_array_mut()
                    .context("MCP 工具目录缺少 tools 数组")?;
                ensure!(
                    tools.len() + entries.len() <= MAX_TOOLS,
                    "MCP 工具数量超过上限"
                );
                for entry in entries.drain(..) {
                    let name = entry["name"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .context("MCP 工具缺少名称")?;
                    ensure!(
                        entry["inputSchema"].is_object(),
                        "MCP 工具缺少 inputSchema 对象"
                    );
                    if self.protocol.is_modern() {
                        let rules = if matches!(self.transport, Transport::Http(_)) {
                            let Ok(rules) = modern::parameters(&entry["inputSchema"]) else {
                                continue;
                            };
                            rules
                        } else {
                            Vec::new()
                        };
                        headers.insert(name.to_owned(), rules);
                    }
                    ensure!(names.insert(name.to_owned()), "MCP 工具目录含有重复名称");
                    tools.push(entry);
                }
                match page.get("nextCursor") {
                    None | Some(Value::Null) => break,
                    Some(Value::String(next)) => {
                        ensure!(
                            cursors.insert(next.clone()),
                            "MCP 工具目录重复返回同一分页游标"
                        );
                        params = json!({"cursor": next});
                    }
                    _ => bail!("MCP 分页游标格式错误"),
                }
            }
        }
        if self.protocol.is_modern() {
            self.protocol.catalog = Some(headers);
        }
        let mut tools = Value::Array(tools);
        self.protocol.redact(&mut tools);
        let mut catalog =
            json!({"server_info":self.server_info,"protocol_version":self.protocol.version});
        catalog["tools"] = tools;
        Ok(catalog)
    }

    pub(crate) fn invoke(&mut self, tool: &str, arguments: &Value) -> Result<Value> {
        ensure!(self.has_tools, "MCP 行情服务未声明工具能力");
        ensure!(
            !tool.is_empty() && arguments.is_object(),
            "MCP 工具需要名称和 JSON 对象参数"
        );
        if self.protocol.is_modern() && self.protocol.catalog.is_none() {
            self.discover()?;
        }
        if self.protocol.is_modern() {
            ensure!(
                self.protocol
                    .catalog
                    .as_ref()
                    .is_some_and(|c| c.contains_key(tool)),
                "MCP 工具不在当前可调用目录中"
            );
        }
        let mut result = self.request(
            "tools/call",
            json!({"name":tool,"arguments":arguments}),
            &mut Budget::new(),
        )?;
        ensure!(
            result["content"].is_array() && result.get("isError").is_none_or(Value::is_boolean),
            "MCP 工具响应缺少有效的 content 或 isError 字段"
        );
        self.protocol.redact(&mut result);
        Ok(result)
    }

    fn request(&mut self, method: &str, mut params: Value, budget: &mut Budget) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        if self.protocol.is_modern() {
            params["_meta"] = modern::metadata();
        }
        self.exchange(
            json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}),
            budget,
        )
    }

    fn exchange(&mut self, message: Value, budget: &mut Budget) -> Result<Value> {
        (self.poll)()?;
        let deadline = budget.deadline;
        let wait = self.runtime.block_on(async {
            tokio::select! {
                biased;
                why = interrupted(self.poll, deadline) => Err(why),
                response = self.transport.exchange(&message, budget, &self.protocol) => Ok(response),
            }
        });
        match wait {
            Ok(response) => response,
            Err(why) => {
                if let Some(id) = message.get("id")
                    && message["method"] != "initialize"
                    && (!self.protocol.is_modern() || matches!(self.transport, Transport::Stdio(_)))
                {
                    let cancel = json!({"jsonrpc":"2.0", "method":"notifications/cancelled",
                        "params":{"requestId":id,"reason":"Client stopped waiting"}});
                    self.runtime.block_on(async {
                        let _ = timeout(
                            CLEANUP_TIMEOUT,
                            self.transport.control(&cancel, &self.protocol),
                        )
                        .await;
                    });
                }
                Err(why)
            }
        }
    }
}

async fn interrupted(poll: &dyn Fn() -> Result<()>, deadline: Instant) -> anyhow::Error {
    loop {
        let now = Instant::now();
        if now >= deadline {
            return anyhow!("MCP 行情请求超时");
        }
        sleep_until(deadline.min(now + Duration::from_millis(100))).await;
        if let Err(error) = poll() {
            return error;
        }
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        self.runtime.block_on(async {
            match &mut self.transport {
                Transport::Http(endpoint) if endpoint.has_session() => {
                    let _ = timeout(CLEANUP_TIMEOUT, endpoint.close(&self.protocol)).await;
                }
                Transport::Stdio(endpoint) => endpoint.close().await,
                _ => {}
            }
        });
    }
}

enum Transport {
    Http(http::Endpoint),
    Stdio(stdio::Endpoint),
}

impl Transport {
    async fn exchange(
        &mut self,
        message: &Value,
        budget: &mut Budget,
        protocol: &Protocol,
    ) -> Result<Value> {
        match self {
            Self::Http(wire) => wire.exchange(message, budget, protocol).await,
            Self::Stdio(wire) => wire.exchange(message, budget, protocol).await,
        }
    }

    async fn control(&mut self, message: &Value, protocol: &Protocol) -> Result<()> {
        match self {
            Self::Http(wire) => wire.control(message, protocol).await,
            Self::Stdio(wire) => wire.send(message).await,
        }
    }
}

// Opaque path components can be credentials. Standard endpoint paths carry no secret.
pub(crate) fn public_route(segment: &str) -> bool {
    matches!(segment, "" | "api" | "v1" | "v2" | "mcp" | "a-share")
}
