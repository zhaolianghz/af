use anyhow::{Result, bail};
use chrono::NaiveDate;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::super::data;

fn object() -> Value {
    json!({})
}
fn one() -> u32 {
    1
}

#[derive(Clone, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Node {
    pub id: String,
    pub tool: String,
    #[serde(default = "one")]
    pub version: u32,
    #[serde(default)]
    pub inputs: BTreeMap<String, String>,
    #[serde(default = "object")]
    pub params: Value,
}

#[derive(Clone, Deserialize, PartialEq, Serialize)]
pub(super) struct Plan {
    pub context: Value,
    pub nodes: Vec<Node>,
}

pub(super) struct Ready {
    pub plan: Plan,
    pub order: Vec<usize>,
    pub source: String,
}

struct Tool {
    id: &'static str,
    ports: &'static [(&'static str, &'static [&'static str])],
    output: &'static str,
}

const EXPLAINABLE: &[&str] = &["replay", "compare", "pattern"];
const TOOLS: &[Tool] = &[
    Tool {
        id: "volume-breakout",
        ports: &[("data", &["data"])],
        output: "pattern",
    },
    Tool {
        id: "quiet-pullback",
        ports: &[("data", &["data"])],
        output: "pattern",
    },
    Tool {
        id: "load",
        ports: &[],
        output: "data",
    },
    Tool {
        id: "check",
        ports: &[("data", &["data"])],
        output: "window",
    },
    Tool {
        id: "replay",
        ports: &[("window", &["window"])],
        output: "replay",
    },
    Tool {
        id: "compare",
        ports: &[("a", &["replay"]), ("b", &["replay"])],
        output: "compare",
    },
    Tool {
        id: "explain",
        ports: &[("result", EXPLAINABLE)],
        output: "explanation",
    },
    Tool {
        id: "report",
        ports: &[("result", &["replay", "compare", "pattern"])],
        output: "report",
    },
];

pub(super) fn valid_rules(r: &Value) -> bool {
    let window = |k: &str| r[k].as_u64().is_some_and(|v| (1..=120).contains(&v));
    r.as_object().is_some_and(|o| o.len() == 3)
        && window("n")
        && window("m")
        && r["k"].as_f64().is_some_and(|k| (0.1..=20.).contains(&k))
}

fn issue(node: Option<&str>, port: Option<&str>, message: impl Into<String>) -> Value {
    json!({"node":node,"port":port,"message":message.into()})
}

fn valid_id(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn inspect(db: &Connection, raw: &Value) -> std::result::Result<Ready, Vec<Value>> {
    let mut errors = Vec::new();
    let ctx = &raw["context"];
    let desc = match data::describe(db, ctx) {
        Ok(v) => v,
        Err(e) => {
            errors.push(issue(None, None, format!("研究上下文无效：{e}")));
            Value::Null
        }
    };
    let Some(items) = raw["nodes"].as_array() else {
        errors.push(issue(None, None, "计划需要节点数组"));
        return Err(errors);
    };
    if items.is_empty() || items.len() > 128 {
        errors.push(issue(None, None, "工作流须包含 1 至 128 个节点"));
        return Err(errors);
    }
    let mut nodes = Vec::with_capacity(items.len());
    let mut by_id = HashMap::new();
    let mut filenames = BTreeSet::new();
    for item in items {
        let mut n: Node = match serde_json::from_value(item.clone()) {
            Ok(n) => n,
            Err(_) => {
                errors.push(issue(
                    item["id"].as_str(),
                    None,
                    "节点格式有误，请检查版本、具名端口、工具及参数",
                ));
                continue;
            }
        };
        let id = Some(n.id.as_str());
        if !valid_id(&n.id) {
            errors.push(issue(
                id,
                None,
                "节点 ID 需用字母或数字开头，仅允许字母、数字、短横线或下划线",
            ));
        }
        if by_id.insert(n.id.clone(), nodes.len()).is_some()
            || !filenames.insert(n.id.to_ascii_lowercase())
        {
            errors.push(issue(id, None, "节点 ID 或文件名重复，输出将被覆盖"));
        }
        if n.version != 1 {
            errors.push(issue(id, None, "工具版本不存在"));
        }
        if !TOOLS.iter().any(|t| t.id == n.tool) {
            errors.push(issue(id, None, "工具未注册，离线项目只能使用本地工具目录"));
        }
        if let Some(params) = n.params.as_object_mut() {
            let allowed: &[&str] = match n.tool.as_str() {
                "check" => &["rules", "strategy"],
                "explain" => &["date", "symbol"],
                tool if crate::lab::pattern::Pattern::from_tool(tool).is_some() => &["hits_only"],
                _ => &[],
            };
            // JSON form bindings may express an empty optional slot as null.
            params.retain(|key, value| !value.is_null() || !allowed.contains(&key.as_str()));
            for key in params.keys().filter(|k| !allowed.contains(&k.as_str())) {
                errors.push(issue(id, None, format!("工具没有参数 {key}")));
            }
            if params.get("hits_only").is_some_and(|v| !v.is_boolean()) {
                errors.push(issue(id, None, "仅保留入选明细须为布尔值"));
            }
            if let Some(r) = params.get_mut("rules") {
                if valid_rules(r) {
                    // A WebView sends 2.0 as the integer 2. Both freeze to the same rules.
                    r["k"] = json!(r["k"].as_f64());
                } else {
                    errors.push(issue(id, None, "参数 N/M 取 1–120 的整数，K 取 0.1–20"));
                }
            }
            if let Some(s) = params.get("strategy")
                && s.as_i64().and_then(|v| data::rules(db, v).ok()).is_none()
            {
                errors.push(issue(id, None, "分支引用的策略版本不存在"));
            }
            if let Some(d) = params.get("date")
                && d.as_str()
                    .is_none_or(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").is_err())
            {
                errors.push(issue(id, None, "解释交易日应为 YYYY-MM-DD"));
            }
            if let Some(s) = params.get("symbol")
                && !s
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty() && s.len() <= 64)
            {
                errors.push(issue(id, None, "解释标的为空或过长"));
            }
        } else {
            errors.push(issue(id, None, "节点参数须为对象"));
        }
        nodes.push(n);
    }
    let mut parents = vec![BTreeSet::new(); nodes.len()];
    for (i, n) in nodes.iter().enumerate() {
        let Some(t) = TOOLS.iter().find(|t| t.id == n.tool) else {
            continue;
        };
        for &(port, _) in t.ports {
            if !n.inputs.contains_key(port) {
                errors.push(issue(Some(&n.id), Some(port), "必需输入未连接"));
            }
        }
        for (port, from) in &n.inputs {
            let Some(&j) = by_id.get(from) else {
                errors.push(issue(
                    Some(&n.id),
                    Some(port),
                    format!("上游节点 {from} 不存在"),
                ));
                continue;
            };
            parents[i].insert(j);
            let Some((_, allowed)) = t.ports.iter().find(|(p, _)| p == port) else {
                errors.push(issue(Some(&n.id), Some(port), "工具没有此输入端口"));
                continue;
            };
            if let Some(out) = TOOLS.iter().find(|t| t.id == nodes[j].tool)
                && !allowed.contains(&out.output)
            {
                errors.push(issue(
                    Some(&n.id),
                    Some(port),
                    format!(
                        "类型不匹配：{} 输出 {}，此端口需要 {}",
                        from,
                        out.output,
                        allowed.join(" / ")
                    ),
                ));
            }
        }
    }
    let mut order = Vec::new();
    let mut done = vec![false; nodes.len()];
    loop {
        let Some(i) = (0..nodes.len()).find(|&i| !done[i] && parents[i].iter().all(|&j| done[j]))
        else {
            break;
        };
        done[i] = true;
        order.push(i);
    }
    for (i, _) in done.iter().enumerate().filter(|(_, ok)| !**ok) {
        errors.push(issue(Some(&nodes[i].id), None, "存在环路或依赖环中的节点"));
    }
    if errors.is_empty() {
        // Pin only the execution inputs. Chat/UI state and credentials never enter a run.
        let context = json!({"dataset":ctx["dataset"],"pool":ctx["pool"],"strategy":ctx["strategy"],
            "start":ctx["start"],"end":ctx["end"],"coverage":ctx["coverage"]});
        Ok(Ready {
            plan: Plan { context, nodes },
            order,
            source: desc["source"].as_str().unwrap_or_default().into(),
        })
    } else {
        Err(errors)
    }
}

pub(super) fn ready(db: &Connection, raw: &Value) -> Result<Ready> {
    match inspect(db, raw) {
        Ok(p) => Ok(p),
        Err(errors) => {
            let messages: Vec<_> = errors
                .iter()
                .map(|e| {
                    format!(
                        "{}{}{}",
                        e["node"].as_str().unwrap_or("计划"),
                        e["port"]
                            .as_str()
                            .map(|s| format!(".{s}"))
                            .unwrap_or_default(),
                        format_args!("：{}", e["message"].as_str().unwrap_or_default())
                    )
                })
                .collect();
            bail!("{}", messages.join("；"))
        }
    }
}
