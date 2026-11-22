use std::path::Path;

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};

use super::super::data;
use super::{decode, graph, jobs, name, now, number, string};

fn draft(db: &Connection, id: i64) -> Result<Value> {
    let (mut item,plan,layout)=db.query_row(
        "SELECT project,name,plan,layout,updated_at FROM lab_flow_drafts WHERE id=?",[id],|r|Ok((
            json!({"id":id,"project":r.get::<_,i64>(0)?,"name":r.get::<_,String>(1)?,"updated_at":r.get::<_,String>(4)?}),
            r.get::<_,String>(2)?,r.get::<_,String>(3)?))).optional()?.context("工作流草稿不存在")?;
    item["plan"] = decode(plan)?;
    item["layout"] = decode(layout)?;
    Ok(item)
}

fn version_brief(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(
        json!({"id":r.get::<_,i64>(0)?,"draft":r.get::<_,i64>(1)?,"name":r.get::<_,String>(2)?,
        "project":r.get::<_,i64>(3)?,"version":r.get::<_,i64>(4)?,"created_at":r.get::<_,String>(5)?,"trial":r.get::<_,i64>(6)?}),
    )
}

pub(super) fn version(db: &Connection, id: i64) -> Result<Value> {
    let (mut item,plan,layout)=db.query_row(
        "SELECT id,draft,name,project,version,created_at,trial,plan,layout FROM lab_flow_versions WHERE id=?",[id],
        |r|Ok((version_brief(r)?,r.get::<_,String>(7)?,r.get::<_,String>(8)?))).optional()?.context("已发布的工作流版本不存在")?;
    item["plan"] = decode(plan)?;
    item["layout"] = decode(layout)?;
    Ok(item)
}

fn lookup(db: &Connection, a: &Value) -> Result<Value> {
    let name = name(a)?;
    let project = data::project_id(db, a["project"].as_i64())?;
    let found: Option<i64> = db
        .query_row(
            "SELECT id FROM lab_flow_versions WHERE project=? AND name=? ORDER BY id DESC LIMIT 1",
            params![project, name],
            |r| r.get(0),
        )
        .optional()?;
    version(
        db,
        found.with_context(|| format!("此项目中未找到已发布流程「{name}」"))?,
    )
}

fn list(db: &Connection, a: &Value) -> Result<Value> {
    let project = data::project_id(db, a["project"].as_i64())?;
    let mut d=db.prepare("SELECT id,name,project,updated_at FROM lab_flow_drafts WHERE ?1 IS NULL OR project=?1 ORDER BY updated_at DESC,id DESC")?;
    let drafts = d
        .query_map([project], |r| {
            Ok(json!({"id":r.get::<_,i64>(0)?,"name":r.get::<_,String>(1)?,
        "project":r.get::<_,i64>(2)?,"updated_at":r.get::<_,String>(3)?}))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut v=db.prepare("SELECT id,draft,name,project,version,created_at,trial FROM lab_flow_versions WHERE ?1 IS NULL OR project=?1 ORDER BY id DESC")?;
    let versions = v
        .query_map([project], version_brief)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({"drafts":drafts,"versions":versions}))
}

fn save(db: &mut Connection, a: &Value) -> Result<Value> {
    let name = name(a)?;
    if !a["plan"].is_object() {
        bail!("草稿计划须为对象");
    }
    let layout = a.get("layout");
    if layout.is_some_and(|v| !v.is_object()) {
        bail!("画布布局须为对象");
    }
    let raw = a["plan"].to_string();
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let id = if let Some(id) = a["id"].as_i64() {
        let old = draft(&tx, id)?;
        if a["project"]
            .as_i64()
            .is_some_and(|p| old["project"].as_i64() != Some(p))
        {
            bail!("此草稿属于另一个项目");
        }
        let layout = layout.unwrap_or(&old["layout"]).to_string();
        tx.execute(
            "UPDATE lab_flow_drafts SET name=?,plan=?,layout=?,updated_at=? WHERE id=?",
            params![name, raw, layout, now(), id],
        )
        .context("无法保存草稿，请检查名称是否已被占用")?;
        id
    } else {
        tx.execute(
            "INSERT INTO lab_flow_drafts(project,name,plan,layout,updated_at) VALUES(?,?,?,?,?)",
            params![
                data::project_id(&tx, a["project"].as_i64())?,
                name,
                raw,
                layout.cloned().unwrap_or_else(|| json!({})).to_string(),
                now()
            ],
        )
        .context("无法新建草稿，请使用项目内尚未占用的名称")?;
        tx.last_insert_rowid()
    };
    let result = draft(&tx, id)?;
    tx.commit()?;
    Ok(result)
}

fn publish(db: &mut Connection, a: &Value) -> Result<Value> {
    let id = number(a, "id")?;
    let trial = number(a, "trial")?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let draft = draft(&tx, id)?;
    let ready = graph::ready(&tx, &draft["plan"])?;
    let canonical = serde_json::to_value(ready.plan)?;
    if a["project"].as_i64().is_some_and(|p| draft["project"] != p) {
        bail!("草稿属于另一个研究项目");
    }
    let (status, trial_plan): (String, String) = tx
        .query_row(
            "SELECT status,plan FROM lab_runs WHERE id=? AND project=?",
            params![trial, number(&draft, "project")?],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .context("请先在当前项目试跑此版本")?;
    if !matches!(status.as_str(), "success" | "partial") || decode(trial_plan)? != canonical {
        bail!("当前草稿与已完成的试跑不一致，请先试跑并查看结果");
    }
    let has_valid: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM lab_steps WHERE run=? AND tool IN ('replay','volume-breakout','quiet-pullback') AND status='success'
        AND json_extract(output_summary,'$.coverage.valid')>0)",
        [trial],
        |r| r.get(0),
    )?;
    if !has_valid {
        bail!("发布需要至少一个含有效证券日的回放试跑");
    }
    let previous: Option<i64> = tx
        .query_row(
            "SELECT id FROM lab_flow_versions WHERE draft=? ORDER BY version DESC LIMIT 1",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    let mut next = 1;
    if let Some(prior) = previous {
        let last = version(&tx, prior)?;
        if last["plan"] == canonical
            && last["name"] == draft["name"]
            && last["layout"] == draft["layout"]
        {
            return Ok(last);
        }
        next = number(&last, "version")? + 1;
    }
    tx.execute("INSERT INTO lab_flow_versions(draft,project,name,version,plan,layout,trial,created_at) VALUES(?,?,?,?,?,?,?,?)",
        params![id,number(&draft,"project")?,string(&draft,"name")?,next,canonical.to_string(),draft["layout"].to_string(),trial,now()])?;
    let output = version(&tx, tx.last_insert_rowid())?;
    tx.commit()?;
    Ok(output)
}

pub(super) fn call(db: &mut Connection, dir: &Path, op: &str, a: &Value) -> Result<Value> {
    match op {
        "flow.list" => list(db, a),
        "flow.draft.get" => draft(db, number(a, "id")?),
        "flow.draft.save" => save(db, a),
        "flow.publish" => publish(db, a),
        "flow.lookup" => lookup(db, a),
        "flow.version" => version(db, number(a, "id")?),
        "flow.run" => {
            let f = if let Some(id) = a["version"].as_i64() {
                version(db, id)?
            } else {
                lookup(db, a)?
            };
            if a["project"].as_i64().is_some_and(|p| f["project"] != p) {
                bail!("版本属于另一个研究项目");
            }
            jobs::run(
                db,
                dir,
                &json!({"plan":f["plan"],"workflow_version":f["id"],"project":f["project"],
                "session":a["session"],"origin":a["origin"].as_str().unwrap_or("workflow")}),
            )
        }
        _ => bail!("未知的工作流操作"),
    }
}
