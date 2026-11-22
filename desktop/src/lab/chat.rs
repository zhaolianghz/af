//! Offline research conversations. Every answer with numbers is read from a completed tool run.
use super::{data, engine};
use anyhow::{Context, Result, bail, ensure};
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::path::Path;

pub fn init(db: &Connection) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS lab_conversations(
        id INTEGER PRIMARY KEY, project INTEGER NOT NULL, name TEXT NOT NULL, touched TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS lab_messages(
        id INTEGER PRIMARY KEY, session INTEGER NOT NULL REFERENCES lab_conversations(id),
        role TEXT NOT NULL, content TEXT NOT NULL, metadata TEXT NOT NULL, at TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS lab_messages_session ON lab_messages(session,id);")?;
    Ok(())
}
fn message(db: &Connection, session: i64, role: &str, text: &str, meta: &Value) -> Result<i64> {
    let at = Utc::now().to_rfc3339();
    db.execute(
        "INSERT INTO lab_messages(session,role,content,metadata,at) VALUES(?1,?2,?3,?4,?5)",
        params![session, role, text, meta.to_string(), at],
    )?;
    let id = db.last_insert_rowid();
    db.execute(
        "UPDATE lab_conversations SET touched=?1 WHERE id=?2",
        params![at, session],
    )?;
    Ok(id)
}
// Called before the new run is committed so a process exit cannot separate it from the transcript.
pub(super) fn submitted(
    db: &Connection,
    session: i64,
    run: i64,
    plan: &Value,
    source_message: Option<i64>,
    retry_of: Option<i64>,
) -> Result<()> {
    let text = match retry_of {
        Some(parent) => format!("重试任务 #{parent}，记录为 #{run}"),
        None => format!("任务 #{run} 已提交"),
    };
    message(
        db,
        session,
        "tool",
        &text,
        &json!({"run":run,"retry_of":retry_of,"plan":plan,"context":plan["context"],"source_message":source_message}),
    )?;
    Ok(())
}

fn session(db: &Connection, id: i64) -> Result<Value> {
    db.query_row("SELECT id,project,name FROM lab_conversations WHERE id=?1",[id],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"project":r.get::<_,i64>(1)?,"name":r.get::<_,String>(2)?}))).optional()?.context("会话不存在")
}
fn list(db: &Connection, project: i64) -> Result<Value> {
    let mut q = db.prepare(
        "SELECT id,name FROM lab_conversations WHERE project=?1 ORDER BY touched DESC,id DESC",
    )?;
    let sessions = q
        .query_map([project], |r| {
            Ok(json!({"id":r.get::<_,i64>(0)?,"name":r.get::<_,String>(1)?}))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({"active":sessions.first().map(|s|&s["id"]),"sessions":sessions}))
}
fn messages(db: &Connection, id: i64) -> Result<Vec<Value>> {
    let mut q = db.prepare(
        "SELECT id,role,content,metadata,at FROM lab_messages WHERE session=?1 ORDER BY id",
    )?;
    let rows = q.query_map([id], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, role, text, meta, at) = row?;
        let mut v: Value = serde_json::from_str(&meta)?;
        v["id"] = json!(id);
        v["role"] = json!(role);
        v["text"] = json!(text);
        v["at"] = json!(at);
        out.push(v);
    }
    Ok(out)
}
fn required_id(a: &Value) -> Result<i64> {
    a["id"].as_i64().context("缺少会话编号")
}
fn nonempty(v: &Value, max: usize) -> Result<&str> {
    let s = v.as_str().unwrap_or_default().trim();
    ensure!(
        !s.is_empty() && s.chars().count() <= max,
        "文本长度应为 1–{max} 个字符"
    );
    Ok(s)
}
fn eng(db: &mut Connection, dir: &Path, op: &str, args: Value) -> Result<Value> {
    engine::call(db, dir, op, &args)
}

pub fn call(db: &mut Connection, dir: &Path, op: &str, a: &Value) -> Result<Value> {
    match op {
        "chat.list" => list(db, a["project"].as_i64().context("缺少项目")?),
        "chat.create" => {
            let project = data::project_id(db, Some(a["project"].as_i64().context("缺少项目")?))?;
            let name = a["name"].as_str().unwrap_or("新研究会话").trim();
            ensure!(
                !name.is_empty() && name.chars().count() <= 80,
                "会话名称应为 1–80 个字符"
            );
            db.execute(
                "INSERT INTO lab_conversations(project,name,touched) VALUES(?1,?2,?3)",
                params![project, name, Utc::now().to_rfc3339()],
            )?;
            session(db, db.last_insert_rowid())
        }
        "chat.rename" | "chat.select" => {
            let id = required_id(a)?;
            let s = session(db, id)?;
            let name = if op == "chat.rename" {
                nonempty(&a["name"], 80)?
            } else {
                s["name"].as_str().unwrap_or_default()
            };
            db.execute(
                "UPDATE lab_conversations SET name=?1,touched=?2 WHERE id=?3",
                params![name, Utc::now().to_rfc3339(), id],
            )?;
            session(db, id)
        }
        "chat.get" => {
            let id = required_id(a)?;
            let mut s = session(db, id)?;
            let mut rows = messages(db, id)?;
            for row in &mut rows {
                if let Some(run) = row["run"].as_i64()
                    && row["role"] == "tool"
                    && !row["finalized"].as_bool().unwrap_or(false)
                {
                    let r = eng(db, dir, "engine.get", json!({"id":run}))?;
                    if !matches!(r["status"].as_str(), Some("running" | "queued")) {
                        let (text, evidence) = answer(db, dir, &r)?;
                        row["text"] = json!(text);
                        row["evidence"] = evidence;
                        row["status"] = r["status"].clone();
                        row["finalized"] = json!(true);
                        db.execute(
                            "UPDATE lab_messages SET content=?1,metadata=?2 WHERE id=?3",
                            params![text, row.to_string(), row["id"].as_i64()],
                        )?;
                    }
                }
            }
            s["messages"] = json!(rows);
            Ok(s)
        }
        "chat.ask" => {
            let id = required_id(a)?;
            session(db, id)?;
            let text = nonempty(&a["text"], 4000)?;
            let key_text = text.to_ascii_lowercase().replace([' ', '-', '_'], "");
            ensure!(
                ![
                    "apikey=",
                    "apikey:",
                    "apikey：",
                    "authorization:bearer",
                    "bearereyj",
                    "accesstoken=",
                    "accesskey=",
                    "xapikey:"
                ]
                .iter()
                .any(|k| key_text.contains(k)),
                "凭据只在行情设置中填写。请移除凭据后重新发送研究指令。"
            );
            let history = messages(db, id)?;
            let suggestion = plan(db, dir, text, a, &history)
                .unwrap_or_else(|err| json!({"text":format!("{err:#}"),"needs":"context"}));
            let tx = db.transaction()?;
            message(
                &tx,
                id,
                "user",
                text,
                &json!({"context":a["context"],"symbol":a["symbol"],"date":a["date"],"reference_run":a["reference_run"]}),
            )?;
            let mid = message(
                &tx,
                id,
                "assistant",
                suggestion["text"].as_str().unwrap_or("研究计划"),
                &suggestion,
            )?;
            tx.commit()?;
            let mut result = suggestion;
            result["id"] = json!(mid);
            Ok(result)
        }
        "chat.attach" => {
            let id = required_id(a)?;
            let owner = session(db, id)?;
            let plan = &a["plan"];
            ensure!(plan["nodes"].is_array(), "缺少工作流节点");
            ensure!(
                plan["context"]["project"].is_null()
                    || plan["context"]["project"] == owner["project"],
                "工作流来自另一个研究项目"
            );
            let prior = messages(db, id)?
                .into_iter()
                .rev()
                .find(|m| m["plan"].is_object());
            let baseline = if a["baseline_plan"].is_object() {
                Some(&a["baseline_plan"])
            } else {
                prior.as_ref().map(|m| &m["plan"])
            };
            let changes = plan_changes(baseline, plan);
            let text = format!(
                "{}。{}",
                a["text"].as_str().unwrap_or("从编辑器带入工作流"),
                changes
            );
            let mut meta = json!({"plan":plan,"context":plan["context"],"text":text});
            let mid = message(db, id, "assistant", &text, &meta)?;
            meta["id"] = json!(mid);
            Ok(meta)
        }
        "chat.retry" => {
            let id = required_id(a)?;
            let failed = a["run"].as_i64().context("缺少需重试的任务编号")?;
            let history = messages(db, id)?;
            history
                .iter()
                .find(|m| m["role"] == "tool" && m["run"] == failed)
                .context("该任务不属于本会话")?;
            if let Some(retry) = history.iter().find(|m| m["retry_of"] == failed) {
                return Ok(json!({"id":retry["run"]}));
            }
            let run = eng(db, dir, "engine.retry", json!({"id":failed}))?;
            let rid = run["id"].as_i64().context("缺少重试任务编号")?;
            Ok(json!({"id":rid}))
        }
        "chat.execute" => {
            let id = required_id(a)?;
            let owner = session(db, id)?;
            let history = messages(db, id)?;
            let proposal = history.iter().rev().find(|m| {
                m["role"] == "assistant"
                    && m["plan"].is_object()
                    && a["message"].as_i64().is_none_or(|mid| m["id"] == mid)
            });
            let p = if a["plan"].is_object() {
                &a["plan"]
            } else {
                &proposal.context("请先生成研究计划")?["plan"]
            };
            ensure!(
                p["context"]["project"].is_null() || p["context"]["project"] == owner["project"],
                "工作流来自另一个研究项目"
            );
            let matched = proposal.filter(|m| engine::same_plan(db, &m["plan"], p));
            if a["rerun"] != true
                && let Some(m) = matched
                && let Some(submitted) = history.iter().rev().find(|row| {
                    row["role"] == "tool"
                        && row["source_message"] == m["id"]
                        && engine::same_plan(db, &row["plan"], p)
                })
            {
                return Ok(json!({"id":submitted["run"]}));
            }
            let mut args = json!({"plan":p,"origin":"chat","session":id,"project":owner["project"],"source_message":matched.map(|m|&m["id"]),"rerun":a["rerun"]==true});
            if let Some(m) = matched {
                if let Some(version) = m["workflow_version"].as_i64() {
                    args["workflow_version"] = json!(version);
                }
                if let Some(previous) = m["reference_run"].as_i64() {
                    args["parent"] = json!(previous);
                }
            }
            let run = eng(db, dir, "engine.run", args)?;
            let rid = run["id"].as_i64().context("运行编号缺失")?;
            Ok(json!({"id":rid}))
        }
        _ => bail!("未知会话操作 {op}"),
    }
}
fn plan_changes(prior: Option<&Value>, plan: &Value) -> String {
    let Some(old) = prior.and_then(|p| p["nodes"].as_array()) else {
        return format!(
            "{} 个工具步骤，已固定数据与策略版本",
            plan["nodes"].as_array().map_or(0, Vec::len)
        );
    };
    let new = plan["nodes"].as_array().unwrap();
    let mut differences = Vec::new();
    for n in new {
        let id = n["id"].as_str().unwrap_or("节点");
        match old.iter().find(|o| o["id"] == n["id"]) {
            None => differences.push(format!("新增 {id}")),
            Some(old) if old != n => {
                let mut details = Vec::new();
                for key in ["params", "inputs"] {
                    let fields: std::collections::BTreeSet<_> = [&old[key], &n[key]]
                        .into_iter()
                        .filter_map(Value::as_object)
                        .flat_map(|o| o.keys())
                        .collect();
                    for f in fields {
                        if old[key][f] != n[key][f] {
                            details.push(format!("{f} {} → {}", old[key][f], n[key][f]));
                        }
                    }
                }
                if old["tool"] != n["tool"] || old["version"] != n["version"] {
                    details.push(format!("工具 {} → {}", old["tool"], n["tool"]));
                }
                if !details.is_empty() {
                    differences.push(format!("{id}（{}）", details.join("，")));
                }
            }
            _ => {}
        }
    }
    for n in old {
        if !new.iter().any(|x| x["id"] == n["id"]) {
            differences.push(format!("移除 {}", n["id"]));
        }
    }
    if let Some(previous) = prior
        && previous["context"] != plan["context"]
    {
        differences.push("研究范围已更新".into());
    }
    if differences.is_empty() {
        "节点与参数相同，可直接试跑".into()
    } else {
        differences.join("；")
    }
}

fn contains(text: &str, words: &[&str]) -> bool {
    words.iter().any(|w| text.contains(w))
}

fn numbers(text: &str) -> impl Iterator<Item = f64> + '_ {
    text.split(|c: char| !c.is_ascii_digit() && c != '.' && c != '-')
        .filter_map(|s| s.parse::<f64>().ok())
}

fn requested_multiple(text: &str) -> Option<f64> {
    for prefix in [
        "改成",
        "调整为",
        "调到",
        "改为",
        "降到",
        "降低到",
        "提高到",
        "降为",
        "改到",
        "设置为",
        "改至",
        "设为",
        "调为",
    ] {
        if let Some((_, tail)) = text.rsplit_once(prefix) {
            return numbers(tail).next();
        }
    }
    if let Some((prefix, _)) = text.rsplit_once('倍') {
        return numbers(prefix).last();
    }
    None
}
fn days_count(text: &str) -> Option<usize> {
    ["最近", "过去", "近"].iter().find_map(|prefix| {
        text.split_once(prefix).and_then(|(_, tail)| {
            tail.trim_start()
                .split(|c: char| !c.is_ascii_digit())
                .next()?
                .parse()
                .ok()
        })
    })
}
fn dates_in(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_ascii_digit() && c != '-')
        .filter(|s| s.len() == 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-')
        .map(str::to_owned)
        .collect()
}
fn set_node(plan: &mut Value, id: &str, args: Value) {
    if let Some(n) = plan["nodes"]
        .as_array_mut()
        .and_then(|nodes| nodes.iter_mut().find(|n| n["id"] == id))
    {
        n["params"] = args;
    }
}
fn need(slot: &str, text: &str, query: &str) -> Value {
    json!({"needs":slot,"text":text,"original":query})
}

fn linked_node<'a>(nodes: &'a [Value], id: &Value) -> Option<&'a Value> {
    nodes.iter().find(|n| n["id"] == *id)
}

// Canvas order does not establish which branch supplied a result.
fn prior_result<'a>(nodes: &'a [Value], reference: &Value) -> Option<&'a Value> {
    let selected = linked_node(nodes, reference).or_else(|| {
        [
            "compare",
            "explain",
            "replay",
            "volume-breakout",
            "quiet-pullback",
        ]
        .iter()
        .find_map(|tool| nodes.iter().find(|n| n["tool"] == *tool))
    })?;
    if matches!(selected["tool"].as_str(), Some("explain" | "report")) {
        linked_node(nodes, &selected["inputs"]["result"])
    } else {
        Some(selected)
    }
}

fn window_params(nodes: &[Value], result: &Value, side: &str) -> Option<Value> {
    let replay = if result["tool"] == "compare" {
        linked_node(nodes, &result["inputs"][side])?
    } else {
        result
    };
    if replay["tool"] == "check" {
        return Some(replay["params"].clone());
    }
    Some(linked_node(nodes, &replay["inputs"]["window"])?["params"].clone())
}

fn plan(
    db: &mut Connection,
    dir: &Path,
    input: &str,
    a: &Value,
    history: &[Value],
) -> Result<Value> {
    let previous_msg = history.last();
    let follow = previous_msg.is_some_and(|m| m["needs"].is_string() && m["original"].is_string())
        && (input.chars().count() <= 32
            && !contains(
                input,
                &["回放", "对比", "比较", "运行", "执行", "解释", "复盘"],
            ));
    let slot = if follow {
        previous_msg.and_then(|m| m["needs"].as_str())
    } else {
        None
    };
    let text = if follow {
        format!(
            "{} {}",
            previous_msg.unwrap()["original"].as_str().unwrap_or(""),
            input
        )
    } else {
        input.to_string()
    };
    let original = if follow {
        previous_msg.unwrap()["original"].as_str().unwrap_or(input)
    } else {
        input
    };
    let project = session(db, required_id(a)?)?["project"].as_i64().unwrap();
    ensure!(
        a["context"]["project"]
            .as_i64()
            .is_none_or(|p| p == project),
        "所选研究范围属于另一个项目，请切换会话或重新选择当前项目。"
    );
    let flows = eng(db, dir, "flow.list", json!({"project":project}))?;
    let mut names = Vec::new();
    if contains(&text, &["运行", "执行", "调用", "试跑", "跑一下", "启动"]) {
        for v in flows["versions"].as_array().into_iter().flatten() {
            if let Some(name) = v["name"].as_str()
                && (if slot == Some("workflow") {
                    input
                } else {
                    &text
                })
                .contains(name)
                && !names.contains(&name)
            {
                names.push(name);
            }
        }
        // A longer exact workflow name wins over another name contained in it.
        names.sort_by_key(|n| std::cmp::Reverse(n.len()));
        if let Some(name) = names.first().copied() {
            if names.iter().skip(1).any(|n| !name.contains(n)) {
                return Ok(need(
                    "workflow",
                    "这句话匹配多个流程。请指定一个已发布的工作流名称。",
                    input,
                ));
            }
            let version = eng(
                db,
                dir,
                "flow.lookup",
                json!({"project":project,"name":name}),
            )?;
            return Ok(
                json!({"plan":version["plan"],"workflow_version":version["id"],"context":version["plan"]["context"],
              "text":format!("运行「{}」v{}，沿用发布时的数据、股票池和参数。",name,version["version"])}),
            );
        }
    }
    let compare = contains(
        &text,
        &[
            "比较",
            "对比",
            "比一下",
            "上一版",
            "差异",
            "新增",
            "退出",
            "改成",
            "降为",
            "降到",
            "调到",
            "调为",
            "改为",
            "降低",
            "调整为",
            "从 2",
            "门槛",
            "倍数",
        ],
    );
    let explain = contains(
        &text,
        &[
            "解释",
            "为什么",
            "原因",
            "为何",
            "证据",
            "哪条",
            "上一天",
            "上一个交易日",
            "前一天",
        ],
    );
    let compare = compare
        && (!explain
            || contains(&text, &["比较", "对比", "比一下", "差异"])
            || requested_multiple(&text).is_some());
    let screens: Vec<_> = engine::named_screens(&text).collect();
    if screens.len() > 1 && slot != Some("pattern") {
        return Ok(need(
            "pattern",
            "要查看哪条心法的入选结果？请选择放量突破或缩量回踩。",
            input,
        ));
    }
    let explicit = if slot == Some("pattern") {
        engine::named_screens(input).next()
    } else {
        screens.first().copied()
    };
    let replay = explicit.is_some()
        || contains(
            &text,
            &[
                "回放",
                "回测",
                "筛选",
                "复盘",
                "放量突破",
                "入选",
                "选股",
                "跑一遍",
            ],
        );
    if !compare && !explain && !replay {
        return Ok(need(
            "intent",
            "本地助手支持回放、比较、解释，以及按名称运行已发布的工作流。可以输入「回放最近 20 个交易日」。",
            input,
        ));
    }
    let prior_run = a["reference_run"]
        .as_i64()
        .or_else(|| history.iter().rev().find_map(|m| m["run"].as_i64()));
    let mut ctx = a["context"].clone();
    let mut baseline_plan = None;
    let mut inherited = Value::Null;
    if let Some(id) = prior_run
        && (compare || explain)
    {
        let r = eng(db, dir, "engine.get", json!({"id":id}))?;
        if !matches!(r["status"].as_str(), Some("success" | "partial")) {
            return Ok(need(
                "baseline",
                "基准任务尚未产生完整结果。请在工作台选择一次已完成的回放。",
                input,
            ));
        }
        ensure!(
            r["project"].is_null() || r["project"] == project,
            "请选择当前项目的基准运行"
        );
        if compare
            && !explain
            && requested_multiple(&text).is_none()
            && contains(&text, &["哪些", "哪几", "列出", "都有谁", "哪只"])
            && let Some(n) = r["plan"]["nodes"]
                .as_array()
                .and_then(|nodes| nodes.iter().rev().find(|n| n["tool"] == "compare"))
        {
            let result = eng(db, dir, "engine.artifact", json!({"id":id,"node":n["id"]}))?;
            let change = if text.contains("退出") {
                "removed"
            } else {
                "added"
            };
            let target_date = dates_in(if slot == Some("date") { input } else { &text })
                .into_iter()
                .last();
            let days = result["days"].as_array().context("比较产物缺少交易日")?;
            if target_date
                .as_ref()
                .is_some_and(|date| !days.iter().any(|d| d["date"] == date.as_str()))
            {
                return Ok(need(
                    "date",
                    "该日不在这次比较的回放区间。请选择差异表中的交易日。",
                    original,
                ));
            }
            let shared: u64 = days
                .iter()
                .filter(|d| {
                    target_date
                        .as_ref()
                        .is_none_or(|date| d["date"] == date.as_str())
                })
                .filter_map(|d| d["shared_valid"].as_u64())
                .sum();
            if shared == 0 {
                return Ok(
                    json!({"text":"所选日期没有两支都可计算的证券日，无法判定新增或退出。","evidence":{"run":id,"node":n["id"],"context":result["context"],"date":target_date}}),
                );
            }
            let mut rows = Vec::new();
            for day in days {
                if target_date
                    .as_ref()
                    .is_some_and(|date| day["date"] != date.as_str())
                {
                    continue;
                }
                for symbol in day[change].as_array().into_iter().flatten() {
                    if let Some(row) = day["rows"]
                        .as_array()
                        .and_then(|rs| rs.iter().find(|r| r["symbol"] == *symbol))
                    {
                        rows.push(json!({"symbol":symbol,"date":day["date"],"ratio":row["b"]["volume_ratio"]}));
                    }
                }
            }
            let label = if change == "added" {
                "新增"
            } else {
                "退出"
            };
            let names = rows
                .iter()
                .take(30)
                .map(|r| {
                    format!(
                        "{} {}（实测量比 {}）",
                        r["date"].as_str().unwrap_or(""),
                        r["symbol"].as_str().unwrap_or(""),
                        number(&r["ratio"])
                    )
                })
                .collect::<Vec<_>>()
                .join("、");
            let mut evidence = json!({"run":id,"node":n["id"],"context":r["context"]});
            if let Some(first) = rows.last() {
                evidence["date"] = first["date"].clone();
                evidence["symbol"] = first["symbol"].clone();
            }
            let rest = if rows.len() > 30 {
                "。完整清单见差异表"
            } else {
                ""
            };
            return Ok(
                json!({"text":format!("任务 #{id} 有 {} 个{label}证券日。{names}{rest}",rows.len()),"evidence":evidence,"reference_run":id,"context":r["context"]}),
            );
        }
        ctx = r["plan"]["context"].clone();
        baseline_plan = Some(r["plan"].clone());
        if let Some(m) = history
            .iter()
            .rev()
            .find(|m| m["role"] == "assistant" && m["plan"] == r["plan"])
        {
            inherited = m.clone();
        }
        if let Some(m) = history.iter().rev().find(|m| m["evidence"]["run"] == id) {
            for key in ["date", "symbol"] {
                if !m["evidence"][key].is_null() {
                    inherited[key] = m["evidence"][key].clone();
                }
            }
        } else if explain && prior_run.is_some() && a["symbol"].is_null() {
            let (_, evidence) = answer(db, dir, &r)?;
            for key in ["date", "symbol"] {
                if !evidence[key].is_null() {
                    inherited[key] = evidence[key].clone();
                }
            }
        }
    } else if compare {
        return Ok(need(
            "baseline",
            "请先回放当前股票池，或从运行档案打开一个已完成结果，再比较参数。",
            input,
        ));
    }
    let description = data::describe(db, &ctx)?;
    let calendar: Vec<&str> = description["days"]
        .as_array()
        .context("缺少研究日历")?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let symbols: Vec<&str> = description["symbols"]
        .as_array()
        .context("缺少股票池成员")?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let mentions = dates_in(if slot == Some("date") { input } else { &text });
    if mentions.iter().any(|day| !calendar.contains(&day.as_str())) {
        return Ok(need(
            "date",
            "指定日期不在当前数据版本的交易日历里，请选择有效交易日。",
            original,
        ));
    }
    if mentions.len() >= 2 {
        ctx["start"] = json!(mentions[0]);
        ctx["end"] = json!(mentions[1]);
    }
    let mut day = mentions
        .last()
        .map(String::as_str)
        .or(a["date"].as_str())
        .or(inherited["date"].as_str())
        .or(ctx["end"].as_str())
        .context("缺少目标交易日")?
        .to_owned();
    if let Some(n) = days_count(&text) {
        ensure!(n > 0, "回放天数须大于零");
        let end = ctx["end"].as_str().context("缺少结束日")?.to_owned();
        let eligible: Vec<_> = calendar
            .iter()
            .copied()
            .filter(|d| *d <= end.as_str())
            .collect();
        ensure!(
            eligible.len() >= n,
            "当前数据截至 {end} 仅有 {} 个交易日",
            eligible.len()
        );
        ctx["start"] = json!(eligible[eligible.len() - n]);
        day = end.to_string();
    }
    if contains(
        &text,
        &[
            "上一个交易日",
            "上一交易日",
            "上一天",
            "前一天",
            "前一个交易日",
            "上个交易日",
        ],
    ) {
        let pos = calendar
            .iter()
            .position(|d| *d == day)
            .context("当前选中日期不在数据版本中")?;
        day = calendar
            .get(pos.checked_sub(1).context("这是样本日历的第一个交易日")?)
            .context("缺少前一个交易日")?
            .to_string();
    }
    let symbol_text = if slot == Some("symbol") { input } else { &text };
    let mut selected: Vec<&str> = symbols
        .iter()
        .copied()
        .filter(|s| {
            let numeric = s.split('.').next().unwrap_or(s);
            let name = description["dataset"]["names"][*s].as_str().unwrap_or("");
            symbol_text.to_uppercase().contains(s)
                || symbol_text.contains(numeric)
                || (!name.is_empty() && symbol_text.contains(name))
        })
        .collect();
    if explain
        && (selected.len() > 1
            || symbol_text
                .split(|c: char| !c.is_ascii_digit())
                .any(|v| v.len() == 6 && !symbols.iter().any(|s| s.starts_with(v))))
    {
        return Ok(need(
            "symbol",
            &format!("请选择当前股票池中的一个标的：{}。", symbols.join("、")),
            original,
        ));
    }
    let group_request = contains(
        &text,
        &[
            "最后一天的入选",
            "当日入选",
            "全部入选",
            "当天入选",
            "哪些股票入选",
            "所有入选",
        ],
    );
    let mut sym = if group_request && selected.is_empty() {
        None
    } else {
        selected
            .pop()
            .or(a["symbol"].as_str())
            .or(inherited["symbol"].as_str())
            .filter(|s| symbols.contains(s))
            .map(str::to_owned)
    };
    if explain
        && sym.is_none()
        && contains(&text, &["这只", "它", "该股", "上一天", "上一个交易日"])
    {
        if symbols.len() == 1 {
            sym = Some(symbols[0].to_owned());
        } else {
            return Ok(need(
                "symbol",
                &format!("要解释哪只股票？可选 {}", symbols.join("、")),
                original,
            ));
        }
    }
    if explain
        && (mentions.len() == 1
            || contains(
                &text,
                &[
                    "前一天",
                    "上一个交易日",
                    "上一天",
                    "上个交易日",
                    "上一交易日",
                    "前一个交易日",
                ],
            ))
    {
        if day.as_str() < ctx["start"].as_str().unwrap_or("") {
            ctx["start"] = json!(day);
        }
        if day.as_str() > ctx["end"].as_str().unwrap_or("") {
            ctx["end"] = json!(day);
        }
    }
    if !explain && mentions.len() == 1 {
        ctx["start"] = json!(day);
        ctx["end"] = json!(day);
    }
    let base_plan_nodes = baseline_plan.as_ref().and_then(|p| p["nodes"].as_array());
    let reference = if a["reference_node"].is_string() {
        &a["reference_node"]
    } else {
        history
            .iter()
            .rev()
            .find(|m| {
                m["evidence"]["run"].as_i64() == prior_run && m["evidence"]["node"].is_string()
            })
            .map(|m| &m["evidence"]["node"])
            .unwrap_or(&Value::Null)
    };
    let frozen = base_plan_nodes
        .and_then(|nodes| prior_result(nodes, reference).map(|result| (nodes, result)));
    let inherited_pattern = frozen
        .and_then(|(_, node)| node["tool"].as_str())
        .filter(|s| super::pattern::Pattern::from_tool(s).is_some());
    if let Some(tool) = explicit.or(inherited_pattern) {
        if compare {
            return Ok(need(
                "intent",
                "固定心法使用其公布的条件。比较放量倍数可在策略研究中选择两个参数版本。",
                input,
            ));
        }
        let mut plan = engine::template(tool, &ctx);
        if explain {
            plan["nodes"].as_array_mut().unwrap().push(json!({"id":"explain","tool":"explain","version":1,"inputs":{"result":tool},"params":{"date":day,"symbol":sym}}));
        }
        let title = super::pattern::Pattern::from_tool(tool).unwrap().title();
        return Ok(
            json!({"text":format!("按「{title}」筛选 {} 至 {} 的当期股票池。",ctx["start"].as_str().unwrap_or(""),ctx["end"].as_str().unwrap_or("")),"plan":plan,"context":ctx,"date":day,"symbol":sym,"reference_run":prior_run}),
        );
    }
    let explain_diff = explain && !compare && frozen.is_some_and(|(_, r)| r["tool"] == "compare");
    let params = frozen
        .and_then(|(nodes, out)| window_params(nodes, out, "b"))
        .unwrap_or(Value::Null);
    let base_strategy = params["strategy"]
        .as_i64()
        .or(ctx["strategy"].as_i64())
        .context("缺少策略版本")?;
    let base_rules = if params["rules"].is_object() {
        params["rules"].clone()
    } else {
        data::rules(db, base_strategy)?
    };
    if !explain_diff {
        ctx["strategy"] = json!(base_strategy);
    }
    let mut p = engine::template(
        if compare || explain_diff {
            "compare"
        } else if explain {
            "explain"
        } else {
            "screen"
        },
        &ctx,
    );
    set_node(
        &mut p,
        "check",
        json!({"rules":base_rules,"strategy":base_strategy}),
    );
    let summary = if compare {
        let k = if slot == Some("multiple") {
            numbers(input).next()
        } else {
            requested_multiple(&text)
        };
        let Some(k) = k else {
            return Ok(need(
                "multiple",
                "希望与上一版比较哪个放量倍数？例如回复「1.5」。",
                original,
            ));
        };
        ensure!((0.1..=20.0).contains(&k), "放量倍数应在 0.1–20 之间");
        let mut b = base_rules.clone();
        b["k"] = json!(k);
        let draft = data::call(
            db,
            dir,
            "data.strategy.save",
            &json!({"name":"放量突破 · 会话草稿","base":base_strategy,"rules":b}),
        )?;
        set_node(&mut p, "check_b", json!({"rules":b,"strategy":draft["id"]}));
        format!(
            "冻结基准任务的输入，新草稿使用 {} 倍，运行 A/B 两支并逐日比较差异。",
            k
        )
    } else if explain {
        if explain_diff {
            let (nodes, out) = frozen.context("基准比较缺少回放产物")?;
            set_node(
                &mut p,
                "check",
                window_params(nodes, out, "a").context("比较的 A 版缺少策略窗口")?,
            );
            set_node(
                &mut p,
                "check_b",
                window_params(nodes, out, "b").context("比较的 B 版缺少策略窗口")?,
            );
            p["nodes"].as_array_mut().context("缺少比较节点")?.push(json!({"id":"explain","tool":"explain","version":1,"inputs":{"result":"compare"},"params":{}}));
        }
        set_node(&mut p, "explain", json!({"symbol":sym,"date":day}));
        format!(
            "回放后解释 {day} 的{}，附条件实测值和原始日线引用。",
            sym.as_deref().unwrap_or("入选结果")
        )
    } else {
        format!(
            "对 {} 至 {} 的股票池运行放量突破回放。",
            ctx["start"].as_str().unwrap_or(""),
            ctx["end"].as_str().unwrap_or("")
        )
    };
    Ok(
        json!({"text":summary,"plan":p,"context":ctx,"date":day,"symbol":sym,"reference_run":prior_run}),
    )
}

fn number(v: &Value) -> String {
    v.as_f64()
        .map(|x| {
            format!("{x:.4}")
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_owned()
        })
        .unwrap_or_else(|| "—".into())
}
fn answer(db: &mut Connection, dir: &Path, r: &Value) -> Result<(String, Value)> {
    let rid = r["id"].as_i64().context("缺少运行编号")?;
    if !matches!(r["status"].as_str(), Some("success" | "partial")) {
        return Ok((
            format!(
                "任务 #{rid} 未完成。{}",
                r["error"].as_str().unwrap_or("请在任务档案检查节点状态。")
            ),
            Value::Null,
        ));
    }
    let nodes = r["plan"]["nodes"].as_array().context("研究计划缺少节点")?;
    let Some(selected) = [
        "explain",
        "compare",
        "replay",
        "volume-breakout",
        "quiet-pullback",
    ]
    .iter()
    .find_map(|tool| nodes.iter().rev().find(|n| n["tool"] == *tool)) else {
        return Ok((
            format!("任务 #{rid} 已完成 {} 个工具步骤。", nodes.len()),
            json!({"run":rid,"context":r["context"]}),
        ));
    };
    let artifact = eng(
        db,
        dir,
        "engine.artifact",
        json!({"id":rid,"node":selected["id"]}),
    )?;
    let mut link = json!({"run":rid,"node":selected["id"],"context":artifact["context"]});
    let text = match selected["tool"].as_str() {
        Some("compare") => {
            let days = artifact["days"].as_array().context("缺少差异表")?;
            if !days
                .iter()
                .any(|d| d["shared_valid"].as_u64().unwrap_or(0) > 0)
            {
                return Ok((
                    "区间内没有两支都可计算的证券日，无法判定新增或退出。".into(),
                    link,
                ));
            }
            let example = days
                .iter()
                .rev()
                .find(|d| {
                    d["added"].as_array().is_some_and(|a| !a.is_empty())
                        || d["removed"].as_array().is_some_and(|a| !a.is_empty())
                })
                .or(days.last());
            let mut detail = String::new();
            if let Some(d) = example {
                link["date"] = d["date"].clone();
                if let Some(row) = d["rows"].as_array().and_then(|rows| {
                    rows.iter()
                        .find(|r| matches!(r["change"].as_str(), Some("added" | "removed")))
                }) {
                    link["symbol"] = row["symbol"].clone();
                    detail = format!(
                        " 例如 {} 的 {}，实际量比 {}，阈值由 {} 调为 {}。",
                        d["date"].as_str().unwrap_or(""),
                        row["symbol"].as_str().unwrap_or(""),
                        number(&row["b"]["volume_ratio"]),
                        number(&artifact["rules_a"]["k"]),
                        number(&artifact["rules_b"]["k"])
                    );
                }
            }
            format!(
                "新增 {} 个证券日，退出 {} 个证券日，共同入选 {} 个证券日。{detail}",
                artifact["totals"]["added"],
                artifact["totals"]["removed"],
                artifact["totals"]["common"]
            )
        }
        Some("explain") => {
            link["date"] = artifact["date"].clone();
            let rows = artifact["rows"].as_array().context("缺少判定记录")?;
            let summaries: Vec<_> = rows
                .iter()
                .take(5)
                .map(|row| {
                    let conditions: Vec<_> = row["conditions"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|c| {
                            if c.get("operator").is_none() {
                                return format!(
                                    "{}（实测 {}，比较值 {}，{}）",
                                    c["label"].as_str().unwrap_or(""),
                                    number(&c["actual"]),
                                    number(&c["threshold"]),
                                    if c["passed"] == true {
                                        "满足"
                                    } else {
                                        "未满足"
                                    }
                                );
                            }
                            let unit = c["unit"].as_str().unwrap_or("");
                            let operator = match c["operator"].as_str() {
                                Some(">=") => "≥",
                                Some(op) => op,
                                None => "",
                            };
                            format!(
                                "{} {} {} {} {}（{}）",
                                c["label"].as_str().unwrap_or("指标"),
                                number(&c["actual"]),
                                operator,
                                number(&c["threshold"]),
                                unit,
                                if c["passed"] == true {
                                    "命中"
                                } else {
                                    "未命中"
                                }
                            )
                        })
                        .collect();
                    let sides = if row["b"].is_object() {
                        format!(
                            " A 版量比门槛 {}，B 版 {}，实测量比 {}。",
                            number(&row["a"]["rules"]["k"]),
                            number(&row["b"]["rules"]["k"]),
                            number(&row["b"]["volume_ratio"])
                        )
                    } else {
                        String::new()
                    };
                    format!(
                        "{}：{}{sides}",
                        row["symbol"].as_str().unwrap_or(""),
                        if conditions.is_empty() {
                            row["reason"].as_str().unwrap_or("数据不足").to_owned()
                        } else {
                            conditions.join("，")
                        }
                    )
                })
                .collect();
            if let Some(row) = rows.first() {
                link["symbol"] = row["symbol"].clone();
            }
            format!(
                "{} 的判定依据（{} 条）：{}",
                artifact["date"].as_str().unwrap_or(""),
                rows.len(),
                if summaries.is_empty() {
                    "当日没有入选标的。".to_owned()
                } else {
                    summaries.join("；")
                }
            )
        }
        _ => {
            let days = artifact["days"].as_array().context("缺少回放时间轴")?;
            let last = days.last().context("区间为空")?;
            link["date"] = last["date"].clone();
            if let Some(hit) = last["rows"]
                .as_array()
                .and_then(|rows| rows.iter().find(|r| r["status"] == "hit"))
            {
                link["symbol"] = hit["symbol"].clone();
            }
            if last["valid"].as_u64() == Some(0) {
                return Ok((
                    format!(
                        "{} 没有可计算标的。停牌 {} 只，历史不足 {} 只，行情缺口 {} 只。",
                        last["date"].as_str().unwrap_or(""),
                        last["suspended"],
                        last["short"],
                        last["gap"]
                    ),
                    link,
                ));
            }
            format!(
                "已回放 {} 个交易日。{} 入选 {} 只，有效样本 {} 只。",
                days.len(),
                last["date"].as_str().unwrap_or(""),
                last["hits"],
                last["valid"]
            )
        }
    };
    Ok((text, link))
}
