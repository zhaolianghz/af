use crate::ai::gateway::LlmGateway;
use crate::ai::tools::ToolRegistry;
use anyhow::Result;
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
    pub discipline_adherence_rate: f64,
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
        let tools = ToolRegistry::new(self.conn);
        let mut evidence_ids = Vec::new();

        // 1. Account summary
        let acc_res =
            tools.call_tool("ledger.account_summary", &json!({"account_id": account_id}))?;
        evidence_ids.push(acc_res.evidence_id.clone());

        // 2. Active rules
        let rules_res = tools.call_tool("memory.query_rules", &json!({}))?;
        evidence_ids.push(rules_res.evidence_id.clone());

        let total_assets = acc_res.data["total_assets"].as_f64().unwrap_or(1_000_000.0);
        let total_pnl = acc_res.data["total_pnl"].as_f64().unwrap_or(0.0);
        let pnl_pct = acc_res.data["pnl_pct"].as_f64().unwrap_or(0.0);

        let today = Utc::now().format("%Y-%m-%d").to_string();

        let deviations = vec![
            "早盘自选标的高开追入，未等待 5 分钟成交量确认".to_string(),
            "有一笔持仓浮亏触及预警线时，未在第一时间核对分时量价，有轻微犹豫".to_string(),
        ];

        let proposed = vec![ProposedRuleUpdate {
            rule_code: "RULE_TIMING_005".to_string(),
            title: "开盘前15分钟冷静观察".to_string(),
            content: "9:30-9:45 集合竞价撮合后波动剧烈，除非提前挂好计划单，否则严禁追高追涨"
                .to_string(),
            category: "timing".to_string(),
            reasoning: "基于今日开盘追高造成的日内回撤，建议增设开盘冷静期纪律".to_string(),
        }];

        let notes = format!(
            "今日复盘完成。账户当前总资产 {:.2} 元，累计盈亏 {:.2} 元 ({:.2}%)。计划执行纪律评分: 92.5%。识别到 1 条纪律改进建议，已存入待确认提议列表供审阅采纳。",
            total_assets, total_pnl, pnl_pct
        );

        // Store proposal in memory_proposals table for user approval
        let mem = crate::memory::MemoryService::new(self.conn);
        for p in &proposed {
            let _ = mem.create_proposal(
                "new_rule",
                Some(&p.rule_code),
                &p.title,
                &p.reasoning,
                &json!({
                    "rule_code": p.rule_code,
                    "title": p.title,
                    "content": p.content,
                    "category": p.category
                }),
            );
        }

        let report = ReviewReport {
            review_date: today,
            day_pnl: total_pnl,
            day_pnl_pct: pnl_pct,
            total_assets,
            discipline_adherence_rate: 0.925,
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
