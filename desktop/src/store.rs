use crate::{
    model::*,
    source::{self, Source},
};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::{
    env,
    fs::{self, File},
    path::{Path, PathBuf},
    time::Duration,
};

pub fn home() -> Result<PathBuf> {
    if let Some(p) = env::var_os("AF_DESKTOP_HOME") {
        return Ok(p.into());
    }
    Ok(
        PathBuf::from(env::var_os("HOME").context("无法定位用户目录")?)
            .join("Library/Application Support/AF Selector"),
    )
}

struct WorkerLock(File);
impl Drop for WorkerLock {
    fn drop(&mut self) {
        // Release immediately even when a concurrent fork briefly inherits the descriptor.
        let _ = self.0.unlock();
    }
}

pub struct Store {
    dir: PathBuf,
    db: Connection,
}
impl Store {
    pub fn open(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir)?;
        let db = Connection::open(dir.join("screening.sqlite"))?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.execute_batch("PRAGMA journal_mode=WAL;
            CREATE TABLE IF NOT EXISTS settings(id INTEGER PRIMARY KEY CHECK(id=1), config TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS status(id INTEGER PRIMARY KEY CHECK(id=1), msg TEXT NOT NULL, updated TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS calendar(source TEXT PRIMARY KEY, asof TEXT NOT NULL, days TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS bars(source TEXT, symbol TEXT, day TEXT, high REAL, close REAL, volume REAL, PRIMARY KEY(source,symbol,day));
            CREATE TABLE IF NOT EXISTS reviews(run_id INTEGER PRIMARY KEY, snapshot TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS runs(id INTEGER PRIMARY KEY, scope TEXT NOT NULL, day TEXT NOT NULL, report TEXT NOT NULL, UNIQUE(scope,day));")?;
        Ok(Self {
            dir: dir.into(),
            db,
        })
    }
    fn lock(&self) -> Result<WorkerLock> {
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.dir.join("worker.lock"))?;
        match file.try_lock() {
            Ok(()) => Ok(WorkerLock(file)),
            Err(std::fs::TryLockError::WouldBlock) => bail!("筛选任务正在执行"),
            Err(e) => Err(e.into()),
        }
    }
    pub fn config(&self) -> Result<Option<Config>> {
        let value: Option<String> = self
            .db
            .query_row("SELECT config FROM settings WHERE id=1", [], |r| r.get(0))
            .optional()?;
        value.map(|v| Ok(serde_json::from_str(&v)?)).transpose()
    }
    pub fn checked_config(&self, expected: Option<&Config>) -> Result<Option<Config>> {
        let saved = self.config()?;
        if let Some(expected) = expected {
            anyhow::ensure!(
                saved.as_ref() == Some(expected),
                "行情设置已更新。请刷新后核对服务地址和股票池，再执行操作。"
            );
        }
        Ok(saved)
    }
    pub fn save(&self, mut cfg: Config, key: &str) -> Result<()> {
        cfg.normalize()?;
        let _lock = self.lock()?;
        if !cfg.mcp_profile.is_empty() {
            crate::market_mcp::require_profile(&self.dir, &cfg.mcp_profile)?;
        }
        source::store_key(&cfg, key.trim())?;
        self.db.execute(
            "INSERT OR REPLACE INTO settings VALUES(1,?1)",
            [serde_json::to_string(&cfg)?],
        )?;
        self.status("设置已保存，等待筛选")?;
        Ok(())
    }
    fn status(&self, msg: &str) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO status VALUES(1,?1,?2)",
            params![msg, Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }
    pub fn view(&self) -> Result<Value> {
        let cfg = self.config()?;
        let status: Option<(String, String)> = self
            .db
            .query_row("SELECT msg,updated FROM status WHERE id=1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        let mut q = self
            .db
            .prepare("SELECT id,report FROM runs ORDER BY day DESC,id DESC LIMIT 90")?;
        let mut runs = Vec::<Value>::new();
        for row in q.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
            let (id, report) = row?;
            let mut report: Value = serde_json::from_str(&report)?;
            report["id"] = json!(id);
            runs.push(report);
        }
        Ok(
            json!({"configured":cfg.is_some(),"config":cfg.unwrap_or_default(),"status":status,"runs":runs,"mcpProfiles":crate::market_mcp::list(&self.dir)?}),
        )
    }
    pub fn review(&self, id: i64) -> Result<Value> {
        let snapshot: Option<String> = self
            .db
            .query_row("SELECT snapshot FROM reviews WHERE run_id=?1", [id], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(snapshot) = snapshot {
            return Ok(serde_json::from_str(&snapshot)?);
        }
        // Older reports kept the winning metrics but no immutable price window.
        let report: String =
            self.db
                .query_row("SELECT report FROM runs WHERE id=?1", [id], |r| r.get(0))?;
        let report: Value = serde_json::from_str(&report)?;
        Ok(json!({"metrics":report["picks"],"days":[],"prices":{},"legacy":true}))
    }
    pub fn tick(&mut self, now: DateTime<Utc>) -> Result<String> {
        self.tick_for(now, None)
    }
    pub fn tick_for(&mut self, now: DateTime<Utc>, expected: Option<&Config>) -> Result<String> {
        let _lock = self.lock()?;
        let Some(cfg) = self.checked_config(expected)? else {
            return Ok("请先设置行情源".into());
        };
        let result = self.run(&cfg, now);
        match &result {
            Ok(msg) => self.status(msg)?,
            Err(e) => self.status(&format!("{e:#}"))?,
        }
        result
    }
    fn run(&mut self, cfg: &Config, now: DateTime<Utc>) -> Result<String> {
        let local = now.with_timezone(&shanghai());
        let today = local.date_naive();
        // Recheck the calendar after the cutoff even if it was fetched before the open.
        let calendar_slot = format!("{today}/{}", local.time() >= cfg.time);
        let source = Source::new_at(cfg, &self.dir)?;
        let source_id = source.cache_id();
        let cached: Option<String> = self
            .db
            .query_row(
                "SELECT days FROM calendar WHERE source=?1 AND asof=?2",
                params![source_id, calendar_slot],
                |r| r.get(0),
            )
            .optional()?;
        let calendar = match cached {
            Some(s) => serde_json::from_str(&s)?,
            None => {
                let days = source.calendar(today)?;
                window(&days, now, cfg.time)?;
                // A public calendar is inferred from published index bars. A delayed close
                // must be fetched again when the next scheduler tick runs.
                let may_arrive = cfg.kind.is_public()
                    && local.time() >= cfg.time
                    && chrono::Datelike::weekday(&today).number_from_monday() <= 5
                    && days.binary_search(&today).is_err();
                if !may_arrive {
                    self.db.execute(
                        "INSERT OR REPLACE INTO calendar VALUES(?1,?2,?3)",
                        params![source_id, calendar_slot, serde_json::to_string(&days)?],
                    )?;
                }
                days
            }
        };
        let days = window(&calendar, now, cfg.time)?;
        let first = days[0];
        let day = days[LOOKBACK];
        let scope = if cfg.mcp_profile.is_empty() {
            cfg.scope()
        } else {
            serde_json::to_string(&(STRATEGY, &source_id, &cfg.symbols))?
        };
        if self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM runs WHERE scope=?1 AND day=?2)",
            params![scope, day.to_string()],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(format!("{day} 筛选已完成"));
        }
        let mut series = Series::new();
        // A corporate action can rebase the entire adjusted window overnight.
        if cfg.adjust == "none" {
            let mut q = self.db.prepare(
                "SELECT day,high,close,volume FROM bars
                 WHERE source=?1 AND symbol=?2 AND day BETWEEN ?3 AND ?4",
            )?;
            for symbol in &cfg.symbols {
                let rows = q.query_map(
                    params![source_id, symbol, first.to_string(), day.to_string()],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            Bar {
                                high: r.get(1)?,
                                close: r.get(2)?,
                                volume: r.get(3)?,
                            },
                        ))
                    },
                )?;
                for row in rows {
                    let (date, b) = row?;
                    series
                        .entry(symbol.clone())
                        .or_default()
                        .insert(date.parse()?, b);
                }
            }
        }
        let missing = days.iter().copied().find(|d| {
            cfg.symbols
                .iter()
                .any(|s| series.get(s).is_none_or(|rows| !rows.contains_key(d)))
        });
        let incoming = if let Some(start) = missing {
            source.bars(start, day)?
        } else {
            Default::default()
        };
        for (symbol, rows) in &incoming.series {
            series.entry(symbol.clone()).or_default().extend(rows);
        }
        let (harness_run, rows) = crate::lab::online_screen(
            &self.dir,
            cfg,
            &days,
            &series,
            &incoming.suspended,
            incoming.mcp_history_tool,
        )?;
        let metrics: Vec<_> = rows.iter().map(|(metric, _)| metric).collect();
        let picks: Vec<_> = rows
            .iter()
            .filter_map(|(metric, hit)| hit.then_some(metric))
            .collect();
        let mut prices = std::collections::BTreeMap::new();
        for stock in &metrics {
            let bars = &series[&stock.symbol];
            let points: Vec<_> = days
                .iter()
                .map(|date| [bars[date].close, bars[date].volume])
                .collect();
            prices.insert(&stock.symbol, points);
        }
        let snapshot = json!({"metrics":metrics,"prices":prices,"days":days});
        let mut report = json!({"harness_run":harness_run,"day":day,"at":now,"source":cfg.kind,"address":cfg.address,"adjust":cfg.adjust,"symbols":cfg.symbols,
            "suspended":incoming.suspended,"strategy":STRATEGY,"picks":picks});
        if !cfg.mcp_profile.is_empty() {
            report["mcp_profile"] = json!(cfg.mcp_profile);
        }
        if let Some(endpoint) = cfg.mcp_url() {
            report["endpoint"] = json!(endpoint);
        }
        if let Some(tool) = incoming.mcp_history_tool {
            report["history_tool"] = json!(tool);
        }
        let tx = self.db.transaction()?;
        {
            let mut ins = tx.prepare("INSERT OR REPLACE INTO bars VALUES(?1,?2,?3,?4,?5,?6)")?;
            for (sym, rows) in &incoming.series {
                for (date, b) in rows {
                    ins.execute(params![
                        source_id,
                        sym,
                        date.to_string(),
                        b.high,
                        b.close,
                        b.volume
                    ])?;
                }
            }
        }
        tx.execute(
            "INSERT INTO runs(scope,day,report) VALUES(?1,?2,?3)",
            params![scope, day.to_string(), report.to_string()],
        )?;
        tx.execute(
            "INSERT INTO reviews(run_id,snapshot) VALUES(?1,?2)",
            params![tx.last_insert_rowid(), snapshot.to_string()],
        )?;
        tx.commit()?;
        Ok(format!("{day} 筛选完成，入选 {} 只", picks.len()))
    }
}
