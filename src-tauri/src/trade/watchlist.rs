use anyhow::{Result, bail};
use chrono::Utc;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Watchlist {
    pub id: i64,
    pub name: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchlistItem {
    pub id: i64,
    pub watchlist_id: i64,
    pub symbol: String,
    pub source_run_id: Option<i64>,
    pub tags: Vec<String>,
    pub note: Option<String>,
    pub sort_order: i64,
    pub created_at: String,
}

pub struct WatchlistService<'a> {
    conn: &'a Connection,
}

impl<'a> WatchlistService<'a> {
    pub fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }

    pub fn list_watchlists(&self) -> Result<Vec<Watchlist>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, created_at, updated_at FROM watchlists ORDER BY id ASC")?;
        let rows = stmt.query_map([], |r| {
            Ok(Watchlist {
                id: r.get(0)?,
                name: r.get(1)?,
                created_at: r.get(2)?,
                updated_at: r.get(3)?,
            })
        })?;
        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    pub fn create_watchlist(&self, name: &str) -> Result<Watchlist> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO watchlists (name, created_at, updated_at) VALUES (?1, ?2, ?3)",
            params![name, now, now],
        )?;
        let id = self.conn.last_insert_rowid();
        Ok(Watchlist {
            id,
            name: name.to_string(),
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn delete_watchlist(&self, id: i64) -> Result<()> {
        if id == 1 {
            bail!("默认自选分组不可删除");
        }
        self.conn
            .execute("DELETE FROM watchlists WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn get_items(&self, watchlist_id: i64) -> Result<Vec<WatchlistItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, watchlist_id, symbol, source_run_id, tags_json, note, sort_order, created_at
             FROM watchlist_items WHERE watchlist_id = ?1 ORDER BY sort_order ASC, id ASC",
        )?;
        let rows = stmt.query_map(params![watchlist_id], |r| {
            let tags_str: Option<String> = r.get(4)?;
            let tags = tags_str
                .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
                .unwrap_or_default();
            Ok(WatchlistItem {
                id: r.get(0)?,
                watchlist_id: r.get(1)?,
                symbol: r.get(2)?,
                source_run_id: r.get(3)?,
                tags,
                note: r.get(5)?,
                sort_order: r.get(6)?,
                created_at: r.get(7)?,
            })
        })?;
        let mut items = Vec::new();
        for r in rows {
            items.push(r?);
        }
        Ok(items)
    }

    pub fn add_item(
        &self,
        watchlist_id: i64,
        symbol: &str,
        source_run_id: Option<i64>,
        tags: &[String],
        note: Option<&str>,
    ) -> Result<WatchlistItem> {
        let now = Utc::now().to_rfc3339();
        let tags_json = serde_json::to_string(tags)?;
        self.conn.execute(
            "INSERT INTO watchlist_items (watchlist_id, symbol, source_run_id, tags_json, note, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(watchlist_id, symbol) DO UPDATE SET
               source_run_id = excluded.source_run_id,
               tags_json = excluded.tags_json,
               note = excluded.note",
            params![watchlist_id, symbol, source_run_id, tags_json, note, now],
        )?;
        let id = self.conn.last_insert_rowid();
        Ok(WatchlistItem {
            id,
            watchlist_id,
            symbol: symbol.to_string(),
            source_run_id,
            tags: tags.to_vec(),
            note: note.map(|s| s.to_string()),
            sort_order: 0,
            created_at: now,
        })
    }

    pub fn remove_item(&self, watchlist_id: i64, symbol: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM watchlist_items WHERE watchlist_id = ?1 AND symbol = ?2",
            params![watchlist_id, symbol],
        )?;
        Ok(())
    }
}
