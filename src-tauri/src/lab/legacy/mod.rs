//! Compatibility with published research graphs and their immutable dataset, pool and strategy IDs.
mod artifacts;
mod graph;
mod jobs;

use anyhow::{Context, Result, anyhow, ensure};
use chrono::{SecondsFormat, Utc};
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

const IMPORT_KEY: &str = "upgrade.legacy-research-conversations.v1";

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn decode(raw: String) -> Result<Value> {
    Ok(serde_json::from_str(&raw)?)
}

fn number(v: &Value, key: &str) -> Result<i64> {
    v[key]
        .as_i64()
        .filter(|id| *id > 0)
        .ok_or_else(|| anyhow!("缺少有效编号 {key}"))
}

fn open_existing(dir: &Path, write: bool) -> Result<Option<Connection>> {
    let path = dir.join("research.sqlite");
    if !path.try_exists()? {
        return Ok(None);
    }
    let flags = if write {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let db = Connection::open_with_flags(&path, flags)?;
    db.busy_timeout(Duration::from_secs(8))?;
    db.execute_batch("PRAGMA foreign_keys=ON")?;
    Ok(Some(db))
}

fn has_table(db: &Connection, table: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?)",
        [table],
        |r| r.get(0),
    )?)
}

pub fn recover_runs(dir: &Path) -> Result<()> {
    let Some(db) = open_existing(dir, false)? else {
        return Ok(());
    };
    if !has_table(&db, "lab_runs")? {
        return Ok(());
    }
    let active = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM lab_runs WHERE status IN ('queued','running'))",
        [],
        |r| r.get::<_, bool>(0),
    )?;
    if active && let Some(mut writer) = open_existing(dir, true)? {
        jobs::recover(&mut writer, dir)?;
    }
    Ok(())
}

fn imported(db: &Connection) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM app_settings WHERE key=?)",
        [IMPORT_KEY],
        |r| r.get(0),
    )?)
}

/// Copy the original transcript in message-ID order so normal Harness reads and follow-ups work.
/// The marker is committed with the rows, including empty conversations and all tool metadata.
pub fn import_conversations(dir: &Path, workbench: &Connection) -> Result<()> {
    if imported(workbench)? {
        return Ok(());
    }
    let Some(mut source) = open_existing(dir, false)? else {
        return Ok(());
    };
    let snapshot = source.transaction()?;
    if !has_table(&snapshot, "lab_conversations")? {
        return Ok(());
    }
    let tx = Transaction::new_unchecked(workbench, TransactionBehavior::Immediate)?;
    if imported(&tx)? {
        return Ok(());
    }
    {
        let mut sessions = snapshot.prepare(
            "SELECT c.id,c.name,c.project,c.touched,coalesce((SELECT m.at FROM lab_messages m
               WHERE m.session=c.id ORDER BY m.id LIMIT 1),c.touched) FROM lab_conversations c ORDER BY c.id")?;
        let mut insert = tx.prepare(
            "INSERT INTO harness_threads(id,title,pool_scope,created_at,updated_at)
               VALUES(?,?,?,?,?)",
        )?;
        let mut rows = sessions.query([])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            insert.execute(params![
                format!("legacy_chat_{id}"),
                row.get::<_, String>(1)?,
                format!("旧版研究项目 #{}", row.get::<_, i64>(2)?),
                row.get::<_, String>(4)?,
                row.get::<_, String>(3)?
            ])?;
        }
        let mut messages = snapshot
            .prepare("SELECT id,session,role,content,metadata,at FROM lab_messages ORDER BY id")?;
        let mut insert = tx.prepare("INSERT INTO harness_steps(id,thread_id,role,mode,content,artifact_kind,artifact_json,created_at)
                VALUES(?,?,?,'旧版研究',?,'legacy_research',?,?)")?;
        let mut rows = messages.query([])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let session: i64 = row.get(1)?;
            let metadata = decode(row.get(4)?)
                .with_context(|| format!("读取旧版消息 #{id} 的研究记录失败"))?;
            let artifacts = if metadata == json!({}) {
                json!([])
            } else {
                json!([{"kind":"legacy_research","title":"原始研究记录","payload": metadata}])
            };
            insert.execute(params![
                format!("legacy_msg_{id}"),
                format!("legacy_chat_{session}"),
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                artifacts.to_string(),
                row.get::<_, String>(5)?
            ])?;
        }
    }
    tx.execute(
        "INSERT INTO app_settings(key,value_json,updated_at) VALUES(?,'true',?)",
        params![IMPORT_KEY, now()],
    )?;
    tx.commit()?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Request {
    Catalog,
    Runs { before: Option<i64> },
    Draft { id: i64 },
    Version { id: i64 },
    Run { id: i64 },
    Artifact { id: i64, node: String },
    RunVersion { id: i64 },
}

fn run_page(db: &Connection, before: Option<i64>) -> Result<Value> {
    let mut stmt = db.prepare(&format!(
        "SELECT {} FROM lab_runs WHERE ?1 IS NULL OR id<?1 ORDER BY id DESC LIMIT 51",
        jobs::BRIEF
    ))?;
    let mut runs = stmt
        .query_map([before], jobs::row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let more = runs.len() > 50;
    runs.truncate(50);
    Ok(json!({"runs":runs,"more":more}))
}

fn catalog(db: &Connection) -> Result<Value> {
    let mut stmt = db.prepare("SELECT id,project,name,version,trial,draft,created_at FROM lab_flow_versions ORDER BY id DESC")?;
    let versions = stmt
        .query_map([], |r| {
            Ok(json!({"id":r.get::<_,i64>(0)?,"project":r.get::<_,i64>(1)?,
        "name":r.get::<_,String>(2)?,"version":r.get::<_,i64>(3)?,"trial":r.get::<_,i64>(4)?,
        "draft":r.get::<_,i64>(5)?,"at":r.get::<_,String>(6)?}))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut stmt = db.prepare(
        "SELECT id,project,name,updated_at FROM lab_flow_drafts ORDER BY updated_at DESC,id DESC",
    )?;
    let drafts = stmt
        .query_map([], |r| {
            Ok(json!({"id":r.get::<_,i64>(0)?,"project":r.get::<_,i64>(1)?,
        "name":r.get::<_,String>(2)?,"at":r.get::<_,String>(3)?}))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({"versions":versions,"drafts":drafts,"history":run_page(db,None)?}))
}

fn definition(db: &Connection, id: i64, published: bool) -> Result<Value> {
    let sql = if published {
        "SELECT plan,layout FROM lab_flow_versions WHERE id=?"
    } else {
        "SELECT plan,layout FROM lab_flow_drafts WHERE id=?"
    };
    let (plan, layout): (String, String) = db
        .query_row(sql, [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?
        .context("旧版工作流不存在")?;
    Ok(json!({"plan":decode(plan)?,"layout":decode(layout)?}))
}

pub fn query(dir: &Path, req: Request) -> Result<Value> {
    let db = open_existing(dir, matches!(req, Request::RunVersion { .. }))?;
    if matches!(req, Request::Catalog)
        && match &db {
            None => true,
            Some(db) => !has_table(db, "lab_runs")?,
        }
    {
        return Ok(json!({"versions":[],"drafts":[],"history":{"runs":[],"more":false}}));
    }
    let mut db = db.context("未找到原研究数据库 research.sqlite")?;
    match req {
        Request::Catalog => catalog(&db),
        Request::Runs { before } => run_page(&db, before),
        Request::Draft { id } => definition(&db, id, false),
        Request::Version { id } => definition(&db, id, true),
        Request::Run { id } => jobs::get(&db, id),
        Request::Artifact { id, node } => jobs::artifact(&db, id, &node),
        Request::RunVersion { id } => {
            ensure!(id > 0, "缺少已发布版本编号");
            jobs::run_version(&mut db, dir, id)
        }
    }
}

#[cfg(test)]
mod tests;
