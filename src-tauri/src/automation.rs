//! 定时任务与盘前股票精选推荐调度引擎。
//!
//! 负责内置任务初始化（盘前股票精选推荐、早盘竞价扫描、盘后复盘预选、盘后 K 线预热）、
//! 自定义任务增删改查、手动/定时执行（对接 `AgentRuntime` 与 `SkillService`）、运行历史落库
//! 与 30 秒级周期检查（支持关机/未启动后的同日窗口补跑）。

use crate::ai::{AgentRuntime, HarnessReply, LlmConfig};
use crate::ipc::EventBus;
use crate::model::shanghai;
use crate::skills::SkillService;
use crate::storage::{MarketDb, WorkbenchDb};
use crate::trade::WatchlistService;
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Datelike, FixedOffset, Timelike, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

const DEFAULT_CATCHUP_MINS: i64 = 180;
static SCHEDULER_TICK_RUNNING: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduledTaskRecord {
    pub id: String,
    pub name: String,
    pub description: String,
    pub task_kind: String,
    pub enabled: bool,
    pub run_time: String,
    pub weekdays_only: bool,
    pub pool_scope: String,
    pub skill_id: Option<String>,
    pub prompt: String,
    pub is_builtin: bool,
    pub last_run_at: Option<String>,
    pub last_status: Option<String>,
    pub last_hit_count: Option<usize>,
    pub last_thread_id: Option<String>,
    pub last_summary: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduledTaskRunRecord {
    pub id: String,
    pub task_id: String,
    pub task_name: String,
    pub task_kind: String,
    pub status: String,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub duration_ms: Option<i64>,
    pub model_used: String,
    pub hit_count: usize,
    pub thread_id: Option<String>,
    pub summary: String,
    pub hits: Vec<Value>,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoundSkillSchedule {
    pub skill_id: String,
    pub skill_name: String,
    pub enabled: bool,
    pub run_time: String,
    pub last_run_at: Option<String>,
    pub last_hit_count: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutomationOverview {
    pub tasks: Vec<ScheduledTaskRecord>,
    pub runs: Vec<ScheduledTaskRunRecord>,
    pub skill_schedules: Vec<BoundSkillSchedule>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduledTaskUpsert {
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub task_kind: String,
    pub enabled: bool,
    pub run_time: String,
    #[serde(default = "default_true")]
    pub weekdays_only: bool,
    #[serde(default = "default_pool_scope")]
    pub pool_scope: String,
    pub skill_id: Option<String>,
    #[serde(default)]
    pub prompt: String,
}

fn default_true() -> bool {
    true
}

fn default_pool_scope() -> String {
    "active".to_string()
}

struct BuiltinTaskSeed {
    id: &'static str,
    name: &'static str,
    description: &'static str,
    task_kind: &'static str,
    enabled: bool,
    run_time: &'static str,
    weekdays_only: bool,
    pool_scope: &'static str,
    skill_id: Option<&'static str>,
    prompt: &'static str,
}

const BUILTIN_TASKS: &[BuiltinTaskSeed] = &[
    BuiltinTaskSeed {
        id: "task_premarket_recommend",
        name: "盘前股票精选推荐",
        description: "交易日开盘前基于活跃观察池与自选股最新 90 日量价形态（放量突破/均线多头启动），生成 3-5 只核心重点关注标的、观察买点与风控止损建议。",
        task_kind: "premarket_recommend",
        enabled: true,
        run_time: "08:45",
        weekdays_only: true,
        pool_scope: "active",
        skill_id: Some("af/volume-breakout"),
        prompt: "执行今日盘前股票精选推荐：请结合最近交易日自选池与活跃观察池量价形态（放量突破、均线多头启动等），精选出今日最值得重点关注的 3-5 只 A 股核心标的。对每只推荐标的给出：核心推荐理由、关键观察买点区间、参考止损位与止盈目标，以及早盘防追高风控提示。",
    },
    BuiltinTaskSeed {
        id: "task_auction_scan",
        name: "早盘竞价与多头启动扫描",
        description: "9:25 集合竞价后扫描观察池均线多头启动与资金异动标的，辅助开盘第一时间跟踪。",
        task_kind: "harness_prompt",
        enabled: false,
        run_time: "09:26",
        weekdays_only: true,
        pool_scope: "active",
        skill_id: Some("af/ma-bullish-start"),
        prompt: "早盘集合竞价已结束，请对当前自选池与活跃观察池执行均线多头启动扫描，甄别量比放大与承接良好的强势候选股，按强弱排序并给出日内跟踪要点与失效止损位。",
    },
    BuiltinTaskSeed {
        id: "task_discipline_audit",
        name: "尾盘持仓与观察池纪律巡检",
        description: "收盘前 15 分钟按「均线顺势禁止弱势抄底」等市场纪律 Skill 巡检持仓与自选池，排查跌破生命线的违规信号。",
        task_kind: "skill_eval",
        enabled: true,
        run_time: "14:45",
        weekdays_only: true,
        pool_scope: "active",
        skill_id: Some("af/discipline-ma20-trend"),
        prompt: "",
    },
    BuiltinTaskSeed {
        id: "task_post_limitup_review",
        name: "盘后主线复盘与次日低吸预选",
        description: "15:00 收盘后自动梳理解盘主线与强势股缩量回踩低吸候选，沉淀次日盘前底稿。",
        task_kind: "whole_market_screen",
        enabled: true,
        run_time: "15:15",
        weekdays_only: true,
        pool_scope: "market",
        skill_id: Some("af/quiet-pullback"),
        prompt: "执行盘后主线复盘与次日标的预选：结合全市场筛选与缩量回踩低吸策略，总结今日强弱主线与赚钱效应，挑选次日值得跟踪的低吸候选与延续强趋势标的，并给出对应观察区间与风控位。",
    },
    BuiltinTaskSeed {
        id: "task_post_kline_sync",
        name: "盘后活跃池增量行情同步",
        description: "收盘后对自选、持仓及活跃观察池增量同步当日最新 K 线与盘口快照；仅对新增或历史不足的标的自动补全 90 日基础线，避免重复全量拉取。",
        task_kind: "market_sync",
        enabled: true,
        run_time: "16:10",
        weekdays_only: true,
        pool_scope: "active",
        skill_id: None,
        prompt: "",
    },
];

/// Validate and normalize `HH:MM` 24-hour clock format.
pub fn normalize_run_time(raw: &str) -> Result<(u32, u32, String)> {
    let parts: Vec<&str> = raw.trim().split(':').collect();
    ensure!(parts.len() == 2, "执行时间格式需为 HH:MM");
    let h: u32 = parts[0].parse().context("无效小时")?;
    let m: u32 = parts[1].parse().context("无效分钟")?;
    ensure!(h < 24 && m < 60, "执行时间须为合法 24 小时制");
    Ok((h, m, format!("{h:02}:{m:02}")))
}

fn normalize_task_kind(kind: &str) -> Result<&'static str> {
    match kind.trim() {
        "premarket_recommend" => Ok("premarket_recommend"),
        "harness_prompt" => Ok("harness_prompt"),
        "skill_eval" => Ok("skill_eval"),
        "whole_market_screen" => Ok("whole_market_screen"),
        "market_sync" => Ok("market_sync"),
        other => anyhow::bail!("不支持的任务类型: {other}"),
    }
}

fn normalize_pool_scope(scope: &str) -> &'static str {
    match scope.trim() {
        "core" => "core",
        "market" => "market",
        _ => "active",
    }
}

/// Seed built-in scheduled tasks once (or when `force` or builtin schema version bumps).
pub fn seed_default_tasks(wb: &WorkbenchDb, force: bool) -> Result<()> {
    let seeded_ver = wb
        .get_setting("automation_builtins_version")?
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    if seeded_ver >= 3 && !force {
        return Ok(());
    }
    let now = Utc::now().to_rfc3339();
    for seed in BUILTIN_TASKS {
        wb.conn.execute(
            "INSERT OR IGNORE INTO scheduled_tasks (
                id, name, description, task_kind, enabled, run_time,
                weekdays_only, pool_scope, skill_id, prompt, is_builtin,
                created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 1, ?11, ?11)",
            params![
                seed.id,
                seed.name,
                seed.description,
                seed.task_kind,
                i64::from(seed.enabled),
                seed.run_time,
                i64::from(seed.weekdays_only),
                seed.pool_scope,
                seed.skill_id,
                seed.prompt,
                now,
            ],
        )?;
        if seed.id == "task_post_kline_sync" {
            let _ = wb.conn.execute(
                "UPDATE scheduled_tasks SET name = ?1, description = ?2 WHERE id = ?3 AND is_builtin = 1",
                params![seed.name, seed.description, seed.id],
            );
        }
    }
    wb.set_setting("automation_builtins_seeded", &json!(true))?;
    wb.set_setting("automation_builtins_version", &json!(3))?;
    Ok(())
}

fn map_task_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ScheduledTaskRecord> {
    Ok(ScheduledTaskRecord {
        id: r.get(0)?,
        name: r.get(1)?,
        description: r.get(2)?,
        task_kind: r.get(3)?,
        enabled: r.get::<_, i64>(4)? != 0,
        run_time: r.get(5)?,
        weekdays_only: r.get::<_, i64>(6)? != 0,
        pool_scope: r.get(7)?,
        skill_id: r.get(8)?,
        prompt: r.get(9)?,
        is_builtin: r.get::<_, i64>(10)? != 0,
        last_run_at: r.get(11)?,
        last_status: r.get(12)?,
        last_hit_count: r.get::<_, Option<i64>>(13)?.map(|n| n.max(0) as usize),
        last_thread_id: r.get(14)?,
        last_summary: r.get(15)?,
        created_at: r.get(16)?,
        updated_at: r.get(17)?,
    })
}

fn load_task_by_id(conn: &Connection, task_id: &str) -> Result<ScheduledTaskRecord> {
    conn.query_row(
        "SELECT id, name, description, task_kind, enabled, run_time,
                weekdays_only, pool_scope, skill_id, prompt, is_builtin,
                last_run_at, last_status, last_hit_count, last_thread_id, last_summary,
                created_at, updated_at
         FROM scheduled_tasks WHERE id = ?1",
        params![task_id],
        map_task_row,
    )
    .optional()?
    .with_context(|| format!("未找到定时任务 `{task_id}`"))
}

pub fn list_overview(wb: &WorkbenchDb, run_limit: usize) -> Result<AutomationOverview> {
    let _ = SkillService::new(&wb.conn).seed_builtins();
    seed_default_tasks(wb, false)?;

    let mut stmt = wb.conn.prepare(
        "SELECT id, name, description, task_kind, enabled, run_time,
                weekdays_only, pool_scope, skill_id, prompt, is_builtin,
                last_run_at, last_status, last_hit_count, last_thread_id, last_summary,
                created_at, updated_at
         FROM scheduled_tasks
         ORDER BY run_time ASC, is_builtin DESC, created_at ASC",
    )?;
    let tasks: Vec<ScheduledTaskRecord> = stmt
        .query_map([], map_task_row)?
        .filter_map(Result::ok)
        .collect();

    let mut rstmt = wb.conn.prepare(
        "SELECT id, task_id, task_name, task_kind, status, started_at, finished_at,
                duration_ms, model_used, hit_count, thread_id, summary, hits_json, error_message
         FROM scheduled_task_runs
         ORDER BY started_at DESC
         LIMIT ?1",
    )?;
    let runs: Vec<ScheduledTaskRunRecord> = rstmt
        .query_map(params![run_limit.max(1) as i64], |r| {
            let hits_raw: String = r.get(12)?;
            let hits: Vec<Value> = serde_json::from_str(&hits_raw).unwrap_or_default();
            Ok(ScheduledTaskRunRecord {
                id: r.get(0)?,
                task_id: r.get(1)?,
                task_name: r.get(2)?,
                task_kind: r.get(3)?,
                status: r.get(4)?,
                started_at: r.get(5)?,
                finished_at: r.get(6)?,
                duration_ms: r.get(7)?,
                model_used: r.get(8)?,
                hit_count: r.get::<_, i64>(9)?.max(0) as usize,
                thread_id: r.get(10)?,
                summary: r.get(11)?,
                hits,
                error_message: r.get(13)?,
            })
        })?
        .filter_map(Result::ok)
        .collect();

    let mut sstmt = wb.conn.prepare(
        "SELECT ss.skill_id, COALESCE(sk.name, ss.skill_id), ss.enabled, ss.run_time,
                ss.last_run_at, ss.last_hit_count
         FROM skill_schedules ss
         LEFT JOIN skills sk ON sk.id = ss.skill_id
         ORDER BY ss.run_time ASC, ss.skill_id ASC",
    )?;
    let skill_schedules: Vec<BoundSkillSchedule> = sstmt
        .query_map([], |r| {
            Ok(BoundSkillSchedule {
                skill_id: r.get(0)?,
                skill_name: r.get(1)?,
                enabled: r.get::<_, i64>(2)? != 0,
                run_time: r.get(3)?,
                last_run_at: r.get(4)?,
                last_hit_count: r.get::<_, Option<i64>>(5)?.map(|n| n.max(0) as usize),
            })
        })?
        .filter_map(Result::ok)
        .collect();

    Ok(AutomationOverview {
        tasks,
        runs,
        skill_schedules,
    })
}

pub fn upsert_task(wb: &WorkbenchDb, input: ScheduledTaskUpsert) -> Result<ScheduledTaskRecord> {
    seed_default_tasks(wb, false)?;
    let name = input.name.trim();
    ensure!(!name.is_empty(), "任务名称不能为空");
    let kind = normalize_task_kind(&input.task_kind)?;
    let (_, _, run_time) = normalize_run_time(&input.run_time)?;
    let scope = normalize_pool_scope(&input.pool_scope);
    let skill_id = input
        .skill_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    if kind == "skill_eval" {
        ensure!(skill_id.is_some(), "策略评估任务必须指定关联 Skill");
    }

    let now = Utc::now().to_rfc3339();
    let task_id = input
        .id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("task_{}", Utc::now().timestamp_micros()));

    let existing = load_task_by_id(&wb.conn, &task_id).ok();
    if let Some(prev) = existing {
        wb.conn.execute(
            "UPDATE scheduled_tasks
             SET name = ?1, description = ?2, task_kind = ?3, enabled = ?4,
                 run_time = ?5, weekdays_only = ?6, pool_scope = ?7,
                 skill_id = ?8, prompt = ?9, updated_at = ?10
             WHERE id = ?11",
            params![
                name,
                input.description.trim(),
                kind,
                i64::from(input.enabled),
                run_time,
                i64::from(input.weekdays_only),
                scope,
                skill_id,
                input.prompt.trim(),
                now,
                prev.id,
            ],
        )?;
    } else {
        wb.conn.execute(
            "INSERT INTO scheduled_tasks (
                id, name, description, task_kind, enabled, run_time,
                weekdays_only, pool_scope, skill_id, prompt, is_builtin,
                created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 0, ?11, ?11)",
            params![
                task_id,
                name,
                input.description.trim(),
                kind,
                i64::from(input.enabled),
                run_time,
                i64::from(input.weekdays_only),
                scope,
                skill_id,
                input.prompt.trim(),
                now,
            ],
        )?;
    }
    load_task_by_id(&wb.conn, &task_id)
}

pub fn toggle_task(wb: &WorkbenchDb, task_id: &str, enabled: bool) -> Result<ScheduledTaskRecord> {
    let now = Utc::now().to_rfc3339();
    let affected = wb.conn.execute(
        "UPDATE scheduled_tasks SET enabled = ?1, updated_at = ?2 WHERE id = ?3",
        params![i64::from(enabled), now, task_id],
    )?;
    ensure!(affected > 0, "未找到定时任务 `{task_id}`");
    load_task_by_id(&wb.conn, task_id)
}

pub fn delete_task(wb: &WorkbenchDb, task_id: &str) -> Result<()> {
    let affected = wb.conn.execute(
        "DELETE FROM scheduled_tasks WHERE id = ?1",
        params![task_id],
    )?;
    ensure!(affected > 0, "未找到定时任务 `{task_id}`");
    Ok(())
}

/// Pure Shanghai-time due matcher (supports catch-up after `run_time`).
pub fn is_task_due_at(
    run_time: &str,
    weekdays_only: bool,
    last_run_at: Option<&str>,
    now_shanghai: DateTime<FixedOffset>,
    catchup_window_mins: i64,
) -> bool {
    let Ok((h, m, _)) = normalize_run_time(run_time) else {
        return false;
    };
    if weekdays_only {
        let wd = now_shanghai.weekday().number_from_monday();
        if wd > 5 {
            return false;
        }
    }
    let target_mins = i64::from(h * 60 + m);
    let now_mins = i64::from(now_shanghai.hour() * 60 + now_shanghai.minute());
    let delta = now_mins - target_mins;
    if delta < 0 || delta > catchup_window_mins.max(0) {
        return false;
    }

    if let Some(last_raw) = last_run_at
        && let Ok(parsed) = DateTime::parse_from_rfc3339(last_raw)
    {
        let last_sh = parsed.with_timezone(&shanghai());
        let last_mins = i64::from(last_sh.hour() * 60 + last_sh.minute());
        if last_sh.date_naive() == now_shanghai.date_naive() && last_mins >= target_mins {
            return false;
        }
    }
    true
}

fn load_llm_config_for_scheduler(wb: &WorkbenchDb) -> LlmConfig {
    wb.get_setting("llm_gateway_config")
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value::<LlmConfig>(v).ok())
        .unwrap_or_default()
        .with_key_status()
}

fn collect_core_watchlist_symbols(wb: &WorkbenchDb) -> Vec<String> {
    let svc = WatchlistService::new(&wb.conn);
    let Ok(wls) = svc.list_watchlists() else {
        return Vec::new();
    };
    let Some(first) = wls.first() else {
        return Vec::new();
    };
    svc.get_items(first.id)
        .map(|items| items.into_iter().map(|i| i.symbol).collect())
        .unwrap_or_default()
}

fn extract_hits_from_reply(reply: &HarnessReply) -> Vec<Value> {
    let mut hits = Vec::new();
    for art in &reply.artifacts {
        if let Some(arr) = art.payload.get("hits").and_then(Value::as_array) {
            for item in arr.iter().take(12) {
                hits.push(item.clone());
            }
            if !hits.is_empty() {
                break;
            }
        }
    }
    hits
}

fn ensure_automation_thread_title(wb: &WorkbenchDb, thread_id: &str, task_name: &str) {
    let now = Utc::now().to_rfc3339();
    let title = format!("定时 · {task_name}");
    let _ = wb.conn.execute(
        "INSERT INTO harness_threads (id, title, pool_scope, created_at, updated_at)
         VALUES (?1, ?2, 'market', ?3, ?3)
         ON CONFLICT(id) DO UPDATE SET title = excluded.title, updated_at = excluded.updated_at",
        params![thread_id, title, now],
    );
}

struct TaskExecutionOutput {
    model_used: String,
    hit_count: usize,
    thread_id: Option<String>,
    summary: String,
    hits: Vec<Value>,
}

fn execute_task_inner(
    dir: &Path,
    wb: &WorkbenchDb,
    mkt: &MarketDb,
    task: &ScheduledTaskRecord,
) -> Result<TaskExecutionOutput> {
    let core_syms = collect_core_watchlist_symbols(wb);

    if task.task_kind != "market_sync" && !cfg!(test) {
        let _ = crate::storage::sync_active_pool_incremental(&wb.conn, &mkt.conn, 90);
        if !core_syms.is_empty() {
            let _ = crate::storage::refresh_live_quotes_batch(&mkt.conn, &core_syms);
        }
    }

    match task.task_kind.as_str() {
        "market_sync" => {
            let report = crate::storage::sync_active_pool_incremental(&wb.conn, &mkt.conn, 90);
            let summary = format!(
                "已完成活跃观察池增量同步（股票池 {} 只：今日盘后/最新日线增量刷新 {} 只，缺口补全 90 日历史 {} 只）。",
                report.pool_size, report.incremental_updated, report.full_backfilled
            );
            Ok(TaskExecutionOutput {
                model_used: "local-market-sync".to_string(),
                hit_count: report.incremental_updated + report.full_backfilled,
                thread_id: None,
                summary,
                hits: Vec::new(),
            })
        }
        "skill_eval" => {
            let sid = task.skill_id.as_deref().context("缺少绑定 Skill ID")?;
            let filter_syms = if task.pool_scope == "core" && !core_syms.is_empty() {
                Some(core_syms.as_slice())
            } else {
                None
            };
            let eval =
                SkillService::new(&wb.conn).run_skill(&mkt.conn, sid, None, None, filter_syms)?;
            let hits: Vec<Value> = eval
                .hits
                .iter()
                .take(15)
                .filter_map(|h| serde_json::to_value(h).ok())
                .collect();
            let top_names: Vec<String> = eval
                .hits
                .iter()
                .take(6)
                .map(|h| format!("{}({}) {:.2}%", h.name, h.symbol, h.pct_chg))
                .collect();
            let summary = if top_names.is_empty() {
                format!(
                    "策略 `{}` 在基准日 {} 评估完成（扫描 {} 只标的，暂无触发命中）。",
                    sid, eval.target_date, eval.evaluated_count
                )
            } else {
                format!(
                    "策略 `{}` 在基准日 {} 共扫描 {} 只标的，命中 {} 只：{}",
                    sid,
                    eval.target_date,
                    eval.evaluated_count,
                    eval.hits.len(),
                    top_names.join("、")
                )
            };
            Ok(TaskExecutionOutput {
                model_used: format!("skill-dsl:{sid}"),
                hit_count: eval.hits.len(),
                thread_id: None,
                summary,
                hits,
            })
        }
        "premarket_recommend" | "harness_prompt" | "whole_market_screen" => {
            let thread_id = format!("thr_auto_{}", task.id);
            ensure_automation_thread_title(wb, &thread_id, &task.name);

            let today_sh = Utc::now().with_timezone(&shanghai()).format("%Y-%m-%d");
            let base_prompt = if task.prompt.trim().is_empty() {
                format!(
                    "请执行「{}」，输出清晰可追踪的推荐标的、理由及风控边界。",
                    task.name
                )
            } else {
                task.prompt.clone()
            };
            let full_prompt = format!("[定时任务 · {today_sh} · {}]\n{}", task.name, base_prompt);

            let pool_arg = if task.pool_scope == "core" && !core_syms.is_empty() {
                Some(core_syms.as_slice())
            } else {
                None
            };
            let whole_market = (task.task_kind == "whole_market_screen"
                || task.pool_scope == "market")
                && !cfg!(test);
            let cfg = load_llm_config_for_scheduler(wb);
            let mut rt = AgentRuntime::new(&wb.conn, &mkt.conn, dir, cfg);
            let (reply, fallback_note) = if whole_market {
                match rt.run_harness(
                    &thread_id,
                    &full_prompt,
                    task.skill_id.as_deref(),
                    pool_arg,
                    true,
                    None,
                ) {
                    Ok(r) => (r, None),
                    Err(wm_err) => {
                        let fallback_reply = rt.run_harness(
                            &thread_id,
                            &full_prompt,
                            task.skill_id.as_deref(),
                            pool_arg,
                            false,
                            None,
                        )?;
                        (
                            fallback_reply,
                            Some(format!(
                                "\n\n> 注：全市场实时源暂未连通（{wm_err}），已自动切换使用本地活跃观察池完成分析。"
                            )),
                        )
                    }
                }
            } else {
                let r = rt.run_harness(
                    &thread_id,
                    &full_prompt,
                    task.skill_id.as_deref(),
                    pool_arg,
                    false,
                    None,
                )?;
                (r, None)
            };
            let hits = extract_hits_from_reply(&reply);
            let summary = match fallback_note {
                Some(note) => format!("{}{note}", reply.summary),
                None => reply.summary,
            };
            Ok(TaskExecutionOutput {
                model_used: reply.model_used,
                hit_count: hits.len(),
                thread_id: Some(reply.thread_id),
                summary,
                hits,
            })
        }
        other => anyhow::bail!("未知任务类型: {other}"),
    }
}

/// Execute a scheduled task immediately (used both by UI "立即执行" and background cron tick).
pub fn execute_task_now(
    dir: &Path,
    bus: Option<&EventBus>,
    task_id: &str,
) -> Result<ScheduledTaskRunRecord> {
    let wb = WorkbenchDb::open(dir)?;
    let mkt = MarketDb::open(dir)?;
    let _ = SkillService::new(&wb.conn).seed_builtins();
    seed_default_tasks(&wb, false)?;

    let task = load_task_by_id(&wb.conn, task_id)?;
    let run_id = format!("run_{}", Utc::now().timestamp_micros());
    let started_at = Utc::now().to_rfc3339();
    let timer = Instant::now();

    let exec_res = execute_task_inner(dir, &wb, &mkt, &task);
    let finished_at = Utc::now().to_rfc3339();
    let duration_ms = timer.elapsed().as_millis() as i64;

    let record = match exec_res {
        Ok(out) => ScheduledTaskRunRecord {
            id: run_id,
            task_id: task.id.clone(),
            task_name: task.name.clone(),
            task_kind: task.task_kind.clone(),
            status: "success".to_string(),
            started_at,
            finished_at: Some(finished_at.clone()),
            duration_ms: Some(duration_ms),
            model_used: out.model_used,
            hit_count: out.hit_count,
            thread_id: out.thread_id,
            summary: out.summary,
            hits: out.hits,
            error_message: None,
        },
        Err(err) => {
            let err_msg = format!("{err:#}");
            ScheduledTaskRunRecord {
                id: run_id,
                task_id: task.id.clone(),
                task_name: task.name.clone(),
                task_kind: task.task_kind.clone(),
                status: "failed".to_string(),
                started_at,
                finished_at: Some(finished_at.clone()),
                duration_ms: Some(duration_ms),
                model_used: "error".to_string(),
                hit_count: 0,
                thread_id: None,
                summary: format!("任务执行失败: {err_msg}"),
                hits: Vec::new(),
                error_message: Some(err_msg),
            }
        }
    };

    let hits_json = serde_json::to_string(&record.hits).unwrap_or_else(|_| "[]".to_string());
    wb.conn.execute(
        "INSERT INTO scheduled_task_runs (
            id, task_id, task_name, task_kind, status, started_at, finished_at,
            duration_ms, model_used, hit_count, thread_id, summary, hits_json, error_message
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            record.id,
            record.task_id,
            record.task_name,
            record.task_kind,
            record.status,
            record.started_at,
            record.finished_at,
            record.duration_ms,
            record.model_used,
            record.hit_count as i64,
            record.thread_id,
            record.summary,
            hits_json,
            record.error_message,
        ],
    )?;

    wb.conn.execute(
        "UPDATE scheduled_tasks
         SET last_run_at = ?1,
             last_status = ?2,
             last_hit_count = ?3,
             last_thread_id = COALESCE(?4, last_thread_id),
             last_summary = ?5,
             updated_at = ?1
         WHERE id = ?6",
        params![
            finished_at,
            record.status,
            record.hit_count as i64,
            record.thread_id,
            record.summary,
            task.id,
        ],
    )?;

    if let Some(b) = bus {
        b.publish(
            "automation.task_done",
            json!({
                "task_id": record.task_id,
                "run_id": record.id,
                "task_name": record.task_name,
                "status": record.status,
                "hit_count": record.hit_count,
                "thread_id": record.thread_id,
            }),
        );
    }

    Ok(record)
}

/// Evaluate all enabled scheduled tasks and skill schedules at the current wall clock.
pub fn run_due_tasks_at(
    dir: &Path,
    bus: Option<&EventBus>,
    now_shanghai: DateTime<FixedOffset>,
) -> Result<Vec<ScheduledTaskRunRecord>> {
    if SCHEDULER_TICK_RUNNING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Ok(Vec::new());
    }
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            SCHEDULER_TICK_RUNNING.store(false, Ordering::SeqCst);
        }
    }
    let _guard = Guard;

    let overview = {
        let wb = WorkbenchDb::open(dir)?;
        list_overview(&wb, 10)?
    };

    let mut executed = Vec::new();
    for task in overview.tasks {
        if !task.enabled {
            continue;
        }
        if is_task_due_at(
            &task.run_time,
            task.weekdays_only,
            task.last_run_at.as_deref(),
            now_shanghai,
            DEFAULT_CATCHUP_MINS,
        ) && let Ok(run_rec) = execute_task_now(dir, bus, &task.id)
        {
            executed.push(run_rec);
        }
    }

    // Also evaluate skill-level schedules bound in Skills Market (`skill_schedules`)
    for sched in overview.skill_schedules {
        if !sched.enabled {
            continue;
        }
        if is_task_due_at(
            &sched.run_time,
            true,
            sched.last_run_at.as_deref(),
            now_shanghai,
            DEFAULT_CATCHUP_MINS,
        ) && let (Ok(wb), Ok(mkt)) = (WorkbenchDb::open(dir), MarketDb::open(dir))
            && let Ok(eval) =
                SkillService::new(&wb.conn).run_skill(&mkt.conn, &sched.skill_id, None, None, None)
            && let Some(b) = bus
        {
            b.publish(
                "automation.task_done",
                json!({
                    "task_id": format!("skill:{}", sched.skill_id),
                    "task_name": format!("技能定时: {}", sched.skill_name),
                    "status": "success",
                    "hit_count": eval.hits.len(),
                }),
            );
        }
    }

    Ok(executed)
}

pub fn run_due_tasks_tick(dir: &Path, bus: &EventBus) -> Result<Vec<ScheduledTaskRunRecord>> {
    let now_sh = Utc::now().with_timezone(&shanghai());
    run_due_tasks_at(dir, Some(bus), now_sh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use tempfile::tempdir;

    #[test]
    fn seeds_builtins_and_supports_crud() {
        let tmp = tempdir().unwrap();
        let wb = WorkbenchDb::open(tmp.path()).unwrap();
        let ov = list_overview(&wb, 20).unwrap();
        assert_eq!(ov.tasks.len(), 5);
        let pre = ov
            .tasks
            .iter()
            .find(|t| t.id == "task_premarket_recommend")
            .unwrap();
        assert!(pre.enabled);
        assert_eq!(pre.run_time, "08:45");

        let custom = upsert_task(
            &wb,
            ScheduledTaskUpsert {
                id: None,
                name: "午盘资金扫描".into(),
                description: "每日 13:05 扫一次".into(),
                task_kind: "harness_prompt".into(),
                enabled: true,
                run_time: "13:05".into(),
                weekdays_only: true,
                pool_scope: "core".into(),
                skill_id: Some("af/volume-breakout".into()),
                prompt: "扫描自选池异动".into(),
            },
        )
        .unwrap();
        assert_eq!(custom.run_time, "13:05");

        let toggled = toggle_task(&wb, &custom.id, false).unwrap();
        assert!(!toggled.enabled);

        delete_task(&wb, &custom.id).unwrap();
        let ov2 = list_overview(&wb, 20).unwrap();
        assert_eq!(ov2.tasks.len(), 5);
    }

    #[test]
    fn executes_premarket_task_offline_and_records_run() {
        let tmp = tempdir().unwrap();
        let (wb, mkt) = crate::storage::init_databases(tmp.path()).unwrap();
        crate::storage::seed_offline_market_data(&mkt.conn).unwrap();
        seed_default_tasks(&wb, false).unwrap();
        drop(wb);

        let rec = execute_task_now(tmp.path(), None, "task_premarket_recommend").unwrap();
        assert_eq!(rec.status, "success", "error={:?}", rec.error_message);
        assert!(rec.thread_id.as_deref() == Some("thr_auto_task_premarket_recommend"));
        assert!(!rec.summary.is_empty());

        let wb2 = WorkbenchDb::open(tmp.path()).unwrap();
        let ov = list_overview(&wb2, 20).unwrap();
        assert_eq!(ov.runs.len(), 1);
        assert_eq!(ov.runs[0].task_id, "task_premarket_recommend");
        let pre = ov
            .tasks
            .iter()
            .find(|t| t.id == "task_premarket_recommend")
            .unwrap();
        assert_eq!(pre.last_status.as_deref(), Some("success"));
    }

    #[test]
    fn due_matcher_respects_weekdays_catchup_and_single_daily_fire() {
        let sh = shanghai();
        // 2026-11-27 is Friday
        let fri_0844 = sh.with_ymd_and_hms(2026, 11, 27, 8, 44, 0).unwrap();
        assert!(!is_task_due_at("08:45", true, None, fri_0844, 180));

        let fri_0845 = sh.with_ymd_and_hms(2026, 11, 27, 8, 45, 0).unwrap();
        assert!(is_task_due_at("08:45", true, None, fri_0845, 180));

        // Catch-up 1h15m later at 10:00
        let fri_1000 = sh.with_ymd_and_hms(2026, 11, 27, 10, 0, 0).unwrap();
        assert!(is_task_due_at("08:45", true, None, fri_1000, 180));

        // Manual run BEFORE target time (08:10) should NOT block scheduled 08:45 run
        let manual_0810 = fri_0844
            .with_hour(8)
            .unwrap()
            .with_minute(10)
            .unwrap()
            .to_rfc3339();
        assert!(is_task_due_at(
            "08:45",
            true,
            Some(&manual_0810),
            fri_0845,
            180
        ));

        // Once executed at 08:46 today, must NOT fire again at 10:00
        let ran_0846 = sh
            .with_ymd_and_hms(2026, 11, 27, 8, 46, 0)
            .unwrap()
            .to_rfc3339();
        assert!(!is_task_due_at(
            "08:45",
            true,
            Some(&ran_0846),
            fri_1000,
            180
        ));

        // Saturday skipped when weekdays_only = true, allowed when false
        let sat_0845 = sh.with_ymd_and_hms(2026, 11, 28, 8, 45, 0).unwrap();
        assert!(!is_task_due_at("08:45", true, None, sat_0845, 180));
        assert!(is_task_due_at("08:45", false, None, sat_0845, 180));
    }
}
