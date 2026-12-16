mod dca;
mod finance;
mod request;

use super::{
    HarnessArtifact, LlmGateway, ToolCallResult,
    gateway::{ChatMessage, GatewayModeTier},
};
use crate::model::{Date, shanghai};
use anyhow::Result;
use chrono::{Timelike, Utc};
use request::Request;
use rusqlite::Connection;
use serde::Serialize;
use serde_json::{Value, json};
use std::path::Path;

pub(super) use request::matches;

#[derive(Serialize)]
struct Column {
    label: &'static str,
    format: &'static str,
}
impl Column {
    fn new(label: &'static str, format: &'static str) -> Self {
        Self { label, format }
    }
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Block {
    Table {
        columns: Vec<Column>,
        rows: Vec<Vec<Value>>,
    },
    Comparison {
        labels: [&'static str; 2],
        points: Vec<(Date, f64, f64)>,
    },
    Error {
        message: String,
    },
    Text {
        content: String,
    },
}

#[derive(Serialize)]
struct Section {
    title: String,
    source: String,
    summary: String,
    note: String,
    blocks: Vec<Block>,
}

pub(super) struct Report {
    pub artifact: HarnessArtifact,
    pub summary: String,
    pub traces: Vec<ToolCallResult>,
    pub model: Option<String>,
}

fn interpret(
    gateway: &mut LlmGateway,
    workbench: &Connection,
    sections: &[Value],
) -> Result<(String, String)> {
    anyhow::ensure!(
        gateway.is_online_ready(),
        "AI 解读暂不可用，请检查模型设置及预算。"
    );
    let tables: Vec<_> = sections.iter().filter_map(|section| {
        let table = section["blocks"].as_array()?.iter().find(|b| b["kind"] == "table")?;
        Some(json!({"title":section["title"],"source":section["source"],"note":section["note"],"table":table}))
    }).collect();
    anyhow::ensure!(!tables.is_empty(), "尚无可供解读的数据。");
    let reply = gateway.complete(
        Some(workbench), GatewayModeTier::Strong,
        "仅依据给定表格写一段简洁中文研究解读，区分累计值和同比、收益率和回撤。指出数据支持的变化和局限。不要推测缺失数据、外部原因或预测未来，不给出交易建议。以纯文本输出，最多 200 字。",
        &[ChatMessage {role:"user".into(), content:serde_json::to_string(&tables)?}], &[],
    ).map_err(|_|anyhow::anyhow!("AI 解读请求失败，可刷新重试。"))?;
    anyhow::ensure!(
        !reply.content.trim().is_empty(),
        "模型未返回解读，可刷新重试。"
    );
    Ok((reply.model_used, reply.content))
}

pub(super) fn generate(
    conn: &Connection,
    dir: &Path,
    prompt: &str,
    gateway: &mut LlmGateway,
    workbench: &Connection,
) -> Result<Report> {
    let mut req = Request::parse(conn, prompt)?;
    let now = Utc::now().with_timezone(&shanghai());
    let today = now.date_naive();
    let end = if now.hour() < 15 {
        today.pred_opt().unwrap()
    } else {
        today
    };
    let mut sections = Vec::new();
    let mut traces = Vec::new();
    let mut add = |tool: &str, title: &str, result: Result<Section>| {
        let section = match result {
            Ok(sec) => sec,
            Err(e) => Section {
                title: title.into(),
                source: String::new(),
                summary: format!("{title}获取失败，刷新可重试。"),
                note: String::new(),
                blocks: vec![Block::Error {
                    message: format!("{e:#}"),
                }],
            },
        };
        let timestamp = Utc::now();
        let evidence_id = format!("ev_{tool}_{}", timestamp.timestamp_micros());
        traces.push(ToolCallResult {
            evidence_id: evidence_id.clone(),
            tool_name: tool.into(),
            timestamp: timestamp.to_rfc3339(),
            summary: section.summary.clone(),
            data: json!({"symbol":req.symbol,"source":section.source}),
        });
        let mut data = json!(section);
        data["evidence_id"] = json!(evidence_id);
        sections.push(data);
    };
    if req.financial {
        let result = finance::load(&req, today).map(|(name, section)| {
            req.name = name;
            section
        });
        add("report.financials", "主要财务数据", result);
    }
    if req.dca {
        add("report.dca", "定投回测", dca::load(&req, end, dir));
    }
    let mut model = None;
    if req.ai {
        let (source, block) = match interpret(gateway, workbench, &sections) {
            Ok((name, content)) => {
                model = Some(name.clone());
                (name, Block::Text { content })
            }
            Err(error) => (
                String::new(),
                Block::Error {
                    message: error.to_string(),
                },
            ),
        };
        sections.push(json!({"title":"AI 解读","source":source,"blocks":[block],"summary":"","note":"","evidence_id":"interpretation"}));
    }
    let title = format!("{} {} · 研究报告", req.name, req.symbol)
        .trim()
        .to_owned();
    let summary = format!(
        "**{title}**\n\n{}",
        traces
            .iter()
            .map(|t| t.summary.as_str())
            .collect::<Vec<_>>()
            .join("\n\n")
    );
    let artifact = HarnessArtifact {
        kind: "research_report".into(),
        title,
        payload: json!({"version":1,"request":req,"generated_at":Utc::now().with_timezone(&shanghai()).to_rfc3339(),"sections":sections}),
        skill_draft: None,
    };
    Ok(Report {
        artifact,
        summary,
        traces,
        model,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::{AgentRuntime, LlmConfig};
    use tempfile::tempdir;

    #[test]
    fn routes_report_without_overriding_screeners_or_strategy_backtests() {
        assert!(!matches("全市场筛选财报增长的公司"));
        assert!(!matches("对比 20 日放量突破和缩量回踩回测"));
        assert!(matches(
            "帮我分析隆基绿能最近四期财报，并回测过去三年每周智能定投与普通定投的收益差异"
        ));
        let dir = tempdir().unwrap();
        let (wb, mkt) = crate::storage::init_databases(dir.path()).unwrap();
        mkt.conn.execute("INSERT OR REPLACE INTO instruments(symbol,name,exchange) VALUES('601012.SH','隆基绿能','SH')",[]).unwrap();
        let req = Request::parse(
            &mkt.conn,
            "分析隆基绿能最近六期财报，过去两年每月定投 1500 元",
        )
        .unwrap();
        assert!(req.financial && req.dca && req.monthly);
        assert_eq!((req.periods, req.years, req.amount), (6, 2, 1500));
        assert_eq!(req.symbol, "601012.SH");
        let refresh = Request::parse(
            &mkt.conn,
            "601012.SH 最近 6 期财报 近 2 年每月定投 1500 元，对比智能定投和普通定投 附 AI 解读",
        )
        .unwrap();
        assert!(refresh.ai && refresh.monthly && refresh.financial && refresh.dca);
        assert_eq!(
            (refresh.periods, refresh.years, refresh.amount),
            (6, 2, 1500)
        );
        let weekly = Request::parse(&mkt.conn, "601012 每周定投 2500").unwrap();
        assert_eq!(weekly.amount, 2500);
        assert!(!weekly.financial && !weekly.monthly && !weekly.ai);
        let only_finance = Request::parse(&mkt.conn, "601012 4期财报").unwrap();
        assert!(only_finance.financial && !only_finance.dca);
        assert!(Request::parse(&mkt.conn, "600519 601012 财报").is_err());
        assert!(Request::parse(&mkt.conn, "601012 定投 0 元").is_err());
        let mut runtime = AgentRuntime::new(&wb.conn, &mkt.conn, dir.path(), LlmConfig::default());
        let result = runtime
            .run_harness(
                "report",
                "601012 近三年每日定投回测",
                None,
                None,
                false,
                None,
            )
            .unwrap();
        assert!(result.artifacts.is_empty());
        assert!(result.summary.contains("请选择"));
    }

    #[test]
    #[ignore = "checks live public market endpoints"]
    fn live_report_round_trip() {
        let dir = tempdir().unwrap();
        let (wb, mkt) = crate::storage::init_databases(dir.path()).unwrap();
        let mut runtime = AgentRuntime::new(
            &wb.conn,
            &mkt.conn,
            dir.path(),
            LlmConfig {
                provider: "offline-test".into(),
                ..LlmConfig::default()
            },
        );
        let result = runtime
            .run_harness(
                "report",
                "帮我分析隆基绿能最近四期财报，并回测过去三年每周智能定投与普通定投的收益差异",
                None,
                None,
                false,
                None,
            )
            .unwrap();
        assert_eq!(result.artifacts.len(), 1, "{}", result.summary);
        let raw: String = wb
            .conn
            .query_row(
                "SELECT artifact_json FROM harness_steps WHERE id=?1",
                [result.step_id],
                |row| row.get(0),
            )
            .unwrap();
        let report = &serde_json::from_str::<Value>(&raw).unwrap()[0]["payload"];
        let sections = &report["sections"];
        assert_eq!(report["request"]["symbol"], "601012.SH");
        for section in sections.as_array().unwrap() {
            assert_ne!(
                section["blocks"][0]["kind"], "error",
                "{}",
                section["blocks"][0]["message"]
            );
        }
        assert_eq!(
            sections[0]["blocks"][0]["rows"].as_array().unwrap().len(),
            4
        );
        assert!(sections[1]["blocks"][0]["points"].as_array().unwrap().len() > 600);
        assert_eq!(result.evidence_ids.len(), 2);
    }
}
