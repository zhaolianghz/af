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
    title: &'static str,
    description: &'static str,
    ports: &'static [(&'static str, &'static [&'static str])],
    output: &'static str,
}

const EXPLAINABLE: &[&str] = &["replay", "compare", "pattern"];
const TOOLS: &[Tool] = &[
    Tool {
        id: "volume-breakout",
        title: "放量突破",
        description: "检查20日前高和5日放量门槛，复核后续收盘。",
        ports: &[("data", &["data"])],
        output: "pattern",
    },
    Tool {
        id: "quiet-pullback",
        title: "缩量回踩",
        description: "检查趋势、缩量回落及次日收复，复核后续收盘。",
        ports: &[("data", &["data"])],
        output: "pattern",
    },
    Tool {
        id: "load",
        title: "读取数据集",
        description: "读取固定版本的行情、日历与有序股票池。",
        ports: &[],
        output: "data",
    },
    Tool {
        id: "check",
        title: "校验策略窗口",
        description: "校验预热期、停牌与未知缺口，统计可计算分母。",
        ports: &[("data", &["data"])],
        output: "window",
    },
    Tool {
        id: "replay",
        title: "执行策略回放",
        description: "按交易日计算放量突破条件并保留逐股指标。",
        ports: &[("window", &["window"])],
        output: "replay",
    },
    Tool {
        id: "compare",
        title: "比较回放",
        description: "在相同输入快照上比较新增、退出与共同入选。",
        ports: &[("a", &["replay"]), ("b", &["replay"])],
        output: "compare",
    },
    Tool {
        id: "explain",
        title: "解释判定",
        description: "引用当日实测数值及历史窗口说明策略判定。",
        ports: &[("result", EXPLAINABLE)],
        output: "explanation",
    },
    Tool {
        id: "report",
        title: "生成复盘摘要",
        description: "将固定快照写成 Markdown 和逐股 CSV。",
        ports: &[("result", &["replay", "compare", "pattern"])],
        output: "report",
    },
];

pub(super) fn catalog() -> Vec<Value> {
    TOOLS.iter().map(|t| {
        let inputs: BTreeMap<_,_> = t.ports.iter().copied().collect();
        json!({"id":t.id,"name":t.title,"version":1,"description":t.description,"inputs":inputs,
            "output":t.output,"local":true,"network":false,"side_effect":t.id=="report",
            "timeout_seconds":120,"retryable":true,"condition":"已冻结本地数据版本、股票池和交易日"})
    }).collect()
}

pub(super) fn template(kind: &str, context: &Value) -> Value {
    fn node(id: &str, tool: &str, inputs: Value) -> Value {
        json!({"id":id,"tool":tool,"version":1,"inputs":inputs,"params":{}})
    }
    if crate::lab::pattern::Pattern::from_tool(kind).is_some() {
        return json!({"context":context,"nodes":[node("load","load",json!({})),node(kind,kind,json!({"data":"load"}))]});
    }
    let mut nodes = vec![
        node("load", "load", json!({})),
        node("check", "check", json!({"data":"load"})),
        node("replay", "replay", json!({"window":"check"})),
    ];
    match kind {
        "compare" => {
            let mut b = node("check_b", "check", json!({"data":"load"}));
            b["params"]["rules"] = json!({"n":20,"m":5,"k":1.5});
            nodes.extend([
                b,
                node("replay_b", "replay", json!({"window":"check_b"})),
                node("compare", "compare", json!({"a":"replay","b":"replay_b"})),
            ]);
        }
        "report" => nodes.push(node("report", "report", json!({"result":"replay"}))),
        "explain" => nodes.push(node("explain", "explain", json!({"result":"replay"}))),
        _ => {}
    };
    json!({"context":context,"nodes":nodes})
}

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

pub(super) fn validation(db: &Connection, raw: &Value) -> Value {
    let errors = inspect(db, raw).err().unwrap_or_default();
    json!({"valid":errors.is_empty(),"errors":errors})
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
