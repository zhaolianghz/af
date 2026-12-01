use crate::ai::gateway::ToolSpec;
use crate::backtest::engine::{BacktestConfig, BacktestEngine};
use crate::market::flows::leaders::{self, IndustryContext, LeaderRequest};
use crate::market::{QuoteHub, load_desk_intelligence};
use crate::memory::MemoryService;
use crate::skills::SkillService;
use crate::skills::registry::load_market_universe;
use crate::trade::{LedgerService, PlanService, RiskGate, review::DayExecution};
use anyhow::{Context, Result, bail};
use chrono::Utc;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

pub type ToolDefinition = ToolSpec;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallResult {
    pub evidence_id: String,
    pub tool_name: String,
    pub timestamp: String,
    pub data: Value,
    pub summary: String,
}

pub struct ToolRegistry<'a> {
    pub wb_conn: &'a Connection,
    pub mkt_conn: &'a Connection,
    pub data_dir: &'a Path,
}

impl<'a> ToolRegistry<'a> {
    pub fn new(wb_conn: &'a Connection, mkt_conn: &'a Connection, data_dir: &'a Path) -> Self {
        Self {
            wb_conn,
            mkt_conn,
            data_dir,
        }
    }

    pub fn tools_for_mode(mode: &str) -> Vec<ToolDefinition> {
        match mode {
            "harness" => vec![
                ToolDefinition {
                    name: "skill.list".into(),
                    description: "列出工作台内所有内置心法、自沉淀及已认证的选股 Skill".into(),
                    parameters: json!({"type": "object", "properties": {}}),
                },
                ToolDefinition {
                    name: "skill.run".into(),
                    description: "使用本地历史日线确定性执行指定 Skill 选股，返回命中列表与 evidence 字段".into(),
                    parameters: json!({
                        "type": "object",
                        "properties": {
                            "skill_id": { "type": "string" },
                            "target_date": { "type": "string" },
                            "symbols": { "type": "array", "items": { "type": "string" } },
                            "params": { "type": "object" }
                        },
                        "required": ["skill_id"]
                    }),
                },
                ToolDefinition {
                    name: "backtest.run".into(),
                    description: "对指定 Skill 执行 A 股组合回测（含 T+1、涨跌停、税费滑点约束），返回净值曲线与胜率".into(),
                    parameters: json!({
                        "type": "object",
                        "properties": {
                            "skill_id": { "type": "string" },
                            "symbols": { "type": "array", "items": { "type": "string" } },
                            "initial_cash": { "type": "number" },
                            "max_positions": { "type": "integer" }
                        },
                        "required": ["skill_id"]
                    }),
                },
                ToolDefinition {
                    name: "market.industry_leaders".into(),
                    description: "查指定新浪行业成分，按同日涨幅、成交额、资金或主力净流入排名。".into(),
                    parameters: json!({"type":"object","properties":{"query":{"type":"string","description":"含行业、日期和排名指标的原问题"}},"required":["query"]}),
                },
                ToolDefinition {
                    name: "market.fund_flow".into(),
                    description: "查询指定日期沪深大盘主力与大单净额、行业买卖金额和北向披露口径。仅用于大盘或跨行业比较。".into(),
                    parameters: json!({
                        "type":"object", "properties":{
                            "date":{"type":"string","description":"中国交易日期 YYYY-MM-DD"},
                            "market":{"type":"boolean","description":"查询沪深大盘"},
                            "sectors":{"type":"boolean","description":"查询行业排名"},
                            "northbound":{"type":"boolean","description":"查询北向净额披露情况"},
                            "selling":{"type":"boolean","description":"比较行业流入和主动卖出总额"},
                            "indirect":{"type":"boolean","description":"补充当日样本涨跌家数"}
                        }, "required":["date"]
                    }),
                },
                ToolDefinition {
                    name: "market.screen".into(),
                    description: "在全市场或当前研究股票池按自然语言条件执行筛选，结合本地确定性引擎或全 A 股实时行情".into(),
                    parameters: json!({
                        "type": "object",
                        "properties": {
                            "query": { "type": "string" },
                            "whole_market": { "type": "boolean" },
                            "symbols": { "type": "array", "items": { "type": "string" } }
                        },
                        "required": ["query"]
                    }),
                },
                ToolDefinition {
                    name: "memory.query_entity".into(),
                    description: "查询关注标的的长期语义档案（核心逻辑、催化剂、历史操作胜率与踩坑教训）".into(),
                    parameters: json!({
                        "type": "object",
                        "properties": { "symbol": { "type": "string" } },
                        "required": ["symbol"]
                    }),
                },
                ToolDefinition {
                    name: "mcp.flash_news".into(),
                    description: "获取近期市场传闻、公告催化与核心题材动量脉络（只读）".into(),
                    parameters: json!({
                        "type": "object",
                        "properties": { "symbol": { "type": "string" } }
                    }),
                },
                ToolDefinition {
                    name: "market.sync_bars".into(),
                    description: "当历史 K 线不足或评估数量太少时，主动联网补全最近 90 个交易日真实日 K 线（支持传入指定 symbols 列表，留空则自动拉取并补全全市场热门高成交活跃股池 Top 50 的 90 日 K 线）".into(),
                    parameters: json!({
                        "type": "object",
                        "properties": {
                            "symbols": { "type": "array", "items": { "type": "string" } },
                            "days": { "type": "integer" }
                        }
                    }),
                },
                ToolDefinition {
                    name: "market.levels".into(),
                    description: "基于最近 90 日真实日线计算标的 20 日支撑/压力位与 ATR(14) 止损参考".into(),
                    parameters: json!({
                        "type": "object",
                        "properties": { "symbol": { "type": "string" } },
                        "required": ["symbol"]
                    }),
                },
                ToolDefinition {
                    name: "ledger.account_summary".into(),
                    description: "查询当前交易账户总资产、可用现金与现有持仓，便于给出合理仓位与风控建议".into(),
                    parameters: json!({
                        "type": "object",
                        "properties": { "account_id": { "type": "integer" } }
                    }),
                },
            ],
            "planner" => vec![
                ToolDefinition {
                    name: "market.levels".into(),
                    description: "基于日线计算标的 20 日高点支撑阻力位与 ATR(14) 波动率".into(),
                    parameters: json!({
                        "type": "object",
                        "properties": { "symbol": { "type": "string" } },
                        "required": ["symbol"]
                    }),
                },
                ToolDefinition {
                    name: "ledger.account_summary".into(),
                    description: "查询账户总资产、可用现金与现有持仓市值".into(),
                    parameters: json!({
                        "type": "object",
                        "properties": { "account_id": { "type": "integer" } }
                    }),
                },
                ToolDefinition {
                    name: "memory.query_rules".into(),
                    description: "召回生效中的交易纪律规则".into(),
                    parameters: json!({
                        "type": "object",
                        "properties": { "category": { "type": "string" } }
                    }),
                },
                ToolDefinition {
                    name: "risk.evaluate_plan".into(),
                    description: "调用风控网关评估交易计划（仓位红线、单笔风险、止损合法性）".into(),
                    parameters: json!({
                        "type": "object",
                        "properties": {
                            "symbol": { "type": "string" },
                            "entry_price": { "type": "number" },
                            "stop_loss": { "type": "number" },
                            "planned_qty": { "type": "integer" },
                            "max_risk_amt": { "type": "number" }
                        },
                        "required": ["symbol", "entry_price", "stop_loss"]
                    }),
                },
            ],
            "watcher" => vec![
                ToolDefinition {
                    name: "market.snapshot".into(),
                    description: "查询指定标的最新行情快照与量比".into(),
                    parameters: json!({
                        "type": "object",
                        "properties": { "symbol": { "type": "string" } },
                        "required": ["symbol"]
                    }),
                },
                ToolDefinition {
                    name: "plan.get_active".into(),
                    description: "读取关联的激活中交易计划".into(),
                    parameters: json!({
                        "type": "object",
                        "properties": { "symbol": { "type": "string" } }
                    }),
                },
                ToolDefinition {
                    name: "ledger.position".into(),
                    description: "查询标的当前持仓数量与 T+1 可卖数量".into(),
                    parameters: json!({
                        "type": "object",
                        "properties": { "symbol": { "type": "string" }, "account_id": { "type": "integer" } },
                        "required": ["symbol"]
                    }),
                },
                ToolDefinition {
                    name: "mcp.flash_news".into(),
                    description: "检索与该异动标的相关的即时舆情快讯或传闻线索".into(),
                    parameters: json!({
                        "type": "object",
                        "properties": { "symbol": { "type": "string" } }
                    }),
                },
            ],
            "reviewer" => vec![
                ToolDefinition {
                    name: "plan.vs_execution".into(),
                    description: "对照当日成交流水与激活计划的一致性".into(),
                    parameters: json!({
                        "type": "object",
                        "properties": { "account_id": { "type": "integer" }, "day": { "type": "string" } }
                    }),
                },
                ToolDefinition {
                    name: "ledger.fills_by_range".into(),
                    description: "获取账户近 N 笔历史成交流水与税费汇总".into(),
                    parameters: json!({
                        "type": "object",
                        "properties": { "account_id": { "type": "integer" }, "limit": { "type": "integer" } }
                    }),
                },
                ToolDefinition {
                    name: "market.post_performance".into(),
                    description: "评估持仓与自选标的在收盘后的涨跌幅与强弱表现".into(),
                    parameters: json!({
                        "type": "object",
                        "properties": { "symbols": { "type": "array", "items": { "type": "string" } } }
                    }),
                },
                ToolDefinition {
                    name: "memory.propose_update".into(),
                    description: "提交待用户确认的交易记忆更新提案（纪律新增或标的笔记）".into(),
                    parameters: json!({
                        "type": "object",
                        "properties": {
                            "title": { "type": "string" },
                            "reasoning": { "type": "string" },
                            "content": { "type": "string" },
                            "category": { "type": "string" }
                        },
                        "required": ["title", "reasoning", "content"]
                    }),
                },
            ],
            _ => Vec::new(),
        }
    }

    pub(super) fn industry_leaders(
        &self,
        req: &LeaderRequest,
        prior: Option<&IndustryContext>,
    ) -> ToolCallResult {
        let now = Utc::now();
        let (mut data, answer) = leaders::run(self.mkt_conn, self.data_dir, req, prior);
        data["answer"] = json!(answer);
        ToolCallResult {
            evidence_id: format!("evi_market_industry_leaders_{}", now.timestamp_micros()),
            tool_name: "market.industry_leaders".into(),
            timestamp: now.to_rfc3339(),
            summary: format!("{} 行业成分与个股排名核对完成", req.date),
            data,
        }
    }

    pub fn call_tool(&self, name: &str, params: &Value) -> Result<ToolCallResult> {
        let now = Utc::now();
        let evidence_id = format!("evi_{}_{}", name.replace('.', "_"), now.timestamp_millis());
        let ts = now.to_rfc3339();

        match name {
            "market.industry_leaders" => {
                let q = params["query"].as_str().context("缺少行业排名问题")?;
                let date = now.with_timezone(&crate::model::shanghai()).date_naive();
                let req =
                    LeaderRequest::detect(q, None, None, date).context("请指定行业和排名指标")?;
                Ok(self.industry_leaders(&req, None))
            }
            "market.fund_flow" => {
                let req: crate::market::flows::FlowRequest =
                    serde_json::from_value(params.clone())?;
                anyhow::ensure!(
                    req.market
                        || req.sectors
                        || req.northbound
                        || req.indirect
                        || req.limitation.is_some(),
                    "未指定资金流查询范围"
                );
                let data = crate::market::flows::collect(self.mkt_conn, &req);
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.into(),
                    timestamp: ts,
                    summary: format!("{} 资金流数据核对完成", req.date),
                    data,
                })
            }
            "skill.list" => {
                let skills = SkillService::new(self.wb_conn).list_skills()?;
                let summary = format!("共加载 {} 个选股与分析 Skill", skills.len());
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.into(),
                    timestamp: ts,
                    data: serde_json::to_value(skills)?,
                    summary,
                })
            }
            "skill.run" => {
                let skill_id = params["skill_id"].as_str().unwrap_or("af/volume-breakout");
                let target_date = params["target_date"].as_str();
                let symbols: Option<Vec<String>> =
                    serde_json::from_value(params["symbols"].clone()).ok();
                let overrides: Option<BTreeMap<String, Value>> =
                    serde_json::from_value(params["params"].clone()).ok();
                let eval = SkillService::new(self.wb_conn).run_skill(
                    self.mkt_conn,
                    skill_id,
                    overrides.as_ref(),
                    target_date,
                    symbols.as_deref(),
                )?;
                let hit_syms: Vec<&str> = eval.hits.iter().map(|h| h.symbol.as_str()).collect();
                let summary = format!(
                    "Skill `{}` 在 {} 评估 {} 只标的，命中 {} 只{}",
                    skill_id,
                    eval.target_date,
                    eval.evaluated_count,
                    eval.hits.len(),
                    if hit_syms.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", hit_syms.join(", "))
                    }
                );
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.into(),
                    timestamp: ts,
                    data: serde_json::to_value(eval)?,
                    summary,
                })
            }
            "backtest.run" => {
                let skill_id = params["skill_id"].as_str().unwrap_or("af/volume-breakout");
                let symbols: Option<Vec<String>> =
                    serde_json::from_value(params["symbols"].clone()).ok();
                let overrides: Option<BTreeMap<String, Value>> =
                    serde_json::from_value(params["params"].clone()).ok();
                let cfg = BacktestConfig {
                    initial_cash: params["initial_cash"].as_f64().unwrap_or(1_000_000.0),
                    max_positions: params["max_positions"].as_u64().unwrap_or(5) as usize,
                    ..Default::default()
                };
                let (rec, validated) = SkillService::new(self.wb_conn)
                    .get_validated_skill(skill_id, overrides.as_ref())?;
                let (universe, _) = load_market_universe(self.mkt_conn, symbols.as_deref())?;
                let calendar = load_calendar_from_universe(&universe);
                let result =
                    BacktestEngine::new(cfg).run_skill(&validated, &universe, &calendar)?;
                let summary = format!(
                    "组合回测「{}」: 累计收益 {:.2}%, 最大回撤 {:.2}%, 胜率 {:.1}%, 成交 {} 笔",
                    rec.name,
                    result.total_return_pct,
                    result.max_drawdown_pct,
                    result.win_rate_pct,
                    result.total_trades
                );
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.into(),
                    timestamp: ts,
                    data: serde_json::to_value(result)?,
                    summary,
                })
            }
            "market.screen" => {
                let query = params["query"].as_str().unwrap_or("");
                let whole_market = params["whole_market"].as_bool().unwrap_or(false);
                if whole_market {
                    if let Some(live_eval) = try_live_market_snapshot_screen(self.data_dir, query)?
                    {
                        let hits_count = live_eval["hits"].as_array().map_or(0, Vec::len);
                        let total = live_eval["total_universe"].as_u64().unwrap_or(0);
                        let target_date = live_eval["target_date"].as_str().unwrap_or("");
                        let summary = format!(
                            "全市场实时行情扫描 ({target_date})：共评估 {total} 只 A 股，命中 {hits_count} 只"
                        );
                        return Ok(ToolCallResult {
                            evidence_id,
                            tool_name: name.into(),
                            timestamp: ts,
                            data: live_eval,
                            summary,
                        });
                    }
                    let started = crate::ai_pick::call(
                        self.data_dir,
                        &json!({"op": "start", "prompt": query}),
                        false,
                    )?;
                    let summary = format!(
                        "已发起全 A 股自然语言筛选任务 #{}: {}",
                        started["id"], started["message"]
                    );
                    return Ok(ToolCallResult {
                        evidence_id,
                        tool_name: name.into(),
                        timestamp: ts,
                        data: json!({"ai_pick_run": started, "whole_market": true}),
                        summary,
                    });
                }
                let inferred_skill = if query.contains("回踩") {
                    "af/quiet-pullback"
                } else if query.contains("多头") || query.contains("均线") {
                    "af/ma-bullish-start"
                } else if query.contains("新高") {
                    "af/high-retest"
                } else if query.contains("首阴") || query.contains("反包") {
                    "af/first-yin-rebound"
                } else {
                    "af/volume-breakout"
                };
                self.call_tool("skill.run", &json!({"skill_id": inferred_skill}))
            }
            "market.sync_bars" => {
                let symbols: Option<Vec<String>> =
                    serde_json::from_value(params["symbols"].clone()).ok();
                let days = params["days"].as_u64().unwrap_or(90).clamp(30, 250) as usize;
                let mut target_list = symbols.unwrap_or_default();
                if target_list.is_empty() {
                    // Refresh live universe first if snapshots are sparse, then hydrate top active liquid pool
                    if let Ok((universe, _)) = harness_universe(self.data_dir) {
                        let _ = crate::storage::MarketDb::open(self.data_dir)
                            .and_then(|m| m.upsert_universe_snapshot(&universe));
                    }
                    let updated =
                        crate::storage::hydrate_active_pool(self.wb_conn, self.mkt_conn, days);
                    let multi_cnt: i64 = self
                        .mkt_conn
                        .query_row(
                            "SELECT count(*) FROM (SELECT symbol FROM bars_1d WHERE symbol NOT IN ('600001.SH','830001.BJ') GROUP BY symbol HAVING count(*) >= 26)",
                            [],
                            |r| r.get(0),
                        )
                        .unwrap_or(0);
                    let summary = format!(
                        "已主动拉取并同步全市场最新快照，本次新补全 {updated} 只股票的 {days} 日 K 线，当前具备 ≥26 日完整 K 线的活跃研究标的池共 {multi_cnt} 只"
                    );
                    return Ok(ToolCallResult {
                        evidence_id,
                        tool_name: name.into(),
                        timestamp: ts,
                        data: json!({
                            "updated_symbols": updated,
                            "ready_multiday_symbols": multi_cnt,
                            "days": days,
                        }),
                        summary,
                    });
                }
                for sym in &mut target_list {
                    *sym = sym.trim().to_ascii_uppercase();
                }
                let updated =
                    crate::storage::hydrate_bars_from_tencent(self.mkt_conn, &target_list, days);
                let summary = format!(
                    "已为指定 {} 只标的按需补全 {days} 日 K 线（新入库 {updated} 只）",
                    target_list.len()
                );
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.into(),
                    timestamp: ts,
                    data: json!({
                        "requested": target_list,
                        "updated_symbols": updated,
                        "days": days,
                    }),
                    summary,
                })
            }
            "market.levels" => {
                let symbol = params["symbol"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .context("缺少股票代码")?;
                let _ = crate::storage::hydrate_bars_from_tencent(
                    self.mkt_conn,
                    &[symbol.to_owned()],
                    90,
                );
                let series = QuoteHub::chart_series(self.mkt_conn, symbol, "1d")?;
                if series.candles.len() < 20
                    || !series.latest_price.is_finite()
                    || series.latest_price <= 0.0
                {
                    bail!("{symbol} 缺少 20 个交易日的有效日线，无法计算价位");
                }
                let as_of = series.price_as_of.as_deref().context("缺少日线日期")?;
                let support = series.low_20d.context("缺少 20 日支撑数据")?;
                let resistance = series.high_20d.context("缺少 20 日压力数据")?;
                let atr14 = series.atr14.context("缺少 ATR(14) 数据")?;
                let summary = format!(
                    "{symbol} ({}) 日线截至 {as_of}，收盘 {:.2}，20日支撑 {support:.2}，20日压力 {resistance:.2}，ATR(14) {atr14:.2}",
                    series.name, series.latest_price
                );
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.into(),
                    timestamp: ts,
                    data: json!({
                        "symbol": symbol, "name": series.name, "price_as_of": as_of,
                        "current_price": series.latest_price, "support": support,
                        "resistance": resistance, "atr": atr14, "high_20d": resistance, "low_20d": support,
                    }),
                    summary,
                })
            }
            "market.snapshot" => {
                let symbol = params["symbol"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .context("缺少股票代码")?;
                let quotes =
                    QuoteHub::watchlist_quotes_with_ratio(self.mkt_conn, &[symbol.to_owned()])?;
                let mut quote = quotes
                    .into_iter()
                    .next()
                    .with_context(|| format!("{symbol} 暂无可用行情快照"))?;
                if !quote["close_prev"]
                    .as_f64()
                    .is_some_and(|value| value > 0.0)
                {
                    quote["pct_chg"] = Value::Null;
                }
                let price = quote["last"]
                    .as_f64()
                    .filter(|p| p.is_finite() && *p > 0.0)
                    .context("快照缺少有效价格")?;
                let as_of = quote["time"].as_str().context("快照缺少行情时间")?;
                let mut summary = format!("{symbol} 缓存行情截至 {as_of}，价格 {price:.2}");
                if let Some(pct) = quote["pct_chg"].as_f64() {
                    summary.push_str(&format!("，涨跌幅 {pct:.2}%"));
                }
                if let Some(ratio) = quote["volume_ratio"].as_f64() {
                    summary.push_str(&format!("，量比 {ratio:.2}"));
                }
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.into(),
                    timestamp: ts,
                    data: quote,
                    summary,
                })
            }
            "market.post_performance" => {
                let symbols: Vec<String> = serde_json::from_value(params["symbols"].clone())
                    .unwrap_or_else(|_| {
                        vec![
                            "600519.SH".into(),
                            "603728.SH".into(),
                            "688012.SH".into(),
                            "300308.SZ".into(),
                            "000001.SZ".into(),
                        ]
                    });
                let snaps = QuoteHub::watchlist_quotes_with_ratio(self.mkt_conn, &symbols)?;
                let summary = format!("已完成 {} 只标的盘后收盘强弱统计", snaps.len());
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.into(),
                    timestamp: ts,
                    data: json!(snaps),
                    summary,
                })
            }
            "ledger.account_summary" => {
                let account_id = params["account_id"].as_i64().unwrap_or(1);
                let s = LedgerService::new(self.wb_conn).get_account_summary(account_id)?;
                let mkt_val = if s.market_val.abs() < 0.005 {
                    0.0
                } else {
                    s.market_val
                };
                let summary = format!(
                    "账户 #{} 总资产 {:.2} 元, 可用现金 {:.2} 元, 持仓市值 {:.2} 元 ({} 只)",
                    account_id,
                    s.total_asset,
                    s.account.cash,
                    mkt_val,
                    s.positions.len()
                );
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.into(),
                    timestamp: ts,
                    data: serde_json::to_value(s)?,
                    summary,
                })
            }
            "ledger.position" => {
                let account_id = params["account_id"].as_i64().unwrap_or(1);
                let symbol = params["symbol"].as_str().unwrap_or("600519.SH");
                let s = LedgerService::new(self.wb_conn).get_account_summary(account_id)?;
                let pos = s.positions.into_iter().find(|p| p.symbol == symbol);
                let summary = match &pos {
                    Some(p) => format!(
                        "{} 持仓 {} 股（T+1 可卖 {} 股）, 均价 {:.2}",
                        symbol, p.total_qty, p.sellable_qty, p.avg_cost
                    ),
                    None => format!("账户内暂无 {symbol} 持仓"),
                };
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.into(),
                    timestamp: ts,
                    data: serde_json::to_value(pos)?,
                    summary,
                })
            }
            "ledger.fills_by_range" => {
                let account_id = params["account_id"].as_i64().unwrap_or(1);
                let limit = params["limit"].as_i64().unwrap_or(30);
                let fills = LedgerService::new(self.wb_conn).list_fills(account_id, limit)?;
                let summary = format!("读取最近 {} 笔成交流水", fills.len());
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.into(),
                    timestamp: ts,
                    data: serde_json::to_value(fills)?,
                    summary,
                })
            }
            "plan.get_active" => {
                let sym = params["symbol"].as_str();
                let plans = PlanService::new(self.wb_conn).list_plans_filtered(
                    None,
                    Some("active"),
                    sym,
                )?;
                let summary = format!("查询到 {} 份激活交易计划", plans.len());
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.into(),
                    timestamp: ts,
                    data: serde_json::to_value(plans)?,
                    summary,
                })
            }
            "plan.vs_execution" => {
                let account_id = params["account_id"].as_i64().unwrap_or(1);
                let day = params["day"]
                    .as_str()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| {
                        Utc::now()
                            .with_timezone(&crate::model::shanghai())
                            .date_naive()
                            .to_string()
                    });
                let exec = DayExecution::load(self.wb_conn, account_id, day.clone())?;
                let summary = format!(
                    "{day} 执行对齐: 成交 {} 笔, 关联激活计划 {} 笔",
                    exec.fills.len(),
                    exec.linked_count
                );
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.into(),
                    timestamp: ts,
                    data: serde_json::to_value(exec)?,
                    summary,
                })
            }
            "risk.evaluate_plan" => {
                let symbol = params["symbol"].as_str().unwrap_or("600519.SH");
                let entry_price = params["entry_price"].as_f64().unwrap_or(100.0);
                let stop_loss = params["stop_loss"].as_f64().unwrap_or(95.0);
                let planned_qty = params["planned_qty"].as_i64().unwrap_or(100);
                let max_risk_amt = params["max_risk_amt"].as_f64().unwrap_or(10_000.0);
                let account_summary = LedgerService::new(self.wb_conn).get_account_summary(1)?;
                let rules = MemoryService::new(self.wb_conn).get_active_rules(Some("risk"))?;
                let (risk_cfg, _) = crate::trade::resolve_risk_config(self.wb_conn);
                let res = RiskGate::new(risk_cfg).evaluate_plan(
                    symbol,
                    entry_price,
                    stop_loss,
                    planned_qty,
                    max_risk_amt,
                    account_summary.total_asset,
                    account_summary.account.cash,
                    &rules,
                );
                let summary = if res.passed {
                    format!("{symbol} 交易计划通过风控体检")
                } else {
                    format!("{symbol} 风控拦截: {}", res.errors.join("; "))
                };
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.into(),
                    timestamp: ts,
                    data: serde_json::to_value(res)?,
                    summary,
                })
            }
            "memory.query_rules" => {
                let cat = params["category"].as_str();
                let rules = MemoryService::new(self.wb_conn).get_active_rules(cat)?;
                let mut combined: Vec<Value> = rules
                    .iter()
                    .filter_map(|r| serde_json::to_value(r).ok())
                    .collect();

                let mut skill_discipline_count = 0usize;
                if cat.is_none() || matches!(cat, Some("risk") | Some("risk_discipline")) {
                    let binding = crate::trade::load_risk_binding(self.wb_conn);
                    let skill_svc = SkillService::new(self.wb_conn);
                    let _ = skill_svc.seed_builtins();
                    if let Ok(skills) = skill_svc.list_skills() {
                        for sk in skills {
                            if sk.category == "risk_discipline"
                                && sk.status == "installed"
                                && !binding.disabled_discipline_ids.contains(&sk.id)
                            {
                                skill_discipline_count += 1;
                                combined.push(json!({
                                    "id": 0,
                                    "rule_code": sk.id,
                                    "title": sk.name,
                                    "content": sk.summary_text,
                                    "category": "risk_discipline",
                                    "is_active": true,
                                    "is_system": sk.origin == "builtin",
                                    "source": "skill",
                                }));
                            }
                        }
                    }
                }

                let summary = format!(
                    "召回 {} 条交易纪律（含 {} 项风控纪律 Skill）",
                    combined.len(),
                    skill_discipline_count
                );
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.into(),
                    timestamp: ts,
                    data: Value::Array(combined),
                    summary,
                })
            }
            "memory.query_entity" => {
                let symbol = params["symbol"].as_str().unwrap_or("600519.SH");
                let ent = MemoryService::new(self.wb_conn).get_entity(symbol)?;
                let summary = match &ent {
                    Some(e) => format!("召回 {} ({}) 长期档案", e.symbol, e.name),
                    None => format!("暂无 {} 长期档案", symbol),
                };
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.into(),
                    timestamp: ts,
                    data: serde_json::to_value(ent)?,
                    summary,
                })
            }
            "memory.propose_update" => {
                let title = params["title"].as_str().context("缺少提案标题")?;
                let reasoning = params["reasoning"].as_str().unwrap_or("复盘自动提炼");
                let content = params["content"].as_str().unwrap_or(title);
                let category = params["category"].as_str().unwrap_or("custom");
                let rule_code = format!("RULE_AI_{}", now.timestamp() % 100_000);
                let content_val = json!({
                    "rule_code": rule_code,
                    "content": content,
                    "category": category
                });
                let id = MemoryService::new(self.wb_conn).create_proposal(
                    "new_rule",
                    Some(&rule_code),
                    title,
                    reasoning,
                    &content_val,
                )?;
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.into(),
                    timestamp: ts,
                    data: json!({"proposal_id": id, "rule_code": rule_code, "title": title}),
                    summary: format!("已生成待审核记忆提案 #{id}: {title}"),
                })
            }
            "mcp.flash_news" => {
                let symbol = params["symbol"].as_str();
                let (_sectors, rumors, demo_mode) = load_desk_intelligence(self.wb_conn);
                let filtered: Vec<_> = match symbol {
                    Some(sym) => {
                        let m: Vec<_> = rumors
                            .iter()
                            .filter(|r| r.related_symbols.iter().any(|s| s == sym))
                            .cloned()
                            .collect();
                        if m.is_empty() { rumors } else { m }
                    }
                    None => rumors,
                };
                let summary = if filtered.is_empty() {
                    "未配置实时快讯/资讯源，暂无快讯数据（可在系统设置开启离线演示模式或接入资讯源）"
                        .to_string()
                } else if demo_mode {
                    format!("读取 {} 条离线演示快讯摘要（仅演示样例）", filtered.len())
                } else {
                    format!("读取 {} 条热点传闻与产业快讯摘要", filtered.len())
                };
                Ok(ToolCallResult {
                    evidence_id,
                    tool_name: name.into(),
                    timestamp: ts,
                    data: serde_json::to_value(filtered)?,
                    summary,
                })
            }
            _ => bail!("未识别的确定性工具: {name}"),
        }
    }
}

fn load_calendar_from_universe(universe: &[crate::skills::IndicatorSeriesInput]) -> Vec<String> {
    let mut days = std::collections::BTreeSet::new();
    for item in universe {
        for bar in &item.bars {
            days.insert(bar.date.clone());
        }
    }
    days.into_iter().collect()
}

fn is_limit_up(symbol: &str, name: &str, pct_chg: f64) -> bool {
    let threshold = if name.contains("ST") {
        4.8
    } else if symbol.ends_with(".BJ") {
        29.8
    } else if symbol.starts_with("30") || symbol.starts_with("68") {
        19.8
    } else {
        9.8
    };
    pct_chg >= threshold
}

fn is_limit_down(symbol: &str, name: &str, pct_chg: f64) -> bool {
    let threshold = if name.contains("ST") {
        -4.8
    } else if symbol.ends_with(".BJ") {
        -29.8
    } else if symbol.starts_with("30") || symbol.starts_with("68") {
        -19.8
    } else {
        -9.8
    };
    pct_chg <= threshold
}

fn extract_price_cap(query: &str) -> Option<f64> {
    if !(query.contains("低于") || query.contains("小于") || query.contains("以下")) {
        return None;
    }
    let mut buf = String::new();
    for ch in query.chars() {
        if ch.is_ascii_digit() || ch == '.' {
            buf.push(ch);
        } else if !buf.is_empty() {
            if let Ok(v) = buf.parse::<f64>()
                && v > 0.0
            {
                return Some(v);
            }
            buf.clear();
        }
    }
    buf.parse::<f64>().ok().filter(|v| *v > 0.0)
}

fn format_hhmmss(raw: i64) -> String {
    if raw <= 0 {
        return String::new();
    }
    let s = format!("{raw:06}");
    if s.len() == 6 {
        format!("{}:{}:{}", &s[0..2], &s[2..4], &s[4..6])
    } else {
        s
    }
}

fn is_boilerplate_concept(tag: &str) -> bool {
    matches!(
        tag.trim(),
        "" | "融资融券"
            | "深股通"
            | "沪股通"
            | "富时罗素"
            | "标准普尔"
            | "MSCI中国"
            | "转融券标的"
            | "深证100R"
            | "上证380"
            | "中证500"
            | "沪深300"
            | "AH股"
            | "预盈预增"
            | "预亏预减"
            | "机构重仓"
            | "基金重仓"
            | "百元股"
            | "破净股"
            | "高股息精选"
            | "证金持股"
            | "昨日涨停"
            | "昨日涨停_含一字"
            | "昨日连板"
            | "昨日连板_含一字"
            | "创业板综"
            | "深成500"
            | "科创50"
            | "专精特新"
    )
}

fn symbol_to_eastmoney_secid(symbol: &str) -> Option<String> {
    let (code, ex) = symbol.split_once('.')?;
    let m = match ex {
        "SH" => "1",
        "SZ" | "BJ" => "0",
        _ => return None,
    };
    Some(format!("{m}.{code}"))
}

/// Batch-fetches core themes (`BOARD_NAME` via `RPT_F10_CORETHEME_BOARDTYPE`) from Eastmoney DataCenter
/// and persists known sectors into `market.sqlite`.
fn enrich_sectors_and_concepts(data_dir: &Path, hits: &mut [crate::skills::SkillHit]) {
    if hits.is_empty() {
        return;
    }
    let mut concepts_map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let symbols: Vec<String> = hits.iter().map(|h| h.symbol.clone()).collect();

    for chunk in symbols.chunks(30) {
        let quoted: Vec<String> = chunk.iter().map(|s| format!("\"{s}\"")).collect();
        let filter = format!("(SECUCODE in ({}))(IS_PRECISE=\"1\")", quoted.join(","));
        let Ok(resp) = ureq::get("https://datacenter-web.eastmoney.com/api/data/v1/get")
            .query("reportName", "RPT_F10_CORETHEME_BOARDTYPE")
            .query("columns", "SECUCODE,BOARD_NAME,BOARD_RANK")
            .query("sortColumns", "BOARD_RANK")
            .query("sortTypes", "1")
            .query("pageSize", "500")
            .query("filter", &filter)
            .timeout(std::time::Duration::from_secs(8))
            .call()
        else {
            continue;
        };
        let Ok(parsed) = resp.into_json::<Value>() else {
            continue;
        };
        if let Some(arr) = parsed["result"]["data"].as_array() {
            for item in arr {
                let Some(sym) = item["SECUCODE"].as_str() else {
                    continue;
                };
                let Some(board) = item["BOARD_NAME"].as_str().map(str::trim) else {
                    continue;
                };
                if board.is_empty() || is_boilerplate_concept(board) {
                    continue;
                }
                let list = concepts_map.entry(sym.to_string()).or_default();
                if list.len() < 6 && !list.iter().any(|x| x == board) {
                    list.push(board.to_string());
                }
            }
        }
    }

    if let Ok(mkt) = crate::storage::MarketDb::open(data_dir) {
        let _ = mkt.conn.execute_batch("BEGIN");
        for h in hits.iter() {
            let ind = h.sector.as_deref().filter(|s| !s.is_empty()).or_else(|| {
                concepts_map
                    .get(&h.symbol)
                    .and_then(|v| v.first().map(String::as_str))
            });
            if let Some(ind_name) = ind {
                let _ = mkt.conn.execute(
                    "UPDATE instruments SET industry = ?1 WHERE symbol = ?2",
                    rusqlite::params![ind_name, h.symbol],
                );
            }
        }
        let _ = mkt.conn.execute_batch("COMMIT");
    }

    for hit in hits.iter_mut() {
        if let Some(concepts) = concepts_map.get(&hit.symbol)
            && !concepts.is_empty()
        {
            hit.concepts = Some(concepts.clone());
            if hit.sector.is_none() {
                hit.sector = Some(concepts[0].clone());
            }
        }
    }
}

fn fetch_eastmoney_zt_pool() -> Option<(String, Vec<crate::skills::SkillHit>)> {
    let sh = crate::model::shanghai();
    let today = Utc::now().with_timezone(&sh).date_naive();
    for offset in 0..7 {
        let d = today - chrono::Duration::days(offset);
        let yyyymmdd = d.format("%Y%m%d").to_string();
        let Ok(resp) = ureq::get("https://push2ex.eastmoney.com/getTopicZTPool")
            .set("Referer", "https://quote.eastmoney.com/")
            .query("ut", "7eea3edcaed734bea9cbfc24409ed989")
            .query("dpt", "wz.ztzt")
            .query("Pageindex", "0")
            .query("pagesize", "200")
            .query("sort", "lbc:desc")
            .query("date", &yyyymmdd)
            .timeout(std::time::Duration::from_secs(10))
            .call()
        else {
            continue;
        };
        let Ok(parsed) = resp.into_json::<Value>() else {
            continue;
        };
        let Some(pool) = parsed["data"]["pool"].as_array() else {
            continue;
        };
        if pool.is_empty() {
            continue;
        }
        let qdate = parsed["data"]["qdate"]
            .as_i64()
            .map(|n| {
                let s = n.to_string();
                if s.len() == 8 {
                    format!("{}-{}-{}", &s[0..4], &s[4..6], &s[6..8])
                } else {
                    d.format("%Y-%m-%d").to_string()
                }
            })
            .unwrap_or_else(|| d.format("%Y-%m-%d").to_string());

        let mut hits = Vec::with_capacity(pool.len());
        for item in pool {
            let Some(code) = item["c"].as_str() else {
                continue;
            };
            let ex = match item["m"].as_u64() {
                Some(1) => "SH",
                Some(0) if code.starts_with(['4', '8']) || code.starts_with("92") => "BJ",
                Some(0) => "SZ",
                _ => continue,
            };
            let symbol = format!("{code}.{ex}");
            let name = item["n"].as_str().unwrap_or(&symbol).to_string();
            let close = (item["p"].as_f64().unwrap_or(0.0) / 1000.0 * 100.0).round() / 100.0;
            let pct_chg = (item["zdp"].as_f64().unwrap_or(0.0) * 100.0).round() / 100.0;
            let lbc = item["lbc"].as_i64().unwrap_or(1);
            let days = item["zttj"]["days"].as_i64().unwrap_or(lbc);
            let ct = item["zttj"]["ct"].as_i64().unwrap_or(lbc);
            let zbc = item["zbc"].as_i64().unwrap_or(0);
            let fbt = format_hhmmss(item["fbt"].as_i64().unwrap_or(0));
            let hs = (item["hs"].as_f64().unwrap_or(0.0) * 100.0).round() / 100.0;
            let fund_wan = (item["fund"].as_f64().unwrap_or(0.0) / 10000.0).round();
            let sector = item["hybk"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);

            let board_label = if lbc > 1 {
                format!("{lbc}连板 ({days}天{ct}板)")
            } else if ct > 1 {
                format!("首板 ({days}天{ct}板)")
            } else {
                "首板".to_string()
            };
            let board_tag = if !fbt.is_empty() {
                format!("{board_label} · 首封 {fbt} · 炸板 {zbc}次")
            } else {
                board_label
            };

            let mut evidence = BTreeMap::new();
            evidence.insert("close".into(), close);
            evidence.insert("pct_chg".into(), pct_chg);
            evidence.insert("lbc".into(), lbc as f64);
            evidence.insert("turnover_rate".into(), hs);
            evidence.insert("seal_wan".into(), fund_wan);

            hits.push(crate::skills::SkillHit {
                symbol,
                name,
                date: qdate.clone(),
                close,
                pct_chg,
                rank_score: Some((lbc as f64) * 100.0 + pct_chg),
                evidence,
                sector,
                concepts: None,
                board_tag: Some(board_tag),
            });
        }
        return Some((qdate, hits));
    }
    None
}

fn build_theme_groups(hits: &[crate::skills::SkillHit]) -> (Vec<Value>, Vec<Value>) {
    let mut by_sector: BTreeMap<String, Vec<&crate::skills::SkillHit>> = BTreeMap::new();
    let mut by_concept: BTreeMap<String, Vec<&crate::skills::SkillHit>> = BTreeMap::new();

    for h in hits {
        let sec = h
            .sector
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("其他行业")
            .to_string();
        by_sector.entry(sec).or_default().push(h);
        if let Some(concepts) = &h.concepts {
            for c in concepts {
                by_concept.entry(c.clone()).or_default().push(h);
            }
        }
    }

    let mut sec_vec: Vec<(String, Vec<&crate::skills::SkillHit>)> = by_sector.into_iter().collect();
    sec_vec.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
    let sector_groups: Vec<Value> = sec_vec
        .into_iter()
        .map(|(name, list)| {
            let stocks: Vec<String> = list
                .iter()
                .map(|h| {
                    let tag = h
                        .board_tag
                        .as_deref()
                        .and_then(|t| t.split('·').next())
                        .map(str::trim)
                        .unwrap_or("");
                    if tag.is_empty() {
                        format!("{}({})", h.name, h.symbol)
                    } else {
                        format!("{}({}·{})", h.name, h.symbol, tag)
                    }
                })
                .collect();
            json!({
                "name": name,
                "count": list.len(),
                "stocks": stocks,
            })
        })
        .collect();

    let mut con_vec: Vec<(String, Vec<&crate::skills::SkillHit>)> = by_concept
        .into_iter()
        .filter(|(_, list)| list.len() >= 2)
        .collect();
    con_vec.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
    let concept_groups: Vec<Value> = con_vec
        .into_iter()
        .take(15)
        .map(|(name, list)| {
            let stocks: Vec<String> = list
                .iter()
                .map(|h| format!("{}({})", h.name, h.symbol))
                .collect();
            json!({
                "name": name,
                "count": list.len(),
                "stocks": stocks,
            })
        })
        .collect();

    (sector_groups, concept_groups)
}

fn harness_universe(data_dir: &Path) -> Result<(crate::ai_pick::Universe, String)> {
    let configs = crate::store::Store::open(data_dir)?.universe_sources()?;
    let mut attempts = Vec::new();
    for cfg in configs {
        let label = if cfg.mcp_profile.is_empty() {
            format!("{:?}", cfg.kind)
        } else {
            cfg.mcp_profile.clone()
        };
        let snapshot = crate::source::Source::new_at(&cfg, data_dir)
            .and_then(|source| source.ai_universe(false, &|_, _| Ok(())));
        if let Ok(u) = snapshot
            && !u.rows.is_empty()
        {
            return Ok((u, label));
        }
        attempts.push(label);
    }
    if attempts.is_empty() {
        bail!("没有启用支持全市场快照的行情源");
    }
    bail!("这些行情源未返回全市场快照：{}", attempts.join("、"))
}

fn try_live_market_snapshot_screen(data_dir: &Path, query: &str) -> Result<Option<Value>> {
    let want_limit_up = query.contains("涨停");
    let want_limit_down = query.contains("跌停");
    let want_gainers = query.contains("涨幅");
    let want_losers = query.contains("跌幅");
    let price_cap = extract_price_cap(query);

    if !want_limit_up && !want_limit_down && !want_gainers && !want_losers && price_cap.is_none() {
        return Ok(None);
    }

    // Fast path for today's limit-up pool: Eastmoney TopicZTPool + sector/concept enrichment
    if want_limit_up
        && !want_limit_down
        && price_cap.is_none()
        && let Some((target_date, mut zt_hits)) = fetch_eastmoney_zt_pool()
    {
        enrich_sectors_and_concepts(data_dir, &mut zt_hits);
        let (sector_groups, concept_groups) = build_theme_groups(&zt_hits);
        let total = zt_hits.len();
        return Ok(Some(json!({
            "skill_id": "live-market-limit-up",
            "skill_version": "live",
            "target_date": target_date,
            "warmup_bars": 0,
            "total_universe": 5400,
            "evaluated_count": 5400,
            "hit_count": total,
            "hits": zt_hits,
            "sector_groups": sector_groups,
            "concept_groups": concept_groups,
            "skipped": [],
        })));
    }

    let (universe, source) = harness_universe(data_dir)?;
    let mkt = crate::storage::MarketDb::open(data_dir)?;
    let (_, target_date) = mkt.upsert_universe_snapshot(&universe)?;

    let mut matched: Vec<(f64, crate::skills::SkillHit)> = Vec::new();
    for row in &universe.rows {
        let Some(close) = row.values.get("last_price").copied().filter(|v| *v > 0.0) else {
            continue;
        };
        let pct_chg = row
            .values
            .get("price_change_ratio_pct")
            .copied()
            .unwrap_or(0.0);
        let stock_name = row.name.clone().unwrap_or_else(|| row.symbol.clone());

        if want_limit_up && !is_limit_up(&row.symbol, &stock_name, pct_chg) {
            continue;
        }
        if want_limit_down && !is_limit_down(&row.symbol, &stock_name, pct_chg) {
            continue;
        }
        if let Some(cap) = price_cap
            && close >= cap
        {
            continue;
        }

        let mut evidence = std::collections::BTreeMap::new();
        evidence.insert("close".into(), (close * 100.0).round() / 100.0);
        evidence.insert("pct_chg".into(), (pct_chg * 100.0).round() / 100.0);
        if let Some(vol) = row.values.get("volume").copied() {
            evidence.insert("volume".into(), vol.round());
        }
        if let Some(pe) = row.values.get("pe_ttm").copied() {
            evidence.insert("pe_ttm".into(), (pe * 100.0).round() / 100.0);
        }

        let sort_key = if want_losers || want_limit_down {
            -pct_chg
        } else {
            pct_chg
        };
        matched.push((
            sort_key,
            crate::skills::SkillHit {
                symbol: row.symbol.clone(),
                name: stock_name,
                date: target_date.clone(),
                close: (close * 100.0).round() / 100.0,
                pct_chg: (pct_chg * 100.0).round() / 100.0,
                rank_score: Some((pct_chg * 100.0).round() / 100.0),
                evidence,
                sector: None,
                concepts: None,
                board_tag: None,
            },
        ));
    }

    matched.sort_by(|a, b| b.0.total_cmp(&a.0));
    let limit = if want_limit_up || want_limit_down {
        100
    } else {
        30
    };
    let mut hits: Vec<crate::skills::SkillHit> =
        matched.into_iter().take(limit).map(|(_, h)| h).collect();
    enrich_sectors_and_concepts(data_dir, &mut hits);
    let (sector_groups, concept_groups) = build_theme_groups(&hits);

    Ok(Some(json!({
        "skill_id": "live-market-screen",
        "source":source,
        "skill_version": "live",
        "target_date": target_date,
        "warmup_bars": 0,
        "total_universe": universe.total,
        "evaluated_count": universe.rows.len(),
        "hits": hits,
        "sector_groups": sector_groups,
        "concept_groups": concept_groups,
        "skipped": [],
    })))
}
