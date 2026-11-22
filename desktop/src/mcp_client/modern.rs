//! Routing headers for the stateless 2026-07-28 Streamable HTTP binding.

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde_json::{Value, json};

pub(super) const VERSION: &str = "2026-07-28";
pub(super) type Catalog = HashMap<String, Vec<Parameter>>;

pub(super) fn metadata() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion":VERSION,
        "io.modelcontextprotocol/clientInfo":{"name":"af-desktop","version":env!("CARGO_PKG_VERSION")},
        "io.modelcontextprotocol/clientCapabilities":{}
    })
}

pub(super) struct Parameter {
    header: HeaderName,
    pointer: String,
    kind: String,
}

pub(super) fn parameters(schema: &Value) -> Result<Vec<Parameter>> {
    let mut rules = Vec::new();
    visit(schema, Some(""), &mut rules, &mut HashSet::new())?;
    Ok(rules)
}

fn visit(
    schema: &Value,
    path: Option<&str>,
    rules: &mut Vec<Parameter>,
    names: &mut HashSet<HeaderName>,
) -> Result<()> {
    if let Some(items) = schema.as_array() {
        for child in items {
            visit(child, None, rules, names)?;
        }
    }
    let Some(fields) = schema.as_object() else {
        return Ok(());
    };
    if let Some(tag) = fields.get("x-mcp-header") {
        let pointer = path
            .filter(|p| !p.is_empty())
            .context("x-mcp-header 需要位于属性路径上")?;
        let suffix = tag.as_str().context("x-mcp-header 需要请求头名称")?;
        HeaderName::from_bytes(suffix.as_bytes()).context("x-mcp-header 名称无效")?;
        let header = HeaderName::from_bytes(format!("mcp-param-{suffix}").as_bytes())?;
        ensure!(
            names.insert(header.clone()) && rules.len() < 128,
            "MCP 参数请求头重复或过多"
        );
        let kind = schema["type"].as_str().unwrap_or("");
        ensure!(
            matches!(kind, "integer" | "boolean" | "string"),
            "MCP 参数请求头需要简单类型"
        );
        rules.push(Parameter {
            header,
            pointer: pointer.to_owned(),
            kind: kind.to_owned(),
        });
    }
    for (key, value) in fields {
        match key.as_str() {
            "properties" | "$defs" | "definitions" | "dependencies" | "dependentSchemas"
            | "patternProperties" => {
                if let Some(properties) = value.as_object() {
                    for (name, child) in properties {
                        let pointer = path.filter(|_| key == "properties").map(|parent| {
                            format!("{parent}/{}", name.replace('~', "~0").replace('/', "~1"))
                        });
                        visit(child, pointer.as_deref(), rules, names)?;
                    }
                }
            }
            // These keywords contain instance data, not schema annotations.
            "default" | "const" | "enum" | "examples" | "dependentRequired" | "x-mcp-header" => {}
            _ => visit(value, None, rules, names)?,
        }
    }
    Ok(())
}

fn encode(text: &str) -> Result<HeaderValue> {
    let encode = text.starts_with([' ', '\t'])
        || text.ends_with([' ', '\t'])
        || text
            .bytes()
            .any(|c| c != b'\t' && !(0x20..=0x7e).contains(&c))
        || (text.starts_with("=?base64?") && text.ends_with("?="));
    let mut value = if encode {
        HeaderValue::from_str(&format!("=?base64?{}?=", STANDARD.encode(text)))?
    } else {
        HeaderValue::from_str(text)?
    };
    value.set_sensitive(true);
    Ok(value)
}

pub(super) fn headers(message: &Value, catalog: Option<&Catalog>) -> Result<HeaderMap> {
    let method = message["method"].as_str().context("MCP 请求缺少方法")?;
    let mut headers = HeaderMap::new();
    headers.insert("mcp-method", HeaderValue::from_str(method)?);
    if method != "tools/call" {
        return Ok(headers);
    }
    let name = message["params"]["name"]
        .as_str()
        .context("MCP 缺少工具名称")?;
    headers.insert("mcp-name", encode(name)?);
    let rules = catalog
        .and_then(|tools| tools.get(name))
        .context("MCP 工具不在当前可调用目录中")?;
    let arguments = &message["params"]["arguments"];
    for rule in rules {
        let Some(value) = arguments.pointer(&rule.pointer).filter(|x| !x.is_null()) else {
            continue;
        };
        let value = match rule.kind.as_str() {
            "string" => encode(value.as_str().context("MCP 请求头参数需要文本")?)?,
            "boolean" => encode(if value.as_bool().context("MCP 请求头参数需要布尔值")? {
                "true"
            } else {
                "false"
            })?,
            "integer" => {
                let n = value
                    .as_f64()
                    .filter(|n| n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0)
                    .context("MCP 请求头参数需要安全整数")?;
                encode(&(n as i64).to_string())?
            }
            _ => bail!("MCP 请求头参数类型无效"),
        };
        headers.insert(&rule.header, value);
    }
    Ok(headers)
}
