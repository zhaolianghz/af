//! Local research datasets, CSV import, pool versioning, and online study freeze.
pub mod data;
pub mod dsl;
pub mod legacy;
pub mod pattern;

pub(crate) use data::mcp_study::capture_mcp_study;

use anyhow::{Context, Result};
use rusqlite::Connection;
use serde_json::Value;
use std::{
    fs::{self, File},
    path::Path,
    time::Duration,
};

pub fn open(dir: &Path) -> Result<Connection> {
    fs::create_dir_all(dir)?;
    let db = Connection::open(dir.join("research.sqlite"))?;
    db.busy_timeout(Duration::from_secs(8))?;
    db.execute_batch("PRAGMA foreign_keys=ON;")?;
    let version = || db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0));
    if version()? < 1 {
        let guard = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join("research-init.lock"))?;
        guard.lock()?;
        if version()? == 0 {
            db.execute_batch("PRAGMA journal_mode=WAL;")?;
            data::init(&db)?;
            db.execute_batch(
                "CREATE TABLE IF NOT EXISTS lab_live_inputs(
                    digest TEXT PRIMARY KEY,
                    scope TEXT NOT NULL,
                    project INTEGER NOT NULL REFERENCES data_projects(id),
                    dataset INTEGER NOT NULL REFERENCES data_sets(id),
                    pool INTEGER NOT NULL REFERENCES data_pools(id)
                );
                CREATE INDEX IF NOT EXISTS lab_live_scope ON lab_live_inputs(scope, dataset);
                PRAGMA user_version=1;",
            )?;
        }
        guard.unlock()?;
    }
    Ok(db)
}

pub fn dispatch(dir: &Path, op: &str, args: &Value) -> Result<Value> {
    let mut db = open(dir)?;
    data::call(&mut db, dir, op, args)
}

/// Evaluates the online market tick deterministically after freezing incoming market bars.
pub(crate) fn online_screen(
    dir: &Path,
    cfg: &crate::model::Config,
    days: &[crate::model::Date],
    series: &crate::model::Series,
    suspended: &std::collections::BTreeSet<String>,
    tool: Option<&str>,
) -> Result<(i64, Vec<(crate::model::Pick, bool)>)> {
    let mut db = open(dir)?;
    let (project, ctx) = data::live::freeze(&mut db, cfg, days, series, suspended, tool)?;
    let target_day = days.last().context("缺少目标交易日")?;
    let rules = crate::model::BreakoutRules {
        n: crate::model::LOOKBACK,
        m: 5,
        k: 2.0,
    };
    let mut out = Vec::new();
    for sym in &cfg.symbols {
        if suspended.contains(sym) {
            continue;
        }
        let Some(sym_map) = series.get(sym) else {
            continue;
        };
        let Some(&today) = sym_map.get(target_day) else {
            continue;
        };
        let history: Vec<_> = days
            .iter()
            .take(days.len().saturating_sub(1))
            .filter_map(|d| sym_map.get(d).copied())
            .collect();
        if history.len() < rules.n {
            continue;
        }
        let pick = rules.evaluate(sym, &history, today);
        let hit = pick.qualifies_at(rules.k);
        out.push((pick, hit));
    }
    let dataset_id = ctx["dataset"].as_i64().unwrap_or(project);
    Ok((dataset_id, out))
}
