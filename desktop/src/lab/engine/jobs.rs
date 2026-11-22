use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};

use super::super::{chat, data};
use super::{artifacts, decode, flows, graph, now, number, string};
use graph::{Node, Ready};

#[derive(Default)]
pub(super) struct Trigger {
    pub origin: String,
    pub project: Option<i64>,
    pub session: Option<i64>,
    pub source_message: Option<i64>,
    pub rerun: bool,
    pub parent: Option<i64>,
    pub retry_of: Option<i64>,
    pub attempt: i64,
    pub version: Option<i64>,
    pub business: Option<String>,
    pub schedule: Option<(i64, String)>,
}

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
                    "运行进程已退出，已保存的步骤可以在重试时复用",
                )?;
            }
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(e)) => return Err(e.into()),
        }
    }
    Ok(())
}

pub(super) fn run(db: &mut Connection, dir: &Path, a: &Value) -> Result<Value> {
    let ready = graph::ready(db, &a["plan"])?;
    let version = a["workflow_version"].as_i64();
    let mut project = a["project"]
        .as_i64()
        .or_else(|| a["plan"]["context"]["project"].as_i64());
    if let Some(session) = a["session"].as_i64() {
        let owner: i64 = db
            .query_row(
                "SELECT project FROM lab_conversations WHERE id=?",
                [session],
                |r| r.get(0),
            )
            .optional()?
            .context("研究会话不存在")?;
        if project.is_some_and(|p| p != owner) {
            bail!("会话属于另一个研究项目");
        }
        project = Some(owner);
    }
    if let Some(v) = version {
        let published = flows::version(db, v)?;
        let owner = number(&published, "project")?;
        if project.is_some_and(|p| p != owner) {
            bail!("发布版本属于另一个研究项目");
        }
        project = Some(owner);
        if !super::same_plan(db, &published["plan"], &serde_json::to_value(&ready.plan)?) {
            bail!("运行计划与已发布工作流的冻结输入不一致");
        }
    }
    let origin = a["origin"].as_str().unwrap_or("manual");
    if !matches!(
        origin,
        "manual"
            | "workflow"
            | "chat"
            | "workbench"
            | "strategy"
            | "assistant"
            | "editor"
            | "online"
    ) {
        bail!("未知的研究触发入口");
    }
    enqueue(
        db,
        dir,
        ready,
        Trigger {
            origin: origin.into(),
            project,
            session: a["session"].as_i64(),
            source_message: a["source_message"].as_i64(),
            rerun: a["rerun"] == true,
            parent: a["parent"].as_i64(),
            version,
            attempt: 1,
            ..Default::default()
        },
    )
}

// Older edited proposals could share the same message ID while carrying distinct plans.
// Compare their immutable run snapshots before deciding that a tap is a duplicate.
fn existing_submission(
    db: &Connection,
    session: i64,
    source: i64,
    plan: &Value,
) -> Result<Option<i64>> {
    let mut stmt = db.prepare(
        "SELECT r.id,r.plan FROM lab_messages m JOIN lab_runs r
        ON r.id=json_extract(m.metadata,'$.run') AND r.session=m.session
        WHERE m.session=? AND m.role='tool' AND json_extract(m.metadata,'$.source_message')=?
        ORDER BY m.id DESC",
    )?;
    let mut rows = stmt.query(params![session, source])?;
    while let Some(row) = rows.next()? {
        if super::same_plan(db, &decode(row.get(1)?)?, plan) {
            return Ok(Some(row.get(0)?));
        }
    }
    Ok(None)
}

pub(super) fn enqueue(db: &mut Connection, dir: &Path, ready: Ready, t: Trigger) -> Result<Value> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let project = data::project_id(&tx, t.project)?;
    if let Some(parent) = t.parent {
        let owner: i64 = tx
            .query_row("SELECT project FROM lab_runs WHERE id=?", [parent], |r| {
                r.get(0)
            })
            .optional()?
            .context("所引用的先前运行不存在")?;
        if project != owner {
            bail!("先前运行属于另一个研究项目");
        }
    }
    if let Some((schedule, clock)) = &t.schedule {
        let c = &ready.plan.context;
        let matches:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM lab_schedules WHERE id=? AND project=?
            AND enabled=1 AND workflow_version=? AND pool=? AND dataset=? AND coverage=? AND time=?)",
            params![schedule,project,t.version,number(c,"pool")?,number(c,"dataset")?,string(c,"coverage")?,clock],
            |r|r.get(0))?;
        if !matches {
            bail!("调度配置刚刚改变，请按新配置重新检查时间");
        }
    }
    if let Some(key) = &t.business {
        let current: Option<i64> = tx
            .query_row(
                "SELECT run FROM lab_formal_runs WHERE business_key=?",
                [key],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = current
            && Some(id) != t.retry_of
        {
            return Ok(json!({"id":id,"workflow_version":t.version,"deduplicated":true}));
        }
    }
    if let Some(parent) = t.retry_of {
        let existing: Option<i64> = tx
            .query_row("SELECT id FROM lab_runs WHERE retry_of=?", [parent], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(id) = existing {
            return Ok(json!({"id":id,"parent":parent,"deduplicated":true}));
        }
    }
    let p = &ready.plan;
    let c = &p.context;
    let plan = serde_json::to_value(p)?;
    let chat_session = t
        .session
        .filter(|_| t.origin == "chat" || t.retry_of.is_some());
    let mut source = t.source_message;
    if let Some(session) = chat_session {
        if let Some(previous) = t.retry_of {
            source=tx.query_row("SELECT json_extract(metadata,'$.source_message') FROM lab_messages
                WHERE session=? AND role='tool' AND json_extract(metadata,'$.run')=? ORDER BY id DESC LIMIT 1",
                params![session,previous],|r|r.get::<_,Option<i64>>(0)).optional()?.flatten();
        } else if let Some(message) = source {
            let proposal: String = tx
                .query_row(
                    "SELECT json_extract(metadata,'$.plan') FROM lab_messages
                WHERE id=? AND session=? AND role='assistant'",
                    params![message, session],
                    |r| r.get(0),
                )
                .optional()?
                .context("研究计划消息不属于此会话")?;
            if !super::same_plan(&tx, &decode(proposal)?, &plan) {
                bail!("提交的计划与会话消息不一致");
            }
            if !t.rerun
                && let Some(id) = existing_submission(&tx, session, message, &plan)?
            {
                return Ok(json!({"id":id,"workflow_version":t.version,"deduplicated":true}));
            }
        }
    }
    let raw = serde_json::to_string(p)?;
    tx.execute("INSERT INTO lab_runs(plan,origin,project,session,parent,retry_of,attempt,workflow_version,business_key,
        source,status,created_at,dataset,pool,strategy,first_day,last_day)
        VALUES(?,?,?,?,?,?,?,?,?,?,'queued',?,?,?,?,?,?)",
        params![raw,t.origin,project,t.session,t.parent,t.retry_of,t.attempt,t.version,t.business,
            ready.source,now(),number(c,"dataset")?,number(c,"pool")?,number(c,"strategy")?,string(c,"start")?,string(c,"end")?])?;
    let id = tx.last_insert_rowid();
    for (i, n) in p.nodes.iter().enumerate() {
        tx.execute("INSERT INTO lab_steps(run,node,ordinal,tool,version,status,input_summary) VALUES(?,?,?,?,?,'queued',?)",
            params![id,n.id,i as i64,n.tool,n.version,json!({"inputs":n.inputs,"params":n.params,"context":c}).to_string()])?;
    }
    if let Some(key) = &t.business {
        tx.execute("INSERT INTO lab_formal_runs(business_key,run) VALUES(?,?) ON CONFLICT(business_key) DO UPDATE SET run=excluded.run",
            params![key,id])?;
    }
    if let Some(session) = chat_session {
        chat::submitted(&tx, session, id, &plan, source, t.retry_of)?;
    }
    // The lock precedes publication of the queued row. A reader can never mistake a new job for an orphan.
    let owner = lockfile(dir, id)?;
    owner.try_lock().context("无法取得研究任务的执行权")?;
    tx.commit()?;
    let owned_dir = dir.to_owned();
    let spawn = thread::Builder::new()
        .name(format!("research-{id}"))
        .spawn(move || worker(owned_dir, id, ready, owner));
    if spawn.is_err() {
        finish(
            db,
            dir,
            id,
            None,
            "failed",
            "本地执行线程未能启动，可以重试",
        )?;
    }
    Ok(json!({"id":id,"parent":t.parent,"workflow_version":t.version,"deduplicated":false}))
}

fn worker(dir: PathBuf, id: i64, ready: Ready, _owner: File) {
    let Ok(mut db) = super::super::open(&dir) else {
        return;
    };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        drive(&mut db, &dir, id, ready)
    }));
    match result {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            let _ = finish(&mut db, &dir, id, None, "failed", &e.to_string());
        }
        Err(_) => {
            let _ = finish(
                &mut db,
                &dir,
                id,
                None,
                "interrupted",
                "研究工具意外停止，已保存的可复用步骤仍可查看",
            );
        }
    }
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
    let parent: Option<i64> =
        db.query_row("SELECT retry_of FROM lab_runs WHERE id=?", [id], |r| {
            r.get(0)
        })?;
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
        if let Some(prior) = parent
            && matches!(n.tool.as_str(), "load" | "check" | "replay" | "compare")
            && let Some(s) = reuse(db, id, prior, n)?
        {
            partial |= s["partial"] == true;
            continue;
        }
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

fn reuse(db: &mut Connection, id: i64, prior: i64, n: &Node) -> Result<Option<Value>> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Retry is a clone of the exact frozen plan. Files and attempt-specific evidence are regenerated.
    let summary:Option<String>=tx.query_row("SELECT output_summary FROM lab_steps WHERE run=? AND node=? AND tool=?
        AND version=? AND status='success' AND EXISTS (SELECT 1 FROM lab_artifacts WHERE run=? AND node=?)",
        params![prior,n.id,n.tool,n.version,prior,n.id],|r|r.get(0)).optional()?;
    let Some(summary) = summary else {
        return Ok(None);
    };
    if decode(summary.clone())?["waiting"] == true {
        return Ok(None);
    }
    tx.execute(
        "INSERT INTO lab_artifacts SELECT ?,node,body FROM lab_artifacts WHERE run=? AND node=?",
        params![id, prior, n.id],
    )?;
    tx.execute("UPDATE lab_steps SET status='success',elapsed_ms=0,finished_at=?,output_summary=?,reused_from=? WHERE run=? AND node=?",
        params![now(),summary,prior,id,n.id])?;
    tx.commit()?;
    Ok(Some(decode(summary)?))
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

const BRIEF:&str="id,status,origin,created_at,started_at,finished_at,project,session,parent,attempt,workflow_version,
    source,error,dataset,pool,strategy,first_day,last_day,json_extract(plan,'$.context.coverage'),cancel";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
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

pub(super) fn list(db: &Connection, a: &Value) -> Result<Value> {
    let mut stmt=db.prepare(&format!("SELECT {BRIEF},EXISTS(SELECT 1 FROM lab_steps s WHERE s.run=lab_runs.id AND s.tool='replay' AND s.status='success') FROM lab_runs WHERE
        (?1 IS NULL OR (?1 BETWEEN first_day AND last_day)) AND (?2 IS NULL OR strategy=?2 OR EXISTS
        (SELECT 1 FROM json_each(plan,'$.nodes') n WHERE json_extract(n.value,'$.params.strategy')=?2)) AND
        (?3 IS NULL OR source=?3) AND (?4 IS NULL OR status=?4) AND (?5 IS NULL OR origin=?5)
        AND (?6 IS NULL OR project=?6) ORDER BY id DESC LIMIT ?7 OFFSET ?8"))?;
    let runs = stmt
        .query_map(
            params![
                a["date"].as_str().filter(|s| !s.is_empty()),
                a["strategy"].as_i64(),
                a["source"].as_str().filter(|s| !s.is_empty()),
                a["status"].as_str().filter(|s| !s.is_empty()),
                a["origin"].as_str().filter(|s| !s.is_empty()),
                data::project_id(db, a["project"].as_i64())?,
                a["limit"].as_i64().unwrap_or(100).clamp(1, 1000),
                a["offset"].as_i64().unwrap_or(0).max(0)
            ],
            |r| {
                let mut item = row(r)?;
                item["has_replay"] = json!(r.get::<_, bool>(20)?);
                Ok(item)
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({"runs":runs}))
}

pub(super) fn cancel(db: &mut Connection, id: i64) -> Result<Value> {
    let changed = db.execute(
        "UPDATE lab_runs SET cancel=1 WHERE id=? AND status IN ('queued','running')",
        [id],
    )?;
    let s = brief(db, id)?;
    Ok(json!({"id":id,"status":s["status"],"cancel_requested":changed>0}))
}

pub(super) fn retry(db: &mut Connection, dir: &Path, id: i64) -> Result<Value> {
    let prior = get(db, id)?;
    let status = string(&prior, "status")?;
    if matches!(status, "queued" | "running") {
        return Ok(json!({"id":id,"deduplicated":true}));
    }
    if !matches!(status, "failed" | "waiting" | "interrupted" | "cancelled") {
        bail!("此运行已经完成，可从固定计划发起一次新的研究");
    }
    let business: Option<String> =
        db.query_row("SELECT business_key FROM lab_runs WHERE id=?", [id], |r| {
            r.get(0)
        })?;
    let ready = graph::ready(db, &prior["plan"])?;
    enqueue(
        db,
        dir,
        ready,
        Trigger {
            origin: "retry".into(),
            project: prior["project"].as_i64(),
            session: prior["session"].as_i64(),
            parent: Some(id),
            retry_of: Some(id),
            attempt: prior["attempt"].as_i64().unwrap_or(1) + 1,
            version: prior["workflow_version"].as_i64(),
            business,
            ..Default::default()
        },
    )
}

fn choose_node(
    db: &Connection,
    id: i64,
    explicit: Option<&str>,
    replay_only: bool,
) -> Result<(String, String)> {
    let s = brief(db, id)?;
    if !matches!(s["status"].as_str(), Some("success" | "partial")) {
        bail!("仅已完成的研究可以比较或导出");
    }
    db.query_row("SELECT node,tool FROM lab_steps WHERE run=?1 AND status='success' AND (?2 IS NULL OR node=?2)
        AND (tool='replay' OR (?3=0 AND tool IN ('report','compare','volume-breakout','quiet-pullback')))
        ORDER BY CASE tool WHEN 'report' THEN 1 WHEN 'compare' THEN 2 ELSE 3 END,ordinal DESC LIMIT 1",
        params![id,explicit,replay_only],|r|Ok((r.get(0)?,r.get(1)?))).optional()?.context("请选择已完成的回放、比较或摘要节点")
}

pub(super) fn compare_runs(db: &Connection, a: &Value, align: bool) -> Result<Value> {
    let get_replay = |key: &str, node: &str| -> Result<Value> {
        let id = number(a, key)?;
        let (n, _) = choose_node(db, id, a[node].as_str(), true)?;
        artifact(db, id, &n)
    };
    let left = get_replay("a_run", "a_node")?;
    let right = get_replay("b_run", "b_node")?;
    if !align {
        return artifacts::compare(&left, &right);
    }
    let mut plan = graph::template("compare", &left["context"]);
    plan["nodes"][1]["params"] =
        json!({"rules":left["rules"],"strategy":left["context"]["strategy"]});
    plan["nodes"][3]["params"] =
        json!({"rules":right["rules"],"strategy":right["context"]["strategy"]});
    Ok(plan)
}

pub(super) fn export(db: &Connection, dir: &Path, a: &Value) -> Result<Value> {
    let id = number(a, "id")?;
    let (node, tool) = choose_node(db, id, a["node"].as_str(), false)?;
    let format = string(a, "format")?;
    let raw = artifact(db, id, &node)?;
    let mut src = if tool == "report" {
        artifact(db, id, string(&raw, "input")?)?
    } else {
        raw
    };
    src["report_time"] = brief(db, id)?["started_at"].clone();
    let folder = artifacts::report_root(dir, id, false);
    let path = artifacts::write_file(&folder, id, &node, format, &src)?;
    Ok(json!({"path":path,"filename":path.file_name().and_then(|s|s.to_str())}))
}
