use crate::mcp_client::{http_header, http_url, public_route};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

type Strings = BTreeMap<String, String>;

#[derive(Serialize, Deserialize)]
#[serde(tag = "transport", rename_all = "lowercase")]
pub(super) enum Definition {
    Http {
        url: String,
        headers: Strings,
    },
    Stdio {
        command: String,
        args: Vec<String>,
        env: Strings,
        #[serde(skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
    },
}

pub(super) fn parse(config: &Value) -> Result<BTreeMap<String, Definition>> {
    ensure!(
        serde_json::to_vec(config)?.len() <= 1024 * 1024,
        "导入的 MCP 配置超过 1 MiB"
    );
    let root = config.as_object().context("MCP 配置需要 JSON 对象")?;
    let servers = ["mcpServers", "servers", "mcp_servers"]
        .into_iter()
        .find_map(|key| root.get(key));
    let mut result = BTreeMap::new();
    let mut insert = |name: &str, value: &Value| -> Result<()> {
        ensure!(
            !name.trim().is_empty()
                && name == name.trim()
                && name.chars().count() <= 128
                && !name.chars().any(char::is_control)
                && !name.contains("://")
                && !name.contains(['?', '=', '#']),
            "MCP 服务需要 1–128 字的显示名称"
        );
        result.insert(name.to_owned(), Definition::from_input(value)?);
        Ok(())
    };
    if servers.is_none() && root.get("name").is_some_and(Value::is_string) {
        insert(root["name"].as_str().unwrap(), config)?;
    } else {
        let entries = match servers {
            Some(v) => v
                .as_object()
                .context("MCP 服务清单需要按名称组织的 JSON 对象")?,
            None => root,
        };
        ensure!(
            !entries.is_empty() && entries.len() <= 256,
            "请提供 1–256 个命名的 MCP 服务"
        );
        for (name, value) in entries {
            insert(name, value)?;
        }
    }
    Ok(result)
}

fn string(value: &Value) -> Result<String> {
    let text = value.as_str().context("MCP 配置参数需要字符串")?;
    ensure!(!text.contains('\0'), "MCP 配置参数包含无效字符");
    Ok(text.to_owned())
}

fn array(value: Option<&Value>) -> Result<Vec<String>> {
    match value {
        None => Ok(Vec::new()),
        Some(v) => v
            .as_array()
            .context("MCP 参数列表需要数组")?
            .iter()
            .map(string)
            .collect(),
    }
}

fn fields(value: Option<&Value>) -> Result<Strings> {
    match value {
        None => Ok(Strings::new()),
        Some(v) => v
            .as_object()
            .context("MCP 环境变量或请求头需要对象")?
            .iter()
            .map(|(k, v)| Ok((k.clone(), string(v)?)))
            .collect(),
    }
}

fn first<'a>(object: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|key| object.get(*key))
}

fn valid_variable(name: &str) -> bool {
    name.as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn reference(name: &str) -> Result<String> {
    ensure!(valid_variable(name), "MCP 环境变量名称无效");
    Ok(format!("${{{name}}}"))
}

// No shell evaluation or recursive expansion. Only explicitly imported string fields use this syntax.
fn expand(text: &str, mut lookup: impl FnMut(&str) -> Result<String>) -> Result<String> {
    let mut output = String::new();
    let mut rest = text;
    while let Some((literal, after)) = rest.split_once("${") {
        output.push_str(literal);
        let (variable, tail) = after
            .split_once('}')
            .context("MCP 环境变量引用缺少右花括号")?;
        let name = variable.strip_prefix("env:").unwrap_or(variable);
        ensure!(valid_variable(name), "MCP 环境变量引用格式无效");
        output.push_str(&lookup(name)?);
        rest = tail;
    }
    output.push_str(rest);
    Ok(output)
}

impl Definition {
    fn from_input(input: &Value) -> Result<Self> {
        let cfg = input.as_object().context("MCP 服务定义需要对象")?;
        let url = first(cfg, &["url", "serverUrl", "server_url"]);
        let command = cfg.get("command");
        ensure!(
            url.is_some() != command.is_some(),
            "每个 MCP 服务需要提供一个 URL 或本地命令"
        );
        let kind = first(cfg, &["type", "transport"]).map(string).transpose()?;
        let kind = kind
            .as_deref()
            .unwrap_or(if command.is_some() { "stdio" } else { "http" });
        let definition = match kind.to_ascii_lowercase().as_str() {
            "http" | "streamablehttp" | "streamable-http" | "streamable_http" => {
                let url = string(url.context("HTTP MCP 服务缺少 URL")?)?;
                let mut headers = fields(first(cfg, &["headers", "http_headers", "httpHeaders"]))?;
                for (header, name) in fields(cfg.get("env_http_headers"))? {
                    headers.insert(header, reference(&name)?);
                }
                if let Some(name) = cfg.get("bearer_token_env_var") {
                    headers.insert(
                        "Authorization".into(),
                        format!("Bearer {}", reference(&string(name)?)?),
                    );
                }
                Self::Http { url, headers }
            }
            "stdio" => {
                let command = string(command.context("stdio MCP 服务缺少可执行命令")?)?;
                let mut env = fields(cfg.get("env"))?;
                for name in array(cfg.get("env_vars"))? {
                    let source = reference(&name)?;
                    env.entry(name).or_insert(source);
                }
                Self::Stdio {
                    command,
                    args: array(cfg.get("args"))?,
                    env,
                    cwd: cfg.get("cwd").map(string).transpose()?,
                }
            }
            _ => bail!("MCP 支持 Streamable HTTP 与 stdio 传输"),
        };
        definition.validate(true)?;
        Ok(definition)
    }

    pub(super) fn transport(&self) -> &'static str {
        match self {
            Self::Http { .. } => "http",
            Self::Stdio { .. } => "stdio",
        }
    }

    fn validate(&self, templates: bool) -> Result<()> {
        let sample = |s: &str| -> Result<String> {
            if templates {
                expand(s, |_| Ok("MCPVAR".into()))
            } else {
                Ok(s.to_owned())
            }
        };
        match self {
            Self::Http { url, headers } => {
                ensure!(
                    url.len() <= 8192 && headers.len() <= 128,
                    "MCP 地址或请求头超过上限"
                );
                let sampled = sample(url)?;
                // A fixed origin can be validated even when its path or query contains references.
                let fixed_origin = url.split_once("://").is_some_and(|(scheme, rest)| {
                    !scheme.contains("${")
                        && !rest
                            .split(['/', '?', '#'])
                            .next()
                            .unwrap_or("")
                            .contains("${")
                });
                if !templates || !url.contains("${") || fixed_origin {
                    http_url(&sampled)?;
                }
                let mut names = BTreeSet::new();
                for (name, value) in headers {
                    http_header(name, &sample(value)?)?;
                    ensure!(
                        names.insert(name.to_ascii_lowercase()),
                        "MCP 配置含重复请求头"
                    );
                }
            }
            Self::Stdio {
                command,
                args,
                env,
                cwd,
            } => {
                ensure!(
                    !command.trim().is_empty() && !command.contains('\0'),
                    "stdio MCP 需要有效的可执行命令"
                );
                ensure!(
                    args.len() <= 256 && env.len() <= 256,
                    "MCP 命令参数或环境变量超过上限"
                );
                sample(command)?;
                for arg in args.iter().chain(cwd.iter()) {
                    sample(arg)?;
                }
                for (name, value) in env {
                    ensure!(valid_variable(name), "MCP 环境变量名称无效");
                    sample(value)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn needs_vault(&self) -> bool {
        match self {
            Self::Http { url, headers } => {
                !public_url(url)
                    || headers.values().any(|h| {
                        let token = h
                            .strip_prefix("Bearer ")
                            .or_else(|| h.strip_prefix("Basic "))
                            .unwrap_or(h);
                        !reference_only(token)
                    })
            }
            Self::Stdio {
                command,
                args,
                env,
                cwd,
            } => {
                let opaque_path =
                    |s: &str| s.chars().any(char::is_whitespace) || s.contains(['?', '=', '#']);
                opaque_path(command)
                    || cwd.as_deref().is_some_and(opaque_path)
                    || args.iter().any(|arg| !public_arg(arg))
                    || env.values().any(|v| !reference_only(v))
            }
        }
    }

    pub(super) fn resolve(mut self) -> Result<Value> {
        let env_value = |name: &str| {
            std::env::var(name)
                .map_err(|_| anyhow::anyhow!("行情 MCP 所需的环境变量 {name} 未设置"))
        };
        let resolve = |text: &mut String| -> Result<()> {
            *text = expand(text, env_value)?;
            Ok(())
        };
        match &mut self {
            Self::Http { url, headers } => {
                *url = expand_url(url, env_value)?;
                for v in headers.values_mut() {
                    resolve(v)?
                }
            }
            Self::Stdio {
                command,
                args,
                env,
                cwd,
            } => {
                resolve(command)?;
                for v in args
                    .iter_mut()
                    .chain(env.values_mut())
                    .chain(cwd.iter_mut())
                {
                    resolve(v)?
                }
            }
        }
        self.validate(false)?;
        Ok(serde_json::to_value(self)?)
    }
}

fn reference_only(value: &str) -> bool {
    value.is_empty()
        || value
            .strip_prefix("${")
            .and_then(|v| v.strip_suffix('}'))
            .is_some_and(|v| valid_variable(v.strip_prefix("env:").unwrap_or(v)))
}

fn public_arg(value: &str) -> bool {
    let (option, argument) = value.split_once('=').unwrap_or((value, ""));
    reference_only(value)
        || matches!(
            option,
            "-y" | "--yes"
                | "--stdio"
                | "-m"
                | "--key"
                | "--api-key"
                | "--token"
                | "--authorization"
                | "--header"
        ) && reference_only(argument)
}

fn public_url(value: &str) -> bool {
    if reference_only(value) {
        return true;
    }
    // Unknown path segments, bare query strings and literal parameter values can all be credentials.
    let mut sample = expand(value, |_| Ok("MCPVAR".into())).unwrap_or_default();
    if value.starts_with("${")
        && sample
            .strip_prefix("MCPVAR")
            .is_some_and(|s| s.starts_with(['/', '?']))
    {
        sample.replace_range(.."MCPVAR".len(), "https://mcp.invalid");
    }
    url::Url::parse(&sample).is_ok_and(|url| {
        url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none()
            && url
                .path()
                .split('/')
                .all(|s| public_route(s) || s == "MCPVAR")
            && value.split_once('?').is_none_or(|(_, query)| {
                query.split('&').all(|part| {
                    part.split_once('=').is_some_and(|(key, value)| {
                        valid_variable(key) && !value.is_empty() && reference_only(value)
                    })
                })
            })
    })
}

fn expand_url(url: &str, lookup: impl Fn(&str) -> Result<String>) -> Result<String> {
    let Some((base, query)) = url.split_once('?') else {
        return expand(url, lookup);
    };
    let base = expand(base, &lookup)?;
    let query = expand(query, |name| {
        let value = lookup(name)?;
        Ok(url::form_urlencoded::byte_serialize(value.as_bytes()).collect())
    })?;
    Ok(format!("{base}?{query}"))
}

#[test]
fn query_references_are_one_parameter_even_when_tokens_contain_url_delimiters() {
    let token = "a+b&c=1/d#e%2F";
    let address = expand_url("https://example.org/mcp?token=${env:KEY}&mode=1", |_| {
        Ok(token.into())
    })
    .unwrap();
    let result = http_url(&address).unwrap();
    assert_eq!(
        result.query_pairs().collect::<Vec<_>>(),
        vec![("token".into(), token.into()), ("mode".into(), "1".into())]
    );
}
