use anyhow::{Context, Result, bail};
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProceduralRule {
    pub id: i64,
    pub rule_code: String,
    pub title: String,
    pub content: String,
    pub category: String, // "risk", "entry", "exit", "timing", "custom"
    pub is_active: bool,
    pub is_system: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SemanticEntity {
    pub id: i64,
    pub symbol: String,
    pub name: String,
    pub sector: Option<String>,
    pub business_logic: Option<String>,
    pub catalysts: Option<String>,
    pub historical_lessons: Vec<String>,
    pub win_rate_stats: Option<Value>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EpisodicSnapshot {
    pub id: i64,
    pub date: String,
    pub symbol: String,
    pub session_phase: String, // "pre_market", "intra_day", "post_market"
    pub trigger_event: String,
    pub context_summary: String,
    pub decision_action: String,
    pub actual_outcome: Option<String>,
    pub review_notes: Option<String>,
    pub tags: Vec<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryProposal {
    pub id: i64,
    pub proposal_type: String, // "new_rule", "update_rule", "entity_note"
    pub target_key: Option<String>,
    pub title: String,
    pub reasoning: String,
    pub proposed_content: Value,
    pub status: String, // "pending", "accepted", "rejected"
    pub created_at: String,
    pub resolved_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemorySearchResult {
    pub query: String,
    pub matched_rules: Vec<ProceduralRule>,
    pub matched_entities: Vec<SemanticEntity>,
    pub matched_episodes: Vec<EpisodicSnapshot>,
}

pub struct MemoryService<'a> {
    pub conn: &'a Connection,
}

impl<'a> MemoryService<'a> {
    pub fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }

    // --- Procedural Rules (纪律记忆) ---

    pub fn list_rules(&self) -> Result<Vec<ProceduralRule>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, rule_code, title, content, category, is_active, is_system, created_at, updated_at
             FROM memory_rules ORDER BY is_system DESC, id ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ProceduralRule {
                id: r.get(0)?,
                rule_code: r.get(1)?,
                title: r.get(2)?,
                content: r.get(3)?,
                category: r.get(4)?,
                is_active: r.get::<_, i64>(5)? != 0,
                is_system: r.get::<_, i64>(6)? != 0,
                created_at: r.get(7)?,
                updated_at: r.get(8)?,
            })
        })?;
        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    pub fn get_active_rules(&self, category: Option<&str>) -> Result<Vec<ProceduralRule>> {
        let sql = match category {
            Some(_) => {
                "SELECT id, rule_code, title, content, category, is_active, is_system, created_at, updated_at FROM memory_rules WHERE is_active = 1 AND category = ?1 ORDER BY id ASC"
            }
            None => {
                "SELECT id, rule_code, title, content, category, is_active, is_system, created_at, updated_at FROM memory_rules WHERE is_active = 1 ORDER BY id ASC"
            }
        };
        let mut stmt = self.conn.prepare(sql)?;
        let mapper = |r: &rusqlite::Row| {
            Ok(ProceduralRule {
                id: r.get(0)?,
                rule_code: r.get(1)?,
                title: r.get(2)?,
                content: r.get(3)?,
                category: r.get(4)?,
                is_active: true,
                is_system: r.get::<_, i64>(6)? != 0,
                created_at: r.get(7)?,
                updated_at: r.get(8)?,
            })
        };
        let mut list = Vec::new();
        if let Some(cat) = category {
            for item in stmt.query_map(params![cat], mapper)? {
                list.push(item?);
            }
        } else {
            for item in stmt.query_map([], mapper)? {
                list.push(item?);
            }
        }
        Ok(list)
    }

    pub fn create_rule(
        &self,
        rule_code: &str,
        title: &str,
        content: &str,
        category: &str,
    ) -> Result<ProceduralRule> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO memory_rules (rule_code, title, content, category, is_active, is_system, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, 1, 0, ?5, ?6)",
            params![rule_code, title, content, category, now, now],
        )?;
        let id = self.conn.last_insert_rowid();
        let _ = crate::storage::WorkbenchDb::rebuild_memory_fts(self.conn);
        Ok(ProceduralRule {
            id,
            rule_code: rule_code.to_string(),
            title: title.to_string(),
            content: content.to_string(),
            category: category.to_string(),
            is_active: true,
            is_system: false,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn update_rule(&self, id: i64, title: &str, content: &str, category: &str) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        let affected = self.conn.execute(
            "UPDATE memory_rules SET title = ?1, content = ?2, category = ?3, updated_at = ?4 WHERE id = ?5",
            params![title, content, category, now, id],
        )?;
        if affected == 0 {
            bail!("规则未找到: id={}", id);
        }
        let _ = crate::storage::WorkbenchDb::rebuild_memory_fts(self.conn);
        Ok(())
    }

    pub fn toggle_rule(&self, id: i64, is_active: bool) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        let active_val = if is_active { 1 } else { 0 };
        let affected = self.conn.execute(
            "UPDATE memory_rules SET is_active = ?1, updated_at = ?2 WHERE id = ?3",
            params![active_val, now, id],
        )?;
        if affected == 0 {
            bail!("规则未找到: id={}", id);
        }
        let _ = crate::storage::WorkbenchDb::rebuild_memory_fts(self.conn);
        Ok(())
    }

    pub fn delete_rule(&self, id: i64) -> Result<()> {
        // Prevent deleting system rules
        let is_sys: bool = self
            .conn
            .query_row(
                "SELECT is_system FROM memory_rules WHERE id = ?1",
                params![id],
                |r| Ok(r.get::<_, i64>(0)? != 0),
            )
            .optional()?
            .unwrap_or(false);
        if is_sys {
            bail!("系统基础纪律不可删除，可选择停用");
        }
        self.conn
            .execute("DELETE FROM memory_rules WHERE id = ?1", params![id])?;
        let _ = crate::storage::WorkbenchDb::rebuild_memory_fts(self.conn);
        Ok(())
    }

    // --- Semantic Entities (标的与板块档案) ---

    pub fn get_entity(&self, symbol: &str) -> Result<Option<SemanticEntity>> {
        let row = self.conn.query_row(
            "SELECT id, symbol, name, sector, business_logic, catalysts, historical_lessons_json, win_rate_stats_json, updated_at
             FROM memory_entities WHERE symbol = ?1",
            params![symbol],
            |r| {
                let lessons_str: Option<String> = r.get(6)?;
                let lessons = lessons_str
                    .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
                    .unwrap_or_default();
                let stats_str: Option<String> = r.get(7)?;
                let stats = stats_str.and_then(|s| serde_json::from_str::<Value>(&s).ok());
                Ok(SemanticEntity {
                    id: r.get(0)?,
                    symbol: r.get(1)?,
                    name: r.get(2)?,
                    sector: r.get(3)?,
                    business_logic: r.get(4)?,
                    catalysts: r.get(5)?,
                    historical_lessons: lessons,
                    win_rate_stats: stats,
                    updated_at: r.get(8)?,
                })
            },
        ).optional()?;
        Ok(row)
    }

    pub fn list_entities(&self) -> Result<Vec<SemanticEntity>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, symbol, name, sector, business_logic, catalysts, historical_lessons_json, win_rate_stats_json, updated_at
             FROM memory_entities ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            let lessons_str: Option<String> = r.get(6)?;
            let lessons = lessons_str
                .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
                .unwrap_or_default();
            let stats_str: Option<String> = r.get(7)?;
            let stats = stats_str.and_then(|s| serde_json::from_str::<Value>(&s).ok());
            Ok(SemanticEntity {
                id: r.get(0)?,
                symbol: r.get(1)?,
                name: r.get(2)?,
                sector: r.get(3)?,
                business_logic: r.get(4)?,
                catalysts: r.get(5)?,
                historical_lessons: lessons,
                win_rate_stats: stats,
                updated_at: r.get(8)?,
            })
        })?;
        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    pub fn save_entity(&self, entity: &SemanticEntity) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        let lessons_json = serde_json::to_string(&entity.historical_lessons)?;
        let stats_json = entity
            .win_rate_stats
            .as_ref()
            .map(|s| s.to_string())
            .unwrap_or_else(|| "{}".to_string());
        self.conn.execute(
            "INSERT INTO memory_entities (symbol, name, sector, business_logic, catalysts, historical_lessons_json, win_rate_stats_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(symbol) DO UPDATE SET
                name = excluded.name,
                sector = excluded.sector,
                business_logic = excluded.business_logic,
                catalysts = excluded.catalysts,
                historical_lessons_json = excluded.historical_lessons_json,
                win_rate_stats_json = excluded.win_rate_stats_json,
                updated_at = excluded.updated_at",
            params![
                entity.symbol,
                entity.name,
                entity.sector,
                entity.business_logic,
                entity.catalysts,
                lessons_json,
                stats_json,
                now
            ],
        )?;
        let _ = crate::storage::WorkbenchDb::rebuild_memory_fts(self.conn);
        Ok(())
    }

    // --- Episodic Snapshots (情景与决策快照) ---

    pub fn create_episode(&self, ep: &EpisodicSnapshot) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        let tags_json = serde_json::to_string(&ep.tags)?;
        self.conn.execute(
            "INSERT INTO memory_episodes (date, symbol, session_phase, trigger_event, context_summary, decision_action, actual_outcome, review_notes, tags_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                ep.date,
                ep.symbol,
                ep.session_phase,
                ep.trigger_event,
                ep.context_summary,
                ep.decision_action,
                ep.actual_outcome,
                ep.review_notes,
                tags_json,
                now
            ],
        )?;
        let id = self.conn.last_insert_rowid();
        let _ = crate::storage::WorkbenchDb::rebuild_memory_fts(self.conn);
        Ok(id)
    }

    pub fn list_episodes(
        &self,
        symbol: Option<&str>,
        limit: usize,
    ) -> Result<Vec<EpisodicSnapshot>> {
        let sql = match symbol {
            Some(_) => {
                "SELECT id, date, symbol, session_phase, trigger_event, context_summary, decision_action, actual_outcome, review_notes, tags_json, created_at FROM memory_episodes WHERE symbol = ?1 ORDER BY id DESC LIMIT ?2"
            }
            None => {
                "SELECT id, date, symbol, session_phase, trigger_event, context_summary, decision_action, actual_outcome, review_notes, tags_json, created_at FROM memory_episodes ORDER BY id DESC LIMIT ?1"
            }
        };
        let mut stmt = self.conn.prepare(sql)?;
        let mapper = |r: &rusqlite::Row| {
            let tags_str: Option<String> = r.get(9)?;
            let tags = tags_str
                .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
                .unwrap_or_default();
            Ok(EpisodicSnapshot {
                id: r.get(0)?,
                date: r.get(1)?,
                symbol: r.get(2)?,
                session_phase: r.get(3)?,
                trigger_event: r.get(4)?,
                context_summary: r.get(5)?,
                decision_action: r.get(6)?,
                actual_outcome: r.get(7)?,
                review_notes: r.get(8)?,
                tags,
                created_at: r.get(10)?,
            })
        };
        let mut list = Vec::new();
        if let Some(sym) = symbol {
            for item in stmt.query_map(params![sym, limit as i64], mapper)? {
                list.push(item?);
            }
        } else {
            for item in stmt.query_map(params![limit as i64], mapper)? {
                list.push(item?);
            }
        }
        Ok(list)
    }

    // --- Memory Proposals (待确认记忆提议) ---

    pub fn create_proposal(
        &self,
        prop_type: &str,
        target_key: Option<&str>,
        title: &str,
        reasoning: &str,
        content: &Value,
    ) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO memory_proposals (proposal_type, target_key, title, reasoning, proposed_content_json, status, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'pending', ?6)",
            params![prop_type, target_key, title, reasoning, content.to_string(), now],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn list_proposals(&self, status: Option<&str>) -> Result<Vec<MemoryProposal>> {
        let sql = match status {
            Some(_) => {
                "SELECT id, proposal_type, target_key, title, reasoning, proposed_content_json, status, created_at, resolved_at FROM memory_proposals WHERE status = ?1 ORDER BY id DESC"
            }
            None => {
                "SELECT id, proposal_type, target_key, title, reasoning, proposed_content_json, status, created_at, resolved_at FROM memory_proposals ORDER BY id DESC"
            }
        };
        let mut stmt = self.conn.prepare(sql)?;
        let mapper = |r: &rusqlite::Row| {
            let val_str: String = r.get(5)?;
            let val: Value = serde_json::from_str(&val_str).unwrap_or(Value::Null);
            Ok(MemoryProposal {
                id: r.get(0)?,
                proposal_type: r.get(1)?,
                target_key: r.get(2)?,
                title: r.get(3)?,
                reasoning: r.get(4)?,
                proposed_content: val,
                status: r.get(6)?,
                created_at: r.get(7)?,
                resolved_at: r.get(8)?,
            })
        };
        let mut list = Vec::new();
        if let Some(st) = status {
            for item in stmt.query_map(params![st], mapper)? {
                list.push(item?);
            }
        } else {
            for item in stmt.query_map([], mapper)? {
                list.push(item?);
            }
        }
        Ok(list)
    }

    pub fn resolve_proposal(&self, id: i64, action: &str) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        if action == "accept" {
            // Read proposal
            let (prop_type, title, content_str): (String, String, String) = self
                .conn
                .query_row(
                    "SELECT proposal_type, title, proposed_content_json FROM memory_proposals WHERE id = ?1",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .context("提案不存在")?;
            let content_val: Value = serde_json::from_str(&content_str)?;

            if prop_type == "new_rule" {
                let rule_code = content_val
                    .get("rule_code")
                    .and_then(|v| v.as_str())
                    .unwrap_or("RULE_USER_CUSTOM");
                let body = content_val
                    .get("content")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&title);
                let cat = content_val
                    .get("category")
                    .and_then(|v| v.as_str())
                    .unwrap_or("custom");
                let _ = self.create_rule(rule_code, &title, body, cat);
            }

            self.conn.execute(
                "UPDATE memory_proposals SET status = 'accepted', resolved_at = ?1 WHERE id = ?2",
                params![now, id],
            )?;
        } else {
            self.conn.execute(
                "UPDATE memory_proposals SET status = 'rejected', resolved_at = ?1 WHERE id = ?2",
                params![now, id],
            )?;
        }
        Ok(())
    }

    // --- Search across memory (全文/模糊综合检索) ---

    pub fn search_memory(&self, query: &str) -> Result<MemorySearchResult> {
        let pattern = format!("%{}%", query);

        // Match rules
        let mut r_stmt = self.conn.prepare(
            "SELECT id, rule_code, title, content, category, is_active, is_system, created_at, updated_at
             FROM memory_rules WHERE title LIKE ?1 OR content LIKE ?1 OR rule_code LIKE ?1",
        )?;
        let matched_rules = r_stmt
            .query_map(params![pattern], |r| {
                Ok(ProceduralRule {
                    id: r.get(0)?,
                    rule_code: r.get(1)?,
                    title: r.get(2)?,
                    content: r.get(3)?,
                    category: r.get(4)?,
                    is_active: r.get::<_, i64>(5)? != 0,
                    is_system: r.get::<_, i64>(6)? != 0,
                    created_at: r.get(7)?,
                    updated_at: r.get(8)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        // Match entities
        let mut e_stmt = self.conn.prepare(
            "SELECT id, symbol, name, sector, business_logic, catalysts, historical_lessons_json, win_rate_stats_json, updated_at
             FROM memory_entities WHERE symbol LIKE ?1 OR name LIKE ?1 OR sector LIKE ?1 OR business_logic LIKE ?1",
        )?;
        let matched_entities = e_stmt
            .query_map(params![pattern], |r| {
                let lessons_str: Option<String> = r.get(6)?;
                let lessons = lessons_str
                    .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
                    .unwrap_or_default();
                let stats_str: Option<String> = r.get(7)?;
                let stats = stats_str.and_then(|s| serde_json::from_str::<Value>(&s).ok());
                Ok(SemanticEntity {
                    id: r.get(0)?,
                    symbol: r.get(1)?,
                    name: r.get(2)?,
                    sector: r.get(3)?,
                    business_logic: r.get(4)?,
                    catalysts: r.get(5)?,
                    historical_lessons: lessons,
                    win_rate_stats: stats,
                    updated_at: r.get(8)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        // Match episodes
        let mut ep_stmt = self.conn.prepare(
            "SELECT id, date, symbol, session_phase, trigger_event, context_summary, decision_action, actual_outcome, review_notes, tags_json, created_at
             FROM memory_episodes WHERE symbol LIKE ?1 OR context_summary LIKE ?1 OR decision_action LIKE ?1 OR review_notes LIKE ?1",
        )?;
        let matched_episodes = ep_stmt
            .query_map(params![pattern], |r| {
                let tags_str: Option<String> = r.get(9)?;
                let tags = tags_str
                    .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
                    .unwrap_or_default();
                Ok(EpisodicSnapshot {
                    id: r.get(0)?,
                    date: r.get(1)?,
                    symbol: r.get(2)?,
                    session_phase: r.get(3)?,
                    trigger_event: r.get(4)?,
                    context_summary: r.get(5)?,
                    decision_action: r.get(6)?,
                    actual_outcome: r.get(7)?,
                    review_notes: r.get(8)?,
                    tags,
                    created_at: r.get(10)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(MemorySearchResult {
            query: query.to_string(),
            matched_rules,
            matched_entities,
            matched_episodes,
        })
    }
}
