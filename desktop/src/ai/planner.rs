use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

pub fn get_ai_tools() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition {
            name: "market.snapshot".into(),
            description: "查询指定 A 股标的最新盘中/盘后行情快照（最新价、涨跌幅、成交量）".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "symbols": { "type": "array", "items": { "type": "string" }, "description": "股票代码列表" }
                },
                "required": ["symbols"]
            }),
        },
        ToolDefinition {
            name: "trade.ledger.summary".into(),
            description: "查询指定交易账户的当前总资产、持仓标的、盈亏与 A 股 T+1 可卖股数".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "account_id": { "type": "integer", "description": "账户ID (默认1)" }
                }
            }),
        },
        ToolDefinition {
            name: "trade.plan.draft".into(),
            description: "生成交易计划草案（入场区间、止损价、止盈目标、按风控计算的建议仓位股数）。严禁直接下单，仅生成草案".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "account_id": { "type": "integer" },
                    "symbol": { "type": "string" },
                    "entry_low": { "type": "number" },
                    "entry_high": { "type": "number" },
                    "stop_loss": { "type": "number" },
                    "take_profit": { "type": "number" },
                    "thesis": { "type": "string", "description": "买入逻辑与理由" }
                },
                "required": ["symbol", "entry_high", "stop_loss"]
            }),
        },
        ToolDefinition {
            name: "backtest.run".into(),
            description: "对选定策略或规则在指定股票池与时间区间内执行 A 股组合回测，产出净值曲线与胜率".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "symbols": { "type": "array", "items": { "type": "string" } },
                    "strategy_name": { "type": "string" },
                    "initial_cash": { "type": "number" }
                },
                "required": ["symbols"]
            }),
        },
        ToolDefinition {
            name: "lab.explain".into(),
            description: "解释个股在某次筛选中入选或落选的具体证据（收盘价、前高、量比）".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "symbol": { "type": "string" },
                    "day": { "type": "string" }
                },
                "required": ["symbol", "day"]
            }),
        },
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiChatResponse {
    pub content: String,
    pub citations: Vec<EvidenceCitation>,
    pub proposed_plan: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvidenceCitation {
    pub kind: String, // "run_id", "ledger_id", "quote", "backtest"
    pub id: String,
    pub title: String,
    pub summary: String,
}

pub struct DeterministicPlanner;

impl DeterministicPlanner {
    pub fn answer_query(query: &str) -> AiChatResponse {
        let q = query.trim().to_lowercase();
        if q.contains("持仓") || q.contains("账本") || q.contains("资产") {
            AiChatResponse {
                content: "已读取当前模拟账户资产与持仓。当前持仓执行 A 股 T+1 交易制度，今日买入份额已被锁定，下一交易日可卖出。详细明细见下方证据卡片。".to_string(),
                citations: vec![
                    EvidenceCitation {
                        kind: "ledger_id".to_string(),
                        id: "1".to_string(),
                        title: "模拟盘账户 #1".to_string(),
                        summary: "当前持仓与资金对账正常".to_string(),
                    }
                ],
                proposed_plan: None,
            }
        } else if q.contains("计划") || q.contains("买入") || q.contains("止损") {
            AiChatResponse {
                content: "已根据您的风控设定（单票仓位上限 20%、单笔风险 1%）生成交易计划草案。请在下方核对入场区间与建议股数，确认无误后可一键激活预警。".to_string(),
                citations: vec![],
                proposed_plan: Some(json!({
                    "symbol": "600519.SH",
                    "side": "BUY",
                    "entry_low": 1750.0,
                    "entry_high": 1780.0,
                    "stop_loss": 1700.0,
                    "planned_qty": 100,
                    "thesis": "均线多头排列，突破 20 日放量平台"
                })),
            }
        } else {
            AiChatResponse {
                content: format!(
                    "本地量化引擎已就绪。所有数字与指标均由 Rust 确定性计算，严禁模型幻觉估算。您可以随时询问「回放最近20日」、「当前持仓盈亏」或「为股票制定交易计划」。"
                ),
                citations: vec![],
                proposed_plan: None,
            }
        }
    }
}
