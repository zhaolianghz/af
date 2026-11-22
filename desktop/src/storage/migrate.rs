use anyhow::{Context, Result};
use rusqlite::Connection;
use std::path::Path;

pub fn check_and_migrate(dir: &Path) -> Result<()> {
    let legacy_db = dir.join("screening.sqlite");
    if !legacy_db.exists() {
        return Ok(());
    }

    let workbench_path = dir.join("workbench.sqlite");
    let market_path = dir.join("market.sqlite");

    let old_conn = Connection::open(&legacy_db)
        .with_context(|| format!("打开旧版 screening.sqlite 失败: {}", legacy_db.display()))?;

    // Check if migration has already been executed
    let wb_conn = Connection::open(&workbench_path)?;
    let settings_exists: bool = wb_conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='settings'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|c| c > 0)
        .unwrap_or(false);

    if !settings_exists {
        return Ok(());
    }

    let already_migrated: i64 = wb_conn
        .query_row("SELECT count(*) FROM settings", [], |r| r.get(0))
        .unwrap_or(0);

    if already_migrated > 0 {
        return Ok(());
    }

    // Migrate settings
    if let Ok(mut stmt) = old_conn.prepare("SELECT id, config FROM settings") {
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        for r in rows.flatten() {
            let _ = wb_conn.execute(
                "INSERT OR REPLACE INTO settings (id, config) VALUES (?1, ?2)",
                rusqlite::params![r.0, r.1],
            );
        }
    }

    // Migrate status
    if let Ok(mut stmt) = old_conn.prepare("SELECT id, msg, updated FROM status") {
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        for r in rows.flatten() {
            let _ = wb_conn.execute(
                "INSERT OR REPLACE INTO status (id, msg, updated) VALUES (?1, ?2, ?3)",
                rusqlite::params![r.0, r.1, r.2],
            );
        }
    }

    // Migrate reviews
    if let Ok(mut stmt) = old_conn.prepare("SELECT run_id, snapshot FROM reviews") {
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        for r in rows.flatten() {
            let _ = wb_conn.execute(
                "INSERT OR REPLACE INTO reviews (run_id, snapshot) VALUES (?1, ?2)",
                rusqlite::params![r.0, r.1],
            );
        }
    }

    // Migrate runs
    if let Ok(mut stmt) = old_conn.prepare("SELECT id, scope, day, report FROM runs") {
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        for r in rows.flatten() {
            let _ = wb_conn.execute(
                "INSERT OR REPLACE INTO runs (id, scope, day, report) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![r.0, r.1, r.2, r.3],
            );
        }
    }

    // Migrate calendar to market.sqlite
    let mkt_conn = Connection::open(&market_path)?;
    if let Ok(mut stmt) = old_conn.prepare("SELECT source, asof, days FROM calendar") {
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        for r in rows.flatten() {
            let _ = mkt_conn.execute(
                "INSERT OR REPLACE INTO market_calendars (source, asof, days) VALUES (?1, ?2, ?3)",
                rusqlite::params![r.0, r.1, r.2],
            );
        }
    }

    // Migrate bars to market.sqlite
    if let Ok(mut stmt) = old_conn.prepare("SELECT symbol, day, close, high, volume FROM bars") {
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, f64>(2)?,
                r.get::<_, f64>(3)?,
                r.get::<_, f64>(4)?,
            ))
        })?;
        for r in rows.flatten() {
            let _ = mkt_conn.execute(
                "INSERT OR REPLACE INTO bars_1d (symbol, day, open, high, low, close, volume, turnover)
                 VALUES (?1, ?2, ?3, ?4, ?3, ?3, ?5, 0.0)",
                rusqlite::params![r.0, r.1, r.2, r.3, r.4],
            );
        }
    }

    Ok(())
}
