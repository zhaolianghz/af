use crate::ai::gateway::LlmGateway;
use crate::ai::tools::ToolRegistry;
use anyhow::{Context, Result};
use chrono::Utc;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProposedRuleUpdate {
    pub rule_code: String,
    pub title: String,
    pub content: String,
    pub category: String,
    pub reasoning: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewReport {
    pub review_date: String,
    pub day_pnl: f64,
    pub day_pnl_pct: f64,
    pub total_assets: f64,
    pub discipline_adherence_rate: Option<f64>,
    pub fill_count: usize,
    pub linked_fill_count: usize,
    pub execution_deviations: Vec<String>,
    pub summary_notes: String,
    pub proposed_rules: Vec<ProposedRuleUpdate>,
    pub evidence_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewerResult {
    pub summary: String,
    pub report: ReviewReport,
    pub evidence_citations: Vec<String>,
}

pub struct ReviewerAgent<'a> {
    pub conn: &'a Connection,
}

impl<'a> ReviewerAgent<'a> {
    pub fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }

    pub fn review(&self, account_id: i64, _gateway: &mut LlmGateway) -> Result<ReviewerResult> {
        let tx = rusqlite::Transaction::new_unchecked(
            self.conn,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let tools = ToolRegistry::new(&tx);
        let account =
            tools.call_tool("ledger.account_summary", &json!({"account_id": account_id}))?;
        let total_assets = account.data["total_assets"]
            .as_f64()
            .context("账户总资产缺失")?;
        let total_pnl = account.data["total_pnl"].as_f64().context("账户盈亏缺失")?;
        let pnl_pct = account.data["pnl_pct"].as_f64().context("账户收益率缺失")?;
        let today = Utc::now()
            .with_timezone(&crate::model::shanghai())
            .date_naive()
            .to_string();
        let execution = crate::trade::review::DayExecution::load(&tx, account_id, today.clone())?;
        let fill_count = execution.fills.len();
        let linked = execution.linked_count;
        let unlinked = fill_count - linked;
        let mut evidence_ids = vec![account.evidence_id];
        evidence_ids.extend(execution.fills.iter().map(|f| format!("fill:{}", f.id)));
        let mut deviations = Vec::new();
        let mut proposed = Vec::new();
        if unlinked > 0 {
            deviations.push(format!("当日有 {unlinked} 笔成交未关联匹配的交易计划。"));
            let code = "RULE_LINK_FILL";
            let known: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM memory_proposals WHERE proposal_type='new_rule' AND target_key=?1)
                     OR EXISTS(SELECT 1 FROM memory_rules WHERE rule_code=?1)",
                [code], |r| r.get(0),
            )?;
            if !known {
                let rule = ProposedRuleUpdate {
                    rule_code: code.into(),
                    title: "记录成交对应的交易计划".into(),
                    content: "执行计划时关联成交记录，便于盘后核对。".into(),
                    category: "execution".into(),
                    reasoning: deviations[0].clone(),
                };
                crate::memory::MemoryService::new(&tx).create_proposal(
                    "new_rule",
                    Some(code),
                    &rule.title,
                    &rule.reasoning,
                    &json!(rule),
                )?;
                proposed.push(rule);
            }
        }
        tx.commit()?;
        let notes = format!(
            "账户总资产 {total_assets:.2} 元，累计盈亏 {total_pnl:.2} 元（{pnl_pct:.2}%）。当日成交 {fill_count} 笔，其中 {linked} 笔可关联交易计划。"
        );

        let report = ReviewReport {
            review_date: today,
            day_pnl: total_pnl,
            day_pnl_pct: pnl_pct,
            total_assets,
            discipline_adherence_rate: (fill_count > 0).then(|| linked as f64 / fill_count as f64),
            fill_count,
            linked_fill_count: linked,
            execution_deviations: deviations,
            summary_notes: notes.clone(),
            proposed_rules: proposed,
            evidence_ids: evidence_ids.clone(),
        };

        Ok(ReviewerResult {
            summary: notes,
            report,
            evidence_citations: evidence_ids,
        })
    }
}
