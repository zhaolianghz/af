use super::{LEGACY, modern, redact::Credentials};
use anyhow::{Result, anyhow, bail, ensure};
use reqwest::StatusCode;
use serde_json::{Value, json};

pub(super) struct Protocol {
    pub(super) version: Option<&'static str>,
    pub(super) catalog: Option<modern::Catalog>,
    secrets: Credentials,
}

impl Protocol {
    pub(super) fn new(mut secrets: Credentials) -> Self {
        secrets.prepare();
        Self {
            version: Some(modern::VERSION),
            catalog: None,
            secrets,
        }
    }
    pub(super) fn is_modern(&self) -> bool {
        self.version == Some(modern::VERSION)
    }

    pub(super) fn redact(&self, value: &mut Value) {
        self.secrets.redact(value);
    }

    pub(super) fn frame(&self, mut msg: Value, expected: u64) -> Result<Frame> {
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

    pub(super) fn rpc_error(&self, error: &Value) -> anyhow::Error {
        let Some(code) = error["code"].as_i64() else {
            return anyhow!("MCP 错误响应缺少错误码");
        };
        let mut message = error["message"].as_str().unwrap_or("").to_owned();
        self.secrets.text(&mut message);
        let message: String = message
            .chars()
            .filter(|c| !c.is_control())
            .take(240)
            .collect();
        anyhow!("MCP JSON-RPC 错误 {code}（{message}）")
    }
}

pub(super) fn legacy_probe_error(message: &Value, status: StatusCode) -> bool {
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

pub(super) enum Frame {
    Result(Value),
    Reply(Value),
    Notification,
}
