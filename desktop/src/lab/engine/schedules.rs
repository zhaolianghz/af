use anyhow::{Context, Result, bail};
use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::path::Path;

use super::super::data;
use super::{flows, graph, jobs, name, number, string};

const FIELDS: &str = "id,project,name,workflow_version,pool,dataset,coverage,time,enabled,last_checked,last_due,last_run,reason";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(
        json!({"id":r.get::<_,i64>(0)?,"project":r.get::<_,i64>(1)?,"name":r.get::<_,String>(2)?,
        "workflow_version":r.get::<_,i64>(3)?,"pool":r.get::<_,i64>(4)?,"dataset":r.get::<_,i64>(5)?,
        "coverage":r.get::<_,String>(6)?,"time":r.get::<_,String>(7)?,"enabled":r.get::<_,bool>(8)?,
        "last_checked":r.get::<_,Option<String>>(9)?,"last_due":r.get::<_,Option<String>>(10)?,
        "last_run":r.get::<_,Option<i64>>(11)?,"reason":r.get::<_,Option<String>>(12)?}),
    )
}

fn get(db: &Connection, id: i64) -> Result<Value> {
    db.query_row(
        &format!("SELECT {FIELDS} FROM lab_schedules WHERE id=?"),
        [id],
        row,
    )
    .optional()?
    .context("调度任务不存在")
}

fn list(db: &Connection, a: &Value) -> Result<Value> {
    let mut st = db.prepare(&format!(
        "SELECT {FIELDS} FROM lab_schedules WHERE ?1 IS NULL OR project=?1 ORDER BY id DESC"
    ))?;
    let items = st
        .query_map([data::project_id(db, a["project"].as_i64())?], row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({"schedules":items}))
}

fn time(s: &str) -> Result<NaiveTime> {
    let t = NaiveTime::parse_from_str(s, "%H:%M").context("请使用上海时间 HH:MM")?;
    if t.format("%H:%M").to_string() != s {
        bail!("请使用上海时间 HH:MM");
    }
    Ok(t)
}

fn save(db: &mut Connection, a: &Value) -> Result<Value> {
    let published = flows::version(db, number(a, "workflow_version")?)?;
    let mut ctx = published["plan"]["context"].clone();
    let pool = a["pool"].as_i64().unwrap_or(number(&ctx, "pool")?);
    let dataset = number(&ctx, "dataset")?;
    let coverage = a["coverage"].as_str().unwrap_or("strict");
    if !matches!(coverage, "strict" | "partial") {
        bail!("请选择严格覆盖或仅计算完整样本");
    }
    ctx["pool"] = json!(pool);
    ctx["coverage"] = json!(coverage);
    data::describe(db, &ctx)?;
    let project = number(&published, "project")?;
    if a["project"].as_i64().is_some_and(|p| p != project) {
        bail!("定时任务和工作流应属于同一项目");
    }
    let clock = a["time"].as_str().unwrap_or("16:30");
    time(clock)?;
    let enabled = a["enabled"].as_bool().unwrap_or(true);
    let n = name(a)?;
    let id = if let Some(id) = a["id"].as_i64() {
        if get(db, id)?["project"] != project {
            bail!("该调度任务属于另一个项目");
        }
        db.execute("UPDATE lab_schedules SET name=?,workflow_version=?,pool=?,dataset=?,coverage=?,time=?,enabled=? WHERE id=?",
            params![n,number(&published,"id")?,pool,dataset,coverage,clock,enabled,id])?;
        id
    } else {
        db.execute("INSERT INTO lab_schedules(project,name,workflow_version,pool,dataset,coverage,time,enabled) VALUES(?,?,?,?,?,?,?,?)",
            params![project,n,number(&published,"id")?,pool,dataset,coverage,clock,enabled])?;
        db.last_insert_rowid()
    };
    get(db, id)
}

fn local(s: Option<&str>) -> Result<NaiveDateTime> {
    let zone = FixedOffset::east_opt(8 * 3600).unwrap();
    let Some(s) = s else {
        return Ok(Utc::now().with_timezone(&zone).naive_local());
    };
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Ok(t.with_timezone(&zone).naive_local());
    }
    [
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%d %H:%M:%S",
    ]
    .iter()
    .find_map(|fmt| NaiveDateTime::parse_from_str(s, fmt).ok())
    .context("请填写上海时间，例如 2026-11-21T09:00")
}

fn evaluate(db: &mut Connection, dir: &Path, a: &Value, tick: bool) -> Result<Value> {
    let id = number(a, "id")?;
    let s = get(db, id)?;
    if a["project"].as_i64().is_some_and(|p| s["project"] != p) {
        bail!("调度任务属于另一个研究项目");
    }
    let f = flows::version(db, number(&s, "workflow_version")?)?;
    let mut plan = f["plan"].clone();
    let ctx = &mut plan["context"];
    ctx["pool"] = s["pool"].clone();
    ctx["coverage"] = s["coverage"].clone();
    let desc = data::describe(db, ctx)?;
    let moment = local(a["at"].as_str())?;
    let scheduled = time(string(&s, "time")?)?;
    let mut due = None;
    let mut next = None;
    for v in desc["days"].as_array().context("数据集缺少交易日历")? {
        let d = NaiveDate::parse_from_str(v.as_str().context("交易日格式无效")?, "%Y-%m-%d")?;
        if d.and_time(scheduled) <= moment {
            due = Some(d);
        } else {
            next = Some(d);
            break;
        }
    }
    let checked = moment.format("%Y-%m-%dT%H:%M:%S").to_string();
    let mut result = json!({"id":null,"schedule":id,"at":checked,"due":due,"next":next,"time":s["time"],
        "workflow_version":s["workflow_version"],"pool":s["pool"],"dataset":s["dataset"],"coverage":s["coverage"],
        "deduplicated":false,"timezone":"Asia/Shanghai"});
    if !tick {
        return Ok(result);
    }
    let mut reason = "尚无到期交易日";
    if s["enabled"] != true {
        reason = "调度已暂停";
    } else if let Some(date) = due {
        let origin = a["origin"].as_str().unwrap_or("schedule");
        if !matches!(origin, "manual" | "schedule") {
            bail!("正式任务仅支持手动或调度触发");
        }
        ctx["start"] = json!(date);
        ctx["end"] = json!(date);
        let ready = graph::ready(db, &plan)?;
        let business = format!(
            "{}:{}:{}:{}:{}",
            s["workflow_version"],
            s["dataset"],
            s["pool"],
            string(&s, "coverage")?,
            date
        );
        // A newly published data/workflow revision may supersede an older formal attempt for the same due day.
        let previous = if s["last_due"] == date.to_string() {
            s["last_run"].as_i64()
        } else {
            None
        };
        let out = jobs::enqueue(
            db,
            dir,
            ready,
            jobs::Trigger {
                origin: origin.into(),
                project: s["project"].as_i64(),
                parent: previous,
                version: s["workflow_version"].as_i64(),
                attempt: 1,
                business: Some(business),
                schedule: Some((id, string(&s, "time")?.to_owned())),
                ..Default::default()
            },
        )?;
        result["id"] = out["id"].clone();
        result["deduplicated"] = out["deduplicated"].clone();
        reason = if out["deduplicated"] == true {
            "已共享同一到期交易日的正式运行"
        } else if origin == "manual" {
            "手动执行到期任务"
        } else if date < moment.date() {
            "恢复后补最近到期交易日"
        } else {
            "交易日到点执行"
        };
    }
    // A late callback cannot replace the history of a newer clock tick or a newly edited binding.
    db.execute(
        "UPDATE lab_schedules SET last_checked=?1,last_due=CASE WHEN ?3 IS NULL THEN last_due ELSE ?2 END,
        last_run=coalesce(?3,last_run),reason=?4 WHERE id=?5
        AND workflow_version=?6 AND dataset=?7 AND pool=?8 AND coverage=?9 AND time=?10
        AND (last_checked IS NULL OR last_checked<=?1)",
        params![
            checked,
            due.map(|d| d.to_string()),
            result["id"].as_i64(),
            reason,
            id,
            s["workflow_version"].as_i64(),
            s["dataset"].as_i64(),
            s["pool"].as_i64(),
            s["coverage"].as_str(),
            s["time"].as_str()
        ],
    )?;
    result["reason"] = json!(reason);
    Ok(result)
}

pub(super) fn call(db: &mut Connection, dir: &Path, op: &str, a: &Value) -> Result<Value> {
    match op {
        "schedule.list" => list(db, a),
        "schedule.save" => save(db, a),
        "schedule.preview" | "schedule.tick" => evaluate(db, dir, a, op == "schedule.tick"),
        _ => bail!("未知的调度操作"),
    }
}
