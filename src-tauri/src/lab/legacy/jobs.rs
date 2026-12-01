use std::fs::{self, File, TryLockError};
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};

use super::super::data;
use super::{artifacts, decode, graph, now, number};
use graph::{Node, Ready};

fn lockfile(dir: &Path, id: i64) -> Result<File> {
    let locks = dir.join("job-locks");
    fs::create_dir_all(&locks).context("无法建立任务锁目录")?;
    Ok(File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(locks.join(format!("{id}.lock")))?)
}

pub(super) fn recover(db: &mut Connection, dir: &Path) -> Result<()> {
    let ids = {
        let mut s = db.prepare("SELECT id FROM lab_runs WHERE status IN ('queued','running')")?;
        s.query_map([], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for id in ids {
        let owner = lockfile(dir, id)?;
        match owner.try_lock() {
            Ok(()) => {
                finish(
                    db,
                    dir,
                    id,
                    None,
                    "interrupted",
                    "原运行进程已退出，已完成的步骤和产物可在运行历史中查看",
                )?;
            }
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(e)) => return Err(e.into()),
        }
    }
    Ok(())
}

/// The IPC task holds the database restore guard until this run has reached a terminal state.
pub(super) fn run_version(db: &mut Connection, dir: &Path, version: i64) -> Result<Value> {
    recover(db, dir)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (project, raw): (i64, String) = tx
        .query_row(
            "SELECT project,plan FROM lab_flow_versions WHERE id=?",
            [version],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .context("已发布的工作流版本不存在")?;
    let ready = graph::ready(&tx, &decode(raw)?)?;
    let plan = &ready.plan;
    let c = &plan.context;
    tx.execute(
        "INSERT INTO lab_runs(plan,origin,project,attempt,workflow_version,source,status,
        created_at,dataset,pool,strategy,first_day,last_day)
        VALUES(?,'workflow',?,1,?,?,'queued',?,?,?,?,?,?)",
        params![
            serde_json::to_string(plan)?,
            project,
            version,
            ready.source,
            now(),
            number(c, "dataset")?,
            number(c, "pool")?,
            number(c, "strategy")?,
            c["start"].as_str(),
            c["end"].as_str()
        ],
    )?;
    let id = tx.last_insert_rowid();
    for (ordinal, node) in plan.nodes.iter().enumerate() {
        tx.execute(
            "INSERT INTO lab_steps(run,node,ordinal,tool,version,status,input_summary)
            VALUES(?,?,?,?,?,'queued',?)",
            params![
                id,
                node.id,
                ordinal as i64,
                node.tool,
                node.version,
                json!({"inputs":node.inputs,"params":node.params,"context":c}).to_string()
            ],
        )?;
    }
    let owner = lockfile(dir, id)?;
    owner.try_lock().context("无法取得研究任务的执行权")?;
    tx.commit()?;
    if let Err(e) = drive(db, dir, id, ready) {
        finish(db, dir, id, None, "failed", &format!("{e:#}"))?;
    }
    get(db, id)
}

fn finish(
    db: &mut Connection,
    dir: &Path,
    id: i64,
    node: Option<&str>,
    status: &str,
    reason: &str,
) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let ts = now();
    let count=tx.execute("UPDATE lab_runs SET status=?,finished_at=?,error=? WHERE id=? AND status IN ('queued','running')",
        params![status,ts,reason,id])?;
    if count == 0 {
        return Ok(());
    }
    if let Some(n) = node {
        tx.execute(
            "UPDATE lab_steps SET status=?1,finished_at=?2,error=?3,
             elapsed_ms=coalesce(elapsed_ms,CAST(max(0,(julianday(?2)-julianday(started_at))*86400000) AS INTEGER))
             WHERE run=?4 AND node=?5",
            params![status, ts, reason, id, n],
        )?;
    }
    tx.execute(
        "UPDATE lab_steps SET status=?1,finished_at=?2,error=?3,
         elapsed_ms=coalesce(elapsed_ms,CAST(max(0,(julianday(?2)-julianday(started_at))*86400000) AS INTEGER))
         WHERE run=?4 AND status='running'",
        params![status, ts, reason, id],
    )?;
    tx.execute("UPDATE lab_steps SET status='skipped',finished_at=?,error=? WHERE run=? AND status='queued'",
        params![ts,format!("任务已停止：{reason}"),id])?;
    // If a process died between atomic directory rename and SQLite commit, discard the unpublished directory.
    for stage in [true, false] {
        let path = artifacts::report_root(dir, id, stage);
        if path.is_dir() && fs::remove_dir_all(path).is_err() {
            // File permissions can also be the cause of the original failure. The terminal journal
            // still takes precedence and hides every unpublished report link.
            tx.execute(
                "UPDATE lab_runs SET error=? WHERE id=?",
                params![format!("{reason}；未发布的本地文件暂时无法清理"), id],
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}

fn cancelled(db: &Connection, id: i64) -> Result<bool> {
    Ok(db.query_row("SELECT cancel FROM lab_runs WHERE id=?", [id], |r| r.get(0))?)
}

fn drive(db: &mut Connection, dir: &Path, id: i64, ready: Ready) -> Result<()> {
    let control = Connection::open_with_flags(
        dir.join("research.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    control.busy_timeout(Duration::from_secs(10))?;
    db.execute(
        "UPDATE lab_runs SET status='running',started_at=? WHERE id=? AND status='queued'",
        params![now(), id],
    )?;
    let mut partial = false;
    for i in ready.order {
        let n = &ready.plan.nodes[i];
        if cancelled(&control, id)? {
            return finish(db, dir, id, None, "cancelled", "用户已取消，后续步骤已停止");
        }
        let start = Instant::now();
        db.execute(
            "UPDATE lab_steps SET status='running',started_at=? WHERE run=? AND node=?",
            params![now(), id, n.id],
        )?;
        let poll = || -> Result<()> {
            if cancelled(&control, id)? {
                bail!("用户已取消，工具已在安全边界停止");
            }
            if start.elapsed() > Duration::from_secs(120) {
                bail!("工具执行超过 120 秒，可重试");
            }
            Ok(())
        };
        let out = match execute(db, dir, id, &ready.plan.context, n, &poll).and_then(|v| {
            poll()?;
            Ok(v)
        }) {
            Ok(v) => v,
            Err(e) => {
                let status = if cancelled(&control, id)? {
                    "cancelled"
                } else {
                    "failed"
                };
                return finish(db, dir, id, Some(&n.id), status, &e.to_string());
            }
        };
        let waiting = out["waiting"] == true;
        let s = artifacts::summary(&n.tool, &out);
        partial |= s["partial"] == true;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO lab_artifacts(run,node,body) VALUES(?,?,?)",
            params![id, n.id, out.to_string()],
        )?;
        tx.execute("UPDATE lab_steps SET status='success',finished_at=?,elapsed_ms=?,output_summary=? WHERE run=? AND node=?",
            params![now(),start.elapsed().as_millis() as i64,s.to_string(),id,n.id])?;
        tx.commit()?;
        if waiting {
            let issue = out["issues"]
                .as_array()
                .and_then(|list| list.iter().find(|r| r["status"] == "gap"));
            let msg = issue
                .map(|r| {
                    format!(
                        "等待行情：{} {}，{}。修复数据后可使用新版本重新研究。",
                        r["symbol"].as_str().unwrap_or(""),
                        r["date"].as_str().unwrap_or(""),
                        r["reason"].as_str().unwrap_or("存在未知行情缺口")
                    )
                })
                .unwrap_or_else(|| "等待行情：严格覆盖下存在未知证券日缺口".into());
            return finish(db, dir, id, Some(&n.id), "waiting", &msg);
        }
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if cancelled(&tx, id)? {
        drop(tx);
        return finish(
            db,
            dir,
            id,
            None,
            "cancelled",
            "用户已取消，本次尝试尚未发布",
        );
    }
    if !partial {
        let trials = {
            let mut s = tx.prepare(
                "SELECT json_extract(a.body,'$.context.strategy'),json_extract(a.body,'$.rules')
                FROM lab_artifacts a JOIN lab_steps s ON a.run=s.run AND a.node=s.node WHERE a.run=?
                AND s.tool='replay' AND json_extract(a.body,'$.coverage.valid')>0",
            )?;
            s.query_map([id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        for (strategy, rules) in trials {
            data::mark_trial(&tx, strategy, &decode(rules)?)?;
        }
    }
    tx.execute(
        "UPDATE lab_runs SET status=?,finished_at=? WHERE id=?",
        params![if partial { "partial" } else { "success" }, now(), id],
    )?;
    let stage = artifacts::report_root(dir, id, true);
    if stage.exists() {
        fs::rename(&stage, artifacts::report_root(dir, id, false))
            .context("无法发布完整报告目录")?;
    }
    tx.commit()?;
    Ok(())
}

fn execute(
    db: &mut Connection,
    dir: &Path,
    id: i64,
    context: &Value,
    n: &Node,
    poll: &dyn Fn() -> Result<()>,
) -> Result<Value> {
    let input = |port: &str| artifact(db, id, &n.inputs[port]);
    match n.tool.as_str() {
        "load" => data::describe(db, context),
        "volume-breakout" | "quiet-pullback" => {
            let pattern =
                crate::lab::pattern::Pattern::from_tool(&n.tool).context("未知选股心法")?;
            data::run_pattern(
                db,
                &input("data")?["context"],
                pattern,
                n.params["hits_only"] == true,
                poll,
            )
        }
        "check" => {
            let loaded = input("data")?;
            let mut ctx = loaded["context"].clone();
            if let Some(strategy) = n.params["strategy"].as_i64() {
                ctx["strategy"] = json!(strategy);
            }
            let rules = if n.params["rules"].is_null() {
                data::rules(db, number(&ctx, "strategy")?)?
            } else {
                n.params["rules"].clone()
            };
            data::check(db, &ctx, &rules)
        }
        "replay" => {
            let window = input("window")?;
            data::replay(db, &window["context"], &window["rules"], poll)
        }
        "compare" => {
            let comp = artifacts::compare(&input("a")?, &input("b")?)?;
            if comp["comparable"] != true {
                bail!("比较输入口径不同：{}", comp["differences"]);
            }
            Ok(comp)
        }
        "explain" => {
            let v = input("result")?;
            artifacts::explain(db, dir, id, n, &v, poll)
        }
        "report" => {
            let mut src = input("result")?;
            src["report_time"] = json!(db.query_row(
                "SELECT started_at FROM lab_runs WHERE id=?",
                [id],
                |r| r.get::<_, String>(0)
            )?);
            artifacts::stage_report(dir, id, n, &src)
        }
        _ => bail!("本地工具不存在"),
    }
}

pub(super) fn artifact(db: &Connection, id: i64, node: &str) -> Result<Value> {
    let raw:Option<String>=db.query_row("SELECT CASE WHEN s.tool='report' AND r.status NOT IN ('success','partial')
        THEN json_set(json_remove(a.body,'$.files'),'$.published',json('false'),'$.files',json('{}'))
        ELSE a.body END FROM lab_artifacts a JOIN lab_steps s ON s.run=a.run AND s.node=a.node
        JOIN lab_runs r ON r.id=a.run WHERE a.run=? AND a.node=?",params![id,node],|r|r.get(0)).optional()?;
    decode(raw.context("该节点尚无已保存产物")?)
}

pub(super) const BRIEF:&str="id,status,origin,created_at,started_at,finished_at,project,session,parent,attempt,workflow_version,
    source,error,dataset,pool,strategy,first_day,last_day,json_extract(plan,'$.context.coverage'),cancel";

pub(super) fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let id = |i| r.get::<_, Option<i64>>(i);
    let s = |i| r.get::<_, Option<String>>(i);
    Ok(
        json!({"id":id(0)?,"status":s(1)?,"origin":s(2)?,"created_at":s(3)?,"started_at":s(4)?,"finished_at":s(5)?,
        "project":id(6)?,"session":id(7)?,"parent":id(8)?,"attempt":id(9)?,"workflow_version":id(10)?,"source":s(11)?,
        "error":s(12)?,"context":{"dataset":id(13)?,"pool":id(14)?,"strategy":id(15)?,"start":s(16)?,"end":s(17)?,"coverage":s(18)?},
        "cancel_requested":r.get::<_,bool>(19)?}),
    )
}

fn brief(db: &Connection, id: i64) -> Result<Value> {
    db.query_row(
        &format!("SELECT {BRIEF} FROM lab_runs WHERE id=?"),
        [id],
        row,
    )
    .optional()?
    .context("研究运行不存在")
}

pub(super) fn get(db: &Connection, id: i64) -> Result<Value> {
    let mut info = brief(db, id)?;
    info["plan"] =
        decode(db.query_row("SELECT plan FROM lab_runs WHERE id=?", [id], |r| r.get(0))?)?;
    let mut stmt=db.prepare("SELECT s.node,s.tool,s.version,s.status,s.started_at,s.finished_at,s.elapsed_ms,s.input_summary,
        s.output_summary,s.error,s.reused_from,EXISTS(SELECT 1 FROM lab_artifacts a WHERE a.run=s.run AND a.node=s.node)
        FROM lab_steps s WHERE s.run=? ORDER BY s.ordinal")?;
    let mut cursor = stmt.query([id])?;
    let mut steps = Vec::new();
    while let Some(r) = cursor.next()? {
        let node: String = r.get(0)?;
        let tool: String = r.get(1)?;
        let mut summary = r.get::<_, Option<String>>(8)?.map(decode).transpose()?;
        if tool == "report"
            && !matches!(info["status"].as_str(), Some("success" | "partial"))
            && let Some(ref mut s) = summary
        {
            s["files"] = json!({});
            s["published"] = json!(false);
        }
        steps.push(json!({"id":node,"tool":tool,"version":r.get::<_,i64>(2)?,"status":r.get::<_,String>(3)?,
            "started_at":r.get::<_,Option<String>>(4)?,"finished_at":r.get::<_,Option<String>>(5)?,
            "elapsed_ms":r.get::<_,Option<i64>>(6)?,"input_summary":decode(r.get(7)?)?,
            "output_summary":summary,"error":r.get::<_,Option<String>>(9)?,
            "reused_from":r.get::<_,Option<i64>>(10)?,"artifact":if r.get::<_,bool>(11)?{Some(&node)}else{None}}));
    }
    info["steps"] = json!(steps);
    Ok(info)
}
