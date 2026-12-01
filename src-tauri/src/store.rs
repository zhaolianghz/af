use crate::{
    model::*,
    source::{self, Source},
};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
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

#[derive(Serialize, Deserialize)]
struct SavedSource {
    id: i64,
    enabled: bool,
    config: Config,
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
            CREATE TABLE IF NOT EXISTS market_sources(id INTEGER PRIMARY KEY CHECK(id=1), connections TEXT NOT NULL);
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
    fn sources(&self) -> Result<Vec<SavedSource>> {
        // One read snapshot also covers installations with only the original primary setting.
        let (connections, legacy): (Option<String>, Option<String>) = self.db.query_row(
            "SELECT (SELECT connections FROM market_sources WHERE id=1), (SELECT config FROM settings WHERE id=1)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if let Some(raw) = connections {
            return Ok(serde_json::from_str(&raw)?);
        }
        match legacy {
            Some(raw) => Ok(vec![SavedSource {
                id: 1,
                enabled: true,
                config: serde_json::from_str(&raw)?,
            }]),
            None => Ok(Vec::new()),
        }
    }

    /// Enabled connections in lookup order, starting with the current primary.
    pub fn configured_sources(&self) -> Result<Vec<Config>> {
        Ok(self
            .sources()?
            .into_iter()
            .filter(|source| source.enabled)
            .map(|source| source.config)
            .collect())
    }

    /// Full-market adapters in lookup order. A fresh installation uses the default public feed.
    pub fn universe_sources(&self) -> Result<Vec<Config>> {
        let sources = self.sources()?;
        if sources.is_empty() {
            return Ok(vec![Config::default()]);
        }
        Ok(sources
            .into_iter()
            .filter(|source| {
                source.enabled && (source.config.kind.is_public() || source.config.kind.is_mcp())
            })
            .map(|source| source.config)
            .collect())
    }

    pub fn checked_source(&self, mut expected: Config) -> Result<Config> {
        expected.normalize()?;
        self.configured_sources()?
            .into_iter()
            .find(|cfg| cfg == &expected)
            .context("行情连接已更新或停用，请重新保存后测试")
    }

    pub fn save(&self, cfg: Config, key: &str) -> Result<()> {
        self.save_source(None, Some(cfg), key, true, true)?;
        Ok(())
    }

    /// Pass the connection ID and no config for state-only changes.
    pub fn save_source(
        &self,
        id: Option<i64>,
        update: impl Into<Option<Config>>,
        key: &str,
        enabled: bool,
        make_primary: bool,
    ) -> Result<i64> {
        let _lock = self.lock()?;
        let tx = self.db.unchecked_transaction()?;
        let mut sources = self.sources()?;
        let previous = match id {
            Some(id) => Some(
                sources
                    .iter()
                    .position(|s| s.id == id)
                    .context("行情连接已变更，请刷新设置")?,
            ),
            None => None,
        };
        let cfg = match update.into() {
            Some(mut cfg) => {
                cfg.normalize()?;
                if !cfg.mcp_profile.is_empty() {
                    crate::market_mcp::require_profile(&self.dir, &cfg.mcp_profile)?;
                }
                cfg
            }
            None => sources[previous.context("请选择已保存的行情连接")?]
                .config
                .clone(),
        };
        let same_connection = |source: &SavedSource| {
            let saved = &source.config;
            saved.kind == cfg.kind
                && saved.address == cfg.address
                && saved.mcp_profile == cfg.mcp_profile
                && saved.mcp_auth == cfg.mcp_auth
        };
        let matching = sources.iter().position(same_connection);
        if let (Some(selected), Some(other)) = (previous, matching) {
            anyhow::ensure!(selected == other, "该行情连接已配置");
        }
        if previous.is_none() && matching.is_some() && !make_primary {
            bail!("该行情连接已配置，请编辑已保存的连接");
        }
        let (id, position) = match previous.or(matching) {
            Some(index) => {
                let old = sources.remove(index);
                let position = if enabled && !old.enabled {
                    sources.len()
                } else {
                    index
                };
                (old.id, position)
            }
            None => (
                sources.iter().map(|s| s.id).max().unwrap_or(0) + 1,
                sources.len(),
            ),
        };
        source::store_key(&cfg, key.trim())?;
        let position = if make_primary && enabled { 0 } else { position };
        sources.insert(
            position,
            SavedSource {
                id,
                enabled,
                config: cfg,
            },
        );
        tx.execute(
            "INSERT OR REPLACE INTO market_sources VALUES(1,?1)",
            [serde_json::to_string(&sources)?],
        )?;
        if let Some(primary) = sources.iter().find(|source| source.enabled) {
            tx.execute(
                "INSERT OR REPLACE INTO settings VALUES(1,?1)",
                [serde_json::to_string(&primary.config)?],
            )?;
        } else {
            tx.execute("DELETE FROM settings WHERE id=1", [])?;
        }
        self.status("行情设置已保存")?;
        tx.commit()?;
        Ok(id)
    }
    fn status(&self, msg: &str) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO status VALUES(1,?1,?2)",
            params![msg, Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }
    pub fn view(&self) -> Result<Value> {
        let sources = self.sources()?;
        let cfg = sources.iter().find(|s| s.enabled).map(|s| &s.config);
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
            json!({"configured":cfg.is_some(),"config":cfg.cloned().unwrap_or_default(),"sources":sources,"status":status,"runs":runs,"mcpProfiles":crate::market_mcp::list(&self.dir)?}),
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

#[cfg(test)]
mod source_settings_tests {
    use super::*;

    #[test]
    fn legacy_primary_and_second_source_survive_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let legacy = Config::default();
        store
            .db
            .execute(
                "INSERT INTO settings VALUES(1,?1)",
                [serde_json::to_string(&legacy).unwrap()],
            )
            .unwrap();
        let second = Config {
            kind: Kind::Eastmoney,
            symbols: vec!["600519.SH".into()],
            ..Config::default()
        };
        store.save(second.clone(), "").unwrap();
        drop(store);
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.config().unwrap(), Some(second.clone()));
        let view = store.view().unwrap();
        let entries = view["sources"]
            .as_array()
            .expect("settings must expose both saved sources");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0]["config"], json!(second));
        assert_eq!(entries[1]["config"], json!(legacy));
    }

    #[test]
    fn named_mcp_connections_edit_and_toggle_independently() {
        let dir = tempfile::tempdir().unwrap();
        crate::market_mcp::import(
            dir.path(),
            &json!({"mcpServers":{
                "first":{"url":"https://first.example.com/mcp"},
                "second":{"url":"https://second.example.com/mcp"}
            }}),
        )
        .unwrap();
        let store = Store::open(dir.path()).unwrap();
        let first = Config {
            kind: Kind::Mcp,
            mcp_profile: "first".into(),
            ..Config::default()
        };
        let second = Config {
            kind: Kind::Mcp,
            mcp_profile: "second".into(),
            ..Config::default()
        };
        let first_id = store
            .save_source(None, Some(first.clone()), "", true, false)
            .unwrap();
        let second_id = store
            .save_source(None, Some(second.clone()), "", true, false)
            .unwrap();
        assert_ne!(first_id, second_id);
        assert_eq!(
            store.configured_sources().unwrap(),
            [first.clone(), second.clone()]
        );
        assert!(
            store
                .save_source(None, Some(second.clone()), "", true, false)
                .is_err()
        );
        assert!(
            store
                .save_source(Some(first_id), Some(second.clone()), "", true, false)
                .is_err()
        );
        let edited = Config {
            adjust: "forward".into(),
            ..second.clone()
        };
        store
            .save_source(Some(second_id), Some(edited.clone()), "", true, true)
            .unwrap();
        assert_eq!(
            store.configured_sources().unwrap(),
            [edited.clone(), first.clone()]
        );
        assert!(store.checked_source(second).is_err());
        assert_eq!(store.checked_source(first.clone()).unwrap(), first);
        drop(store);

        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.config().unwrap(), Some(edited.clone()));
        let view = store.view().unwrap().to_string();
        assert!(!view.contains("example.com"));
        assert_eq!(
            crate::market_mcp::resolve(dir.path(), &edited.mcp_profile).unwrap()["url"],
            "https://second.example.com/mcp"
        );
        store
            .save_source(Some(second_id), None, "", false, false)
            .unwrap();
        assert_eq!(store.config().unwrap(), Some(first.clone()));
        assert!(store.checked_source(edited.clone()).is_err());
        store
            .save_source(Some(first_id), None, "", false, false)
            .unwrap();
        assert!(store.config().unwrap().is_none());
        assert!(store.configured_sources().unwrap().is_empty());
        store
            .save_source(Some(first_id), Some(first.clone()), "", true, false)
            .unwrap();
        store
            .save_source(Some(second_id), Some(edited.clone()), "", true, false)
            .unwrap();
        assert_eq!(store.configured_sources().unwrap(), [first, edited]);
    }
    #[test]
    fn universe_defaults_only_for_a_fresh_install() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        assert!(store.configured_sources().unwrap().is_empty());
        assert_eq!(store.universe_sources().unwrap(), [Config::default()]);
        let private = Config {
            kind: Kind::Http,
            address: "http://localhost:1234".into(),
            symbols: vec!["600519.SH".into()],
            ..Config::default()
        };
        store.save(private, "").unwrap();
        assert!(store.universe_sources().unwrap().is_empty());
        let mcp = Config {
            kind: Kind::TdxMcp,
            ..Config::default()
        };
        let public_id = store
            .save_source(None, Some(Config::default()), "", true, false)
            .unwrap();
        let mcp_id = store
            .save_source(None, Some(mcp.clone()), "", true, true)
            .unwrap();
        assert_eq!(
            store.universe_sources().unwrap(),
            [mcp.clone(), Config::default()]
        );
        store
            .save_source(Some(public_id), Some(Config::default()), "", false, false)
            .unwrap();
        store
            .save_source(Some(mcp_id), Some(mcp), "", false, false)
            .unwrap();
        assert!(store.universe_sources().unwrap().is_empty());
    }
}
