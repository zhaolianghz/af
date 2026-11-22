//! Offline research workflow registry and durable, typed graph runner.
use std::path::Path;

use anyhow::{Result, anyhow, bail};
use chrono::{SecondsFormat, Utc};
use rusqlite::Connection;
use serde_json::{Value, json};

mod artifacts;
mod flows;
mod graph;
mod jobs;
mod schedules;
mod skills;
#[cfg(test)]
mod tests;

pub fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS lab_runs (
            id INTEGER PRIMARY KEY, plan TEXT NOT NULL, origin TEXT NOT NULL, project INTEGER,
            session INTEGER, parent INTEGER, retry_of INTEGER UNIQUE, attempt INTEGER NOT NULL,
            workflow_version INTEGER, business_key TEXT, source TEXT NOT NULL, status TEXT NOT NULL,
            cancel INTEGER NOT NULL DEFAULT 0, created_at TEXT NOT NULL, started_at TEXT,
            finished_at TEXT, error TEXT, dataset INTEGER NOT NULL, pool INTEGER NOT NULL,
            strategy INTEGER NOT NULL, first_day TEXT NOT NULL, last_day TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS lab_runs_status ON lab_runs(status);
        CREATE TABLE IF NOT EXISTS lab_steps (
            run INTEGER NOT NULL REFERENCES lab_runs(id), node TEXT NOT NULL, ordinal INTEGER NOT NULL,
            tool TEXT NOT NULL, version INTEGER NOT NULL, status TEXT NOT NULL, started_at TEXT,
            finished_at TEXT, elapsed_ms INTEGER, input_summary TEXT NOT NULL, output_summary TEXT,
            error TEXT, reused_from INTEGER, PRIMARY KEY(run,node)
        );
        CREATE TABLE IF NOT EXISTS lab_artifacts (
            run INTEGER NOT NULL, node TEXT NOT NULL, body TEXT NOT NULL, PRIMARY KEY(run,node),
            FOREIGN KEY(run,node) REFERENCES lab_steps(run,node)
        );
        CREATE TABLE IF NOT EXISTS lab_flow_drafts (
            id INTEGER PRIMARY KEY, project INTEGER NOT NULL, name TEXT NOT NULL,
            plan TEXT NOT NULL, layout TEXT NOT NULL, updated_at TEXT NOT NULL,
            UNIQUE(project,name)
        );
        CREATE TABLE IF NOT EXISTS lab_flow_versions (
            id INTEGER PRIMARY KEY, draft INTEGER NOT NULL REFERENCES lab_flow_drafts(id),
            project INTEGER NOT NULL, name TEXT NOT NULL, version INTEGER NOT NULL,
            plan TEXT NOT NULL, layout TEXT NOT NULL, trial INTEGER NOT NULL REFERENCES lab_runs(id),
            created_at TEXT NOT NULL, UNIQUE(draft,version)
        );
        CREATE INDEX IF NOT EXISTS lab_flow_names ON lab_flow_versions(project,name,id);
        CREATE TABLE IF NOT EXISTS lab_schedules (
            id INTEGER PRIMARY KEY, project INTEGER NOT NULL, name TEXT NOT NULL,
            workflow_version INTEGER NOT NULL REFERENCES lab_flow_versions(id),
            pool INTEGER NOT NULL, dataset INTEGER NOT NULL, coverage TEXT NOT NULL,
            time TEXT NOT NULL, enabled INTEGER NOT NULL, last_checked TEXT, last_due TEXT,
            last_run INTEGER, reason TEXT
        );
        CREATE TABLE IF NOT EXISTS lab_formal_runs (
            business_key TEXT PRIMARY KEY, run INTEGER NOT NULL REFERENCES lab_runs(id)
        );",
    )?;
    Ok(())
}

pub(super) use skills::named_screens;

pub fn template(kind: &str, context: &Value) -> Value {
    graph::template(kind, context)
}

pub(super) fn frozen_screen_plan(db: &Connection, ctx: &Value) -> Result<String> {
    Ok(serde_json::to_string(
        &graph::ready(db, &template("screen", ctx))?.plan,
    )?)
}

/// Compare graph inputs after WebView numeric and optional-slot normalization.
pub(super) fn same_plan(db: &Connection, left: &Value, right: &Value) -> bool {
    if left == right {
        return true;
    }
    match (graph::ready(db, left), graph::ready(db, right)) {
        (Ok(a), Ok(b)) => a.plan == b.plan,
        _ => false,
    }
}

pub fn call(db: &mut Connection, dir: &Path, op: &str, a: &Value) -> Result<Value> {
    jobs::recover(db, dir)?;
    match op {
        "skill.list" => Ok(json!({"skills":skills::catalog()})),
        "skill.plan" => {
            let plan = skills::plan(db, a)?;
            Ok(serde_json::to_value(graph::ready(db, &plan)?.plan)?)
        }
        "skill.run" => skills::run(db, dir, a),
        "engine.catalog" => Ok(json!({"tools":graph::catalog()})),
        "engine.template" => {
            let kind = string(a, "kind")?;
            if !matches!(kind, "screen" | "compare" | "explain")
                && super::pattern::Pattern::from_tool(kind).is_none()
            {
                bail!("从盘后筛选、参数比较、个股复盘中选择模板");
            }
            let mut plan = graph::template(kind, &a["context"]);
            if kind == "compare" {
                let mut rules = super::data::rules(db, number(&a["context"], "strategy")?)?;
                let k = rules["k"].as_f64().unwrap_or(2.);
                rules["k"] = json!(if k > 1.5 { 1.5 } else { 2. });
                plan["nodes"][3]["params"]["rules"] = rules;
            }
            Ok(plan)
        }
        "engine.validate" => Ok(graph::validation(db, &a["plan"])),
        "engine.run" => jobs::run(db, dir, a),
        "engine.get" => jobs::get(db, number(a, "id")?),
        "engine.list" => jobs::list(db, a),
        "engine.artifact" => jobs::artifact(db, number(a, "id")?, string(a, "node")?),
        "engine.cancel" => jobs::cancel(db, number(a, "id")?),
        "engine.retry" => jobs::retry(db, dir, number(a, "id")?),
        "engine.compare" | "engine.align" => jobs::compare_runs(db, a, op == "engine.align"),
        "engine.export" => jobs::export(db, dir, a),
        "flow.list" | "flow.draft.save" | "flow.draft.get" | "flow.publish" | "flow.lookup"
        | "flow.version" | "flow.run" => flows::call(db, dir, op, a),
        "schedule.list" | "schedule.save" | "schedule.preview" | "schedule.tick" => {
            schedules::call(db, dir, op, a)
        }
        _ => bail!("未知工作流操作 {op}"),
    }
}

fn number(v: &Value, key: &str) -> Result<i64> {
    v[key]
        .as_i64()
        .filter(|n| *n > 0)
        .ok_or_else(|| anyhow!("缺少有效编号 {key}"))
}

fn string<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| anyhow!("请填写 {key}"))
}

fn name(v: &Value) -> Result<&str> {
    let s = string(v, "name")?.trim();
    if s.chars().count() > 100 || s.chars().any(char::is_control) {
        bail!("名称应为 1 至 100 个可显示字符");
    }
    Ok(s)
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn decode(raw: String) -> Result<Value> {
    Ok(serde_json::from_str(&raw)?)
}
