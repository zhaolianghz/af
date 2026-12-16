use crate::ai::gateway::{ChatMessage, GatewayModeTier, LlmConfig, LlmGateway};
use crate::ai::jev::JevQuestion;
use crate::ai::tools::{ToolCallResult, ToolRegistry};
use crate::market::flows::leaders::{self, IndustryContext, LeaderRequest};
use crate::market::flows::{self, FlowRequest};
use crate::memory::MemoryService;
use crate::skills::SkillService;
use crate::trade::calculate_position_size;
use anyhow::{Context, Result};
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeMode {
    Harness,
    Planner,
    Watcher,
    Reviewer,
}

impl RuntimeMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Harness => "harness",
            Self::Planner => "planner",
            Self::Watcher => "watcher",
            Self::Reviewer => "reviewer",
        }
    }

    pub fn tier(&self) -> GatewayModeTier {
        match self {
            Self::Watcher => GatewayModeTier::Fast,
            Self::Harness | Self::Planner | Self::Reviewer => GatewayModeTier::Strong,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HarnessPhaseEvent {
    pub id: String,
    pub kind: String, // "intent" | "context" | "decision" | "tool_start" | "tool_done" | "thinking"
    pub title: String,
    pub detail: String,
    pub status: String, // "running" | "done"
    pub timestamp: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HarnessArtifact {
    pub kind: String, // "candidates" | "backtest_ab" | "whole_market" | "plan_draft" | "watcher_card" | "review_report"
    pub title: String,
    pub payload: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skill_draft: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HarnessReply {
    pub thread_id: String,
    pub step_id: String,
    pub mode: String,
    pub model_used: String,
    pub summary: String,
    pub tool_traces: Vec<ToolCallResult>,
    pub evidence_ids: Vec<String>,
    pub artifacts: Vec<HarnessArtifact>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub phases: Vec<HarnessPhaseEvent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jev_routing: Option<Value>,
}

pub struct AgentRuntime<'a> {
    pub wb_conn: &'a Connection,
    pub mkt_conn: &'a Connection,
    pub data_dir: &'a Path,
    pub gateway: LlmGateway,
    pub cancel_flag: Arc<AtomicBool>,
}

impl<'a> AgentRuntime<'a> {
    pub fn new(
        wb_conn: &'a Connection,
        mkt_conn: &'a Connection,
        data_dir: &'a Path,
        config: LlmConfig,
    ) -> Self {
        Self {
            wb_conn,
            mkt_conn,
            data_dir,
            gateway: LlmGateway::new(config),
            cancel_flag: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn with_cancel(mut self, flag: Arc<AtomicBool>) -> Self {
        self.cancel_flag = flag;
        self
    }

    pub fn run_harness(
        &mut self,
        thread_id: &str,
        prompt: &str,
        skill_id: Option<&str>,
        pool_symbols: Option<&[String]>,
        whole_market: bool,
        on_trace: Option<&dyn Fn(&ToolCallResult)>,
    ) -> Result<HarnessReply> {
        self.run_harness_with_phases(
            thread_id,
            prompt,
            skill_id,
            pool_symbols,
            whole_market,
            on_trace,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn run_harness_with_phases(
        &mut self,
        thread_id: &str,
        prompt: &str,
        skill_id: Option<&str>,
        pool_symbols: Option<&[String]>,
        whole_market: bool,
        on_trace: Option<&dyn Fn(&ToolCallResult)>,
        on_phase: Option<&dyn Fn(&HarnessPhaseEvent)>,
    ) -> Result<HarnessReply> {
        let now = Utc::now().to_rfc3339();
        let tools_reg = ToolRegistry::new(self.wb_conn, self.mkt_conn, self.data_dir);
        let mut traces: Vec<ToolCallResult> = Vec::new();
        let mut artifacts: Vec<HarnessArtifact> = Vec::new();
        let mut phases: Vec<HarnessPhaseEvent> = Vec::new();
        let mut emit_phase = |id: &str, kind: &str, title: &str, detail: &str, status: &str| {
            let ev = HarnessPhaseEvent {
                id: id.to_string(),
                kind: kind.to_string(),
                title: title.to_string(),
                detail: detail.to_string(),
                status: status.to_string(),
                timestamp: Utc::now().to_rfc3339(),
            };
            if let Some(pos) = phases.iter().position(|p| p.id == id) {
                phases[pos] = ev.clone();
            } else {
                phases.push(ev.clone());
            }
            if let Some(cb) = on_phase {
                cb(&ev);
            }
        };

        // Load multi-turn thread history + latest candidate pool BEFORE inserting this prompt
        let (prior_msgs, prior_candidates_payload, prior_flow) =
            self.load_thread_context(thread_id);
        let prior_turn_count = prior_msgs.len();
        let prior_hits_count = prior_candidates_payload
            .as_ref()
            .and_then(|p| p["hits"].as_array())
            .map_or(0, Vec::len);

        emit_phase(
            "ph_intent",
            "intent",
            "意图识别与任务拆解",
            &format!(
                "正在分析研究指令：「{}」",
                prompt.chars().take(48).collect::<String>()
            ),
            "running",
        );

        // Record user message step
        self.ensure_thread(thread_id, prompt, whole_market)?;
        let user_step_id = format!("stp_u_{}", Utc::now().timestamp_micros());
        let _ = self.wb_conn.execute(
            "INSERT INTO harness_steps (id, thread_id, role, mode, content, created_at)
             VALUES (?1, ?2, 'user', 'harness', ?3, ?4)",
            params![user_step_id, thread_id, prompt, now],
        );

        let inline_skill = resolve_inline_skill_invocation(self.wb_conn, prompt, skill_id);
        let skill_id = inline_skill.as_deref().or(skill_id);
        let whole_market = whole_market || prompt.contains("/screen") || prompt.contains("@全市场");

        let mut model_used = "deterministic-rust-engine".to_string();
        let mut llm_narrative = String::new();
        let mut jev_routing_meta: Option<Value> = None;
        let mut jev_skill: Option<String> = None;
        let mut jev_whole_market = false;
        let mut jev_ab_backtest = false;
        let mut should_run_llm_react = true;

        let today = Utc::now()
            .with_timezone(&crate::model::shanghai())
            .date_naive();
        let previous_industry = self.wb_conn.query_row(
            "SELECT c.context_json,h.content FROM harness_industry_context c JOIN harness_steps h ON h.id=c.step_id
             WHERE h.id=(SELECT id FROM harness_steps WHERE thread_id=?1 AND role='assistant' ORDER BY rowid DESC LIMIT 1)",
            [thread_id], |r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).optional()?
            .and_then(|(raw,content)|{
                let mut ctx:IndustryContext=serde_json::from_str(&raw).ok()?;
                ctx.restore_shown(&content);
                Some(ctx)
            });
        let explain_label = skill_id.is_none() && leaders::label_question(prompt);
        let continue_candidate_pool = prior_hits_count > 0
            && previous_industry.is_none()
            && prior_flow.is_none()
            && leaders::refers_to_focus(prompt);
        let leader_request = (skill_id.is_none() && !continue_candidate_pool)
            .then(|| {
                LeaderRequest::detect(
                    prompt,
                    previous_industry.as_ref(),
                    prior_flow.as_ref(),
                    today,
                )
            })
            .flatten();
        let mut next_industry = None;
        let mut flow_request = skill_id
            .is_none()
            .then(|| FlowRequest::detect(prompt, prior_flow.as_ref(), today))
            .flatten();
        if let Some(req) = &mut flow_request
            && self.mkt_conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM instruments WHERE length(name) >= 2 AND instr(?1,name)>0)",
                [prompt], |r| r.get::<_, bool>(0)).unwrap_or(false) {
            req.limitation = Some("这个问题提到了具体证券。当前资金流工具覆盖沪深大盘和行业排行；个股需要按证券代码查询逐日资金流。可查东方财富个股资金流：https://data.eastmoney.com/zjlx/detail.html".into());
        }

        let is_report = super::report::matches(prompt);
        if !is_report
            && flow_request.is_none()
            && leader_request.is_none()
            && !explain_label
            && self.gateway.is_jev_ready()
            && self.gateway.config.jev.use_in_routing
            && !self.cancel_flag.load(Ordering::Relaxed)
            && let Some((meta, skill_opt, wm, ab, escalate)) =
                self.route_harness_with_jev(prompt, skill_id, whole_market)
        {
            model_used = format!(
                "jev:{}",
                meta["model"]
                    .as_str()
                    .unwrap_or(&self.gateway.config.jev.model)
            );
            jev_routing_meta = Some(meta);
            jev_skill = skill_opt;
            jev_whole_market = wm;
            jev_ab_backtest = ab;
            should_run_llm_react = escalate;
        }

        let is_followup_pick = skill_id.is_none()
            && !whole_market
            && prior_hits_count > 0
            && !prompt.contains("回测")
            && !prompt.contains("对比")
            && !prompt.contains("/ab")
            && !prompt.contains(".SZ")
            && !prompt.contains(".SH")
            && !prompt.contains(".BJ")
            && !prompt.contains("全市场")
            && !prompt.contains("重新扫")
            && (prompt.contains("这些")
                || prompt.contains("上面")
                || prompt.contains("刚才")
                || prompt.contains("其中")
                || prompt.contains("推荐")
                || prompt.contains("买哪")
                || prompt.contains("买入")
                || prompt.contains("明早")
                || prompt.contains("开盘")
                || prompt.contains("挑一")
                || prompt.contains("选一")
                || prompt.contains("龙头"));

        let market_wide_keyword = skill_id.is_none()
            && !is_followup_pick
            && !prompt.contains("回测")
            && !prompt.contains("对比")
            && (prompt.contains("全市场")
                || prompt.contains("全 A 股")
                || prompt.contains("涨停")
                || prompt.contains("跌停")
                || prompt.contains("涨幅")
                || prompt.contains("跌幅")
                || prompt.contains("股价"));
        let effective_whole_market =
            whole_market || (!is_followup_pick && (market_wide_keyword || jev_whole_market));

        let explicit_strategy_keyword = skill_id.is_some()
            || jev_skill.is_some()
            || prompt.contains("回测")
            || prompt.contains("对比")
            || prompt.contains("A/B")
            || prompt.contains("选股")
            || prompt.contains("筛选")
            || prompt.contains("策略")
            || prompt.contains("突破")
            || prompt.contains("回踩")
            || prompt.contains("多头")
            || prompt.contains("新高")
            || prompt.contains("首阴")
            || prompt.contains("反包");

        let intent_label = if is_report {
            "按研究问题组合财务数据和定投回测".to_string()
        } else if leader_request.is_some() {
            "识别为行业个股排名，核对成分与同日行情".to_string()
        } else if explain_label {
            "解释行业领涨标签口径".to_string()
        } else if flow_request.is_some() {
            "识别为市场资金流查询，按指定日期核对来源和指标口径".to_string()
        } else if is_followup_pick {
            format!("识别为「接续上下文精选标的」（基于上轮 {prior_hits_count} 只候选）")
        } else if effective_whole_market {
            "识别为「全市场实时扫描 & 板块题材分析」".to_string()
        } else if prompt.contains("对比") || prompt.contains("回测") || prompt.contains("A/B") {
            "识别为「策略执行与 A/B 组合回测对比」".to_string()
        } else if explicit_strategy_keyword {
            "识别为「确定性策略心法筛选与逻辑推演」".to_string()
        } else {
            "识别为「智能投研对话 / 自主规划工具」".to_string()
        };
        emit_phase("ph_intent", "intent", "意图识别完成", &intent_label, "done");

        emit_phase(
            "ph_context",
            "context",
            "读取上下文与交易约束",
            &if prior_turn_count > 0 || prior_hits_count > 0 {
                format!(
                    "已载入 {prior_turn_count} 条历史消息 · 上轮候选池 {prior_hits_count} 只标的"
                )
            } else {
                "新线程冷启动 · 已挂载本地确定性工具集与风控边界".to_string()
            },
            "done",
        );

        // Path 1: Follow-up selection on inherited candidates from previous turns ("在这些涨停股里推荐一只明早买入")
        if is_report {
            emit_phase(
                "ph_report",
                "tool_start",
                "生成个股研究报告",
                "核对证券、报告期与回测参数，读取公开数据",
                "running",
            );
            match super::report::generate(
                self.mkt_conn,
                self.data_dir,
                prompt,
                &mut self.gateway,
                self.wb_conn,
            ) {
                Ok(report) => {
                    if let Some(model) = report.model {
                        model_used = model;
                    }
                    llm_narrative = report.summary;
                    for trace in report.traces {
                        if let Some(cb) = on_trace {
                            cb(&trace);
                        }
                        traces.push(trace);
                    }
                    emit_phase(
                        "ph_report",
                        "tool_done",
                        "报告已生成",
                        &report.artifact.title,
                        "done",
                    );
                    artifacts.push(report.artifact);
                }
                Err(e) => {
                    llm_narrative = e.to_string();
                    emit_phase(
                        "ph_report",
                        "tool_done",
                        "请核对研究条件",
                        &llm_narrative,
                        "done",
                    );
                }
            }
        } else if explain_label {
            llm_narrative = leaders::LABEL_EXPLANATION.into();
            next_industry = previous_industry;
        } else if let Some(req) = leader_request {
            emit_phase(
                "ph_industry",
                "tool_start",
                "查询行业成分与个股排名",
                "正在查询名单并核对请求交易日的个股证据",
                "running",
            );
            let tr = tools_reg.industry_leaders(&req, previous_industry.as_ref());
            llm_narrative = tr.data["answer"]
                .as_str()
                .context("缺少排名结果")?
                .to_owned();
            next_industry = serde_json::from_value(tr.data["context"].clone()).ok();
            emit_phase(
                "ph_industry",
                "tool_done",
                "完成行业排名核对",
                &tr.summary,
                "done",
            );
            if let Some(cb) = on_trace {
                cb(&tr);
            }
            traces.push(tr);
        } else if let Some(req) = flow_request {
            if let Some(reason) = &req.limitation {
                llm_narrative = reason.clone();
            } else {
                emit_phase(
                    "ph_flow",
                    "tool_start",
                    "查询市场资金流",
                    "正在核对所问交易日的市场数据",
                    "running",
                );
                let tr = tools_reg.call_tool("market.fund_flow", &serde_json::to_value(req)?)?;
                llm_narrative = flows::render(&tr.data);
                next_industry = IndustryContext::from_flow(&tr.data);
                emit_phase(
                    "ph_flow",
                    "tool_done",
                    "完成资金流核对",
                    &tr.summary,
                    "done",
                );
                if let Some(cb) = on_trace {
                    cb(&tr);
                }
                traces.push(tr);
            }
        } else if is_followup_pick && let Some(ref prev_payload) = prior_candidates_payload {
            emit_phase(
                "ph_decision",
                "decision",
                "决策路径",
                &format!(
                    "接续上轮 {prior_hits_count} 只候选 → 量化打分初筛 Top3 → 读取20日支撑/ATR风控位与可用资金 → 综合抉择"
                ),
                "done",
            );

            let top_picks = rank_followup_candidates(prev_payload, 5);
            let top_syms: Vec<String> = top_picks
                .iter()
                .filter_map(|h| h["symbol"].as_str().map(str::to_string))
                .collect();

            let mut levels_data = Vec::new();
            for sym in top_syms.iter().take(3) {
                emit_phase(
                    "ph_tool_levels",
                    "tool_start",
                    "查询候选支撑阻力与ATR风控位",
                    &format!("正在调用 market.levels ({sym})…"),
                    "running",
                );
                if let Ok(tr) = tools_reg.call_tool("market.levels", &json!({"symbol": sym})) {
                    emit_phase(
                        "ph_tool_levels",
                        "tool_done",
                        "完成支撑阻力位评估",
                        &tr.summary,
                        "done",
                    );
                    if let Some(cb) = on_trace {
                        cb(&tr);
                    }
                    levels_data.push(tr.data.clone());
                    traces.push(tr);
                }
            }

            emit_phase(
                "ph_tool_acct",
                "tool_start",
                "核对账户现金与交易纪律",
                "正在调用 ledger.account_summary 与 memory.query_rules…",
                "running",
            );
            let acct_trace =
                tools_reg.call_tool("ledger.account_summary", &json!({"account_id": 1}))?;
            if let Some(cb) = on_trace {
                cb(&acct_trace);
            }
            traces.push(acct_trace.clone());
            let rules_trace = tools_reg.call_tool("memory.query_rules", &json!({}))?;
            if let Some(cb) = on_trace {
                cb(&rules_trace);
            }
            traces.push(rules_trace.clone());
            emit_phase(
                "ph_tool_acct",
                "tool_done",
                "完成账户与风控核对",
                &format!("{} · {}", acct_trace.summary, rules_trace.summary),
                "done",
            );

            if self.gateway.is_online_ready() && !self.cancel_flag.load(Ordering::Relaxed) {
                emit_phase(
                    "ph_thinking",
                    "thinking",
                    "大模型深度择时研判中",
                    &format!(
                        "正在调用强模型 {} 综合评估明早买点、仓位与止损…",
                        self.gateway.config.model_strong
                    ),
                    "running",
                );
                let mut sys_msgs = prior_msgs.clone();
                let evi_list: Vec<String> = traces.iter().map(|t| t.evidence_id.clone()).collect();
                let shortlist_txt = format_followup_candidates_context(&top_picks, &levels_data);
                sys_msgs.push(ChatMessage {
                    role: "user".into(),
                    content: format!(
                        "当前追问指令：{prompt}\n\n从上轮候选池量化初筛出的重点标的（附支撑/压力/ATR风控位）：\n{shortlist_txt}\n\n账户状态：{}\n生效纪律：{}\n可用证据ID：{:?}\n\n请严格基于以上真实数据：\n1. 明确给出【最值得明天早盘重点观察的 1 只首选标的】及【1~2 只备选】；\n2. 对比它们为何优于同梯队其他涨停股（连板高度/封单额/炸板/换手/主线题材）；\n3. 给出明早集合竞价与开盘观察条件（如高开幅度容忍区间、承接量能）、参考止损位与失效信号；\n4. 严禁编造任何未给出的代码、价格或资金数据，并标注「仅作量化研究参考，不构成投资建议」。",
                        acct_trace.summary, rules_trace.summary, evi_list
                    ),
                });
                let sys_prompt = "你是 AF Selector 首席 A 股短线与量化择时决策引擎，严禁虚构标的或数值，必须引用给定候选标的真实数据与 evidence_id。";
                if let Ok(reply) = self.gateway.complete(
                    Some(self.wb_conn),
                    GatewayModeTier::Strong,
                    sys_prompt,
                    &sys_msgs,
                    &[],
                ) && !reply.content.trim().is_empty()
                {
                    llm_narrative = reply.content;
                    model_used = reply.model_used;
                }
                emit_phase(
                    "ph_thinking",
                    "thinking",
                    "大模型择时研判完成",
                    &format!("已生成结构化开盘买点与风控计划 ({model_used})"),
                    "done",
                );
            }

            if llm_narrative.trim().is_empty() {
                llm_narrative = format_offline_followup_recommendation(
                    &top_picks,
                    &levels_data,
                    &acct_trace,
                    &traces,
                );
            }

            let mut updated_payload = prev_payload.clone();
            updated_payload["hits"] = json!(top_picks);
            updated_payload["hit_count"] = json!(top_picks.len());
            artifacts.push(HarnessArtifact {
                kind: "candidates".into(),
                title: format!("接续精选 Top {} · 明早开盘重点观察", top_picks.len()),
                payload: updated_payload,
                skill_draft: None,
            });
        } else {
            // Optional ReAct tool loop for skill/general queries
            if should_run_llm_react
                && self.gateway.is_online_ready()
                && !effective_whole_market
                && !self.cancel_flag.load(Ordering::Relaxed)
            {
                emit_phase(
                    "ph_decision",
                    "decision",
                    "启动 AI 工具链协同",
                    &format!(
                        "将结合历史 {} 轮对话，由 {} 自主规划确定性工具调用",
                        prior_turn_count, self.gateway.config.model_strong
                    ),
                    "done",
                );
                let mut tool_defs = ToolRegistry::tools_for_mode("harness");
                if ![
                    "账户",
                    "帐户",
                    "仓位",
                    "持仓",
                    "我的资金",
                    "可用资金",
                    "现金",
                    "余额",
                    "本金",
                    "定仓",
                    "我有多少钱",
                ]
                .iter()
                .any(|w| prompt.contains(w))
                {
                    tool_defs.retain(|t| t.name != "ledger.account_summary");
                }
                let system = "你是 AF Selector 首席 A 股量化选股与买点研究 Agent。\n\
                    默认像在聊天里一样直接回答，先说结果，按需要补充依据。简单问题用一两句话，多只股票可用短列表或表格。用户要求报告或指定格式时再按要求展开。\n\
                    核心行为准则：\n\
                    1. 按问题选择证据。市场资金流查询 market_fund_flow 并核对日期、覆盖范围及指标。快讯为空仅表示没有快讯。行业个股排名用 market_industry_leaders，跨来源比较要核对日期、覆盖和成交口径，金额之比不能证明资金轮动。个人账户只用于用户询问账户或仓位时。仅在选股任务中先筛选候选，再按需测算支撑、压力和 ATR；\n\
                    2. 严禁无意义反复调用工具：只要 `skill_run` 已评估多只标的并给出命中结果（或 `market_screen` 已返回命中），就不要在最后再去批量调用 `market_sync_bars`；仅当选股工具返回 `evaluated_count == 0` 或明确报错历史 K 线不足时才调用 `market_sync_bars` 补齐数据；\n\
                    3. 若用户指令中包含 `/技能名`、`/af/...`、`@技能名`、`@股票代码(名称)` 或 `@核心自选`/`@全市场`，属于显式点名的工具与标的，优先围绕这些指定标的和策略调 `market_levels`/`market_snapshot` 或 `skill_run`；\n\
                    4. 若用户只是打招呼/确认/闲聊（如「1」「你好」），自然简明回应，不要强行调用选股工具；\n\
                    5. 当用户明确请求「明早买哪只 / 推荐观察标的」时，在声明「仅作量化研究与盘前观察参考，不构成投资建议」的前提下，必须在最终正文中直接给出【1~2 只首选标的 + 1~2 只备选标的】（附代码、现价、入选理由、次日竞价观察条件、参考止损位、仓位比例与真实 `[evidence_id]`），严禁只输出过程日志。";
                let mut msgs = prior_msgs.clone();
                let mut user_content = prompt.to_string();
                if skill_id.is_some() || pool_symbols.is_some() {
                    user_content = format!(
                        "研究指令：{prompt}\n指定技能：{}\n指定股票池：{:?}",
                        skill_id.or(jev_skill.as_deref()).unwrap_or("自动匹配"),
                        pool_symbols.unwrap_or(&[])
                    );
                }
                msgs.push(ChatMessage {
                    role: "user".into(),
                    content: user_content,
                });
                let mut llm_last_error: Option<String> = None;
                for hop in 0..6 {
                    if self.cancel_flag.load(Ordering::Relaxed) {
                        break;
                    }
                    emit_phase(
                        "ph_thinking",
                        "thinking",
                        &format!("第 {} 轮推理决策中", hop + 1),
                        &format!(
                            "正在请求 {} 规划工具或生成结论…",
                            self.gateway.config.model_strong
                        ),
                        "running",
                    );
                    match self.gateway.complete(
                        Some(self.wb_conn),
                        GatewayModeTier::Strong,
                        system,
                        &msgs,
                        &tool_defs,
                    ) {
                        Ok(reply) => {
                            model_used = if let Some(ref meta) = jev_routing_meta {
                                format!(
                                    "jev:{}->{}",
                                    meta["model"].as_str().unwrap_or("jev"),
                                    reply.model_used
                                )
                            } else {
                                reply.model_used.clone()
                            };
                            if reply.tool_calls.is_empty() {
                                llm_narrative = reply.content;
                                emit_phase(
                                    "ph_thinking",
                                    "thinking",
                                    "推理完成",
                                    &format!("已生成研究回复 ({model_used})"),
                                    "done",
                                );
                                break;
                            }
                            let mut tool_summary_lines = Vec::new();
                            for tc in reply.tool_calls {
                                if !tool_defs.iter().any(|t| t.name == tc.name) {
                                    tool_summary_lines.push(format!(
                                        "未提供工具 {}，请依据当前任务的可用来源回答。",
                                        tc.name
                                    ));
                                    continue;
                                }
                                let tid = format!("ph_tool_{}", tc.name);
                                let friendly = friendly_tool_label(&tc.name);
                                emit_phase(
                                    &tid,
                                    "tool_start",
                                    &format!("正在{friendly}"),
                                    &format_tool_args_hint(&tc.name, &tc.arguments),
                                    "running",
                                );
                                if let Ok(res) = tools_reg.call_tool(&tc.name, &tc.arguments) {
                                    emit_phase(&tid, "tool_done", friendly, &res.summary, "done");
                                    if let Some(cb) = on_trace {
                                        cb(&res);
                                    }
                                    tool_summary_lines.push(format!(
                                        "[{}] ({}): {} -> {}",
                                        res.tool_name, res.evidence_id, res.summary, res.data
                                    ));
                                    traces.push(res);
                                }
                            }
                            msgs.push(ChatMessage {
                                role: "user".into(),
                                content: format!(
                                    "工具返回事实：\n{}\n按原问题引用以上证据作答。说明指标、日期、样本范围和缺失项。",
                                    tool_summary_lines.join("\n")
                                ),
                            });
                        }
                        Err(e) => {
                            llm_last_error = Some(format!("{e:#}"));
                            emit_phase(
                                "ph_thinking",
                                "thinking",
                                "大模型请求异常",
                                &format!("{e:#}"),
                                "done",
                            );
                            break;
                        }
                    }
                }
                if llm_narrative.trim().is_empty()
                    && !traces.is_empty()
                    && llm_last_error.is_none()
                    && !self.cancel_flag.load(Ordering::Relaxed)
                {
                    emit_phase(
                        "ph_thinking",
                        "thinking",
                        "大模型汇总最终结论中",
                        &format!(
                            "已收集研究工具数据，正在调用 {} 回答原问题…",
                            self.gateway.config.model_strong
                        ),
                        "running",
                    );
                    let mut final_msgs = msgs.clone();
                    final_msgs.push(ChatMessage {
                        role: "user".into(),
                        content: "请直接回答用户原问题，引用已返回的 evidence_id。每个数值须有对应范围、日期和来源；缺少直接数据时，说明现有证据能支持的结论。用户要求选股时再给具体观察标的与风险位。".into(),
                    });
                    match self.gateway.complete(
                        Some(self.wb_conn),
                        GatewayModeTier::Strong,
                        system,
                        &final_msgs,
                        &[],
                    ) {
                        Ok(reply) if !reply.content.trim().is_empty() => {
                            llm_narrative = reply.content;
                            model_used = if let Some(ref meta) = jev_routing_meta {
                                format!(
                                    "jev:{}->{}",
                                    meta["model"].as_str().unwrap_or("jev"),
                                    reply.model_used
                                )
                            } else {
                                reply.model_used
                            };
                            emit_phase(
                                "ph_thinking",
                                "thinking",
                                "推理完成",
                                &format!("已生成最终研究结论 ({model_used})"),
                                "done",
                            );
                        }
                        Ok(_) => {
                            emit_phase(
                                "ph_thinking",
                                "thinking",
                                "大模型最终汇总为空",
                                "切换为确定性规则自动提炼最终候选结果",
                                "done",
                            );
                        }
                        Err(e) => {
                            emit_phase(
                                "ph_thinking",
                                "thinking",
                                "大模型汇总异常",
                                &format!("{e:#}"),
                                "done",
                            );
                        }
                    }
                }
            }

            // Always materialize deterministic structured artifacts for Live Canvas
            if effective_whole_market {
                emit_phase(
                    "ph_decision",
                    "decision",
                    "决策执行路径",
                    "直连全 A 股实时行情源扫描 → 批量富化行业板块与概念题材 → 聚合连板梯队",
                    "done",
                );
                emit_phase(
                    "ph_tool_wm",
                    "tool_start",
                    "全市场实时行情扫描",
                    "正在拉取全 A 股实时快照并富化所属板块/题材…",
                    "running",
                );
                let trace = tools_reg.call_tool(
                    "market.screen",
                    &json!({"query": prompt, "whole_market": true}),
                )?;
                emit_phase(
                    "ph_tool_wm",
                    "tool_done",
                    "全市场扫描与板块富化完成",
                    &trace.summary,
                    "done",
                );
                if let Some(cb) = on_trace {
                    cb(&trace);
                }
                let is_candidates = trace.data.get("hits").is_some();
                if is_candidates
                    && self.gateway.is_online_ready()
                    && !self.cancel_flag.load(Ordering::Relaxed)
                {
                    emit_phase(
                        "ph_thinking",
                        "thinking",
                        "大模型题材与梯队归纳中",
                        &format!(
                            "正在调用 {} 对命中股票进行题材聚类与梯队总结…",
                            self.gateway.config.model_strong
                        ),
                        "running",
                    );
                    let digest = compact_market_screen_digest(&trace.data);
                    let sys = "你是 AF Selector 首席量化复盘与题材分析师。请基于真实全市场扫描事实与板块概念数据回答用户问题：严格按主线题材/所属板块分类归纳，点明连板梯队与核心个股（附代码、价格、连板信息），并引用证据 ID；严禁编造任何未出现在事实中的股票或数字。";
                    let mut msgs = prior_msgs.clone();
                    msgs.push(ChatMessage {
                        role: "user".into(),
                        content: format!(
                            "用户指令：{prompt}\n\n确定性扫描证据 [{}]:\n{digest}\n\n先用一句话回答，再按题材简要列出相关股票。用户指定报告或其他格式时遵从其要求。",
                            trace.evidence_id
                        ),
                    });
                    if let Ok(reply) = self.gateway.complete(
                        Some(self.wb_conn),
                        GatewayModeTier::Strong,
                        sys,
                        &msgs,
                        &[],
                    ) && !reply.content.trim().is_empty()
                    {
                        llm_narrative = reply.content;
                        model_used = reply.model_used;
                    }
                    emit_phase(
                        "ph_thinking",
                        "thinking",
                        "大模型分类总结完成",
                        &format!("已生成结构化题材分类报告 ({model_used})"),
                        "done",
                    );
                }
                if llm_narrative.trim().is_empty() && is_candidates {
                    llm_narrative =
                        format_deterministic_theme_summary(&trace.data, &trace.evidence_id);
                }
                artifacts.push(HarnessArtifact {
                    kind: if is_candidates {
                        "candidates".into()
                    } else {
                        "whole_market".into()
                    },
                    title: if is_candidates {
                        "全市场实时选股与题材板块分类".into()
                    } else {
                        "全市场自然语言 AI 选股任务".into()
                    },
                    payload: trace.data.clone(),
                    skill_draft: None,
                });
                traces.push(trace);
            } else if explicit_strategy_keyword
                && (skill_id.is_some()
                    || jev_skill.is_some()
                    || llm_narrative.trim().is_empty()
                    || prompt.contains("回测")
                    || prompt.contains("对比")
                    || prompt.contains("A/B")
                    || prompt.contains("/ab"))
                || !traces.is_empty()
            {
                let chosen_skill = skill_id
                    .filter(|s| !s.trim().is_empty())
                    .or(jev_skill.as_deref())
                    .unwrap_or_else(|| infer_skill_from_prompt(prompt));

                let should_force_skill_run = skill_id.is_some()
                    || jev_skill.is_some()
                    || (explicit_strategy_keyword && llm_narrative.trim().is_empty())
                    || prompt.contains("回测")
                    || prompt.contains("对比")
                    || prompt.contains("A/B")
                    || prompt.contains("/ab");
                if should_force_skill_run && traces.iter().all(|t| t.tool_name != "skill.run") {
                    emit_phase(
                        "ph_decision",
                        "decision",
                        "选择确定性选股策略",
                        &format!("匹配策略 `{chosen_skill}` 并在本地确定性引擎执行"),
                        "done",
                    );
                    emit_phase(
                        "ph_tool_skill",
                        "tool_start",
                        "运行选股策略引擎",
                        &format!("正在执行 {chosen_skill}…"),
                        "running",
                    );
                    let eval_trace = tools_reg.call_tool(
                        "skill.run",
                        &json!({
                            "skill_id": chosen_skill,
                            "symbols": pool_symbols
                        }),
                    )?;
                    emit_phase(
                        "ph_tool_skill",
                        "tool_done",
                        "策略评估完成",
                        &eval_trace.summary,
                        "done",
                    );
                    if let Some(cb) = on_trace {
                        cb(&eval_trace);
                    }
                    traces.push(eval_trace);
                }

                append_best_candidate_artifacts(
                    &mut artifacts,
                    chosen_skill,
                    prompt,
                    &traces,
                    skill_id,
                );

                // If user mentions 对比 / 回测 / A/B or JEV detects comparison intent, also run A/B portfolio backtest
                if prompt.contains("对比")
                    || prompt.contains("A/B")
                    || prompt.contains("回测")
                    || prompt.contains("/ab")
                    || jev_ab_backtest
                {
                    emit_phase(
                        "ph_tool_bt",
                        "tool_start",
                        "执行 A/B 组合回测对比",
                        "正在回测基准策略与对照组净值表现…",
                        "running",
                    );
                    let bt_a = tools_reg.call_tool(
                        "backtest.run",
                        &json!({"skill_id": chosen_skill, "symbols": pool_symbols}),
                    )?;
                    if let Some(cb) = on_trace {
                        cb(&bt_a);
                    }
                    let alt_skill = if chosen_skill == "af/volume-breakout" {
                        "af/quiet-pullback"
                    } else {
                        "af/volume-breakout"
                    };
                    let bt_b = tools_reg.call_tool(
                        "backtest.run",
                        &json!({"skill_id": alt_skill, "symbols": pool_symbols}),
                    )?;
                    if let Some(cb) = on_trace {
                        cb(&bt_b);
                    }
                    emit_phase(
                        "ph_tool_bt",
                        "tool_done",
                        "A/B 回测对比完成",
                        &format!("{} vs {}", bt_a.summary, bt_b.summary),
                        "done",
                    );
                    artifacts.push(HarnessArtifact {
                        kind: "backtest_ab".into(),
                        title: format!("组合回测 A/B 对照 · {chosen_skill} vs {alt_skill}"),
                        payload: json!({
                            "a_label": chosen_skill,
                            "a": bt_a.data,
                            "b_label": alt_skill,
                            "b": bt_b.data,
                        }),
                        skill_draft: Some(build_skill_draft(chosen_skill, prompt)),
                    });
                    traces.push(bt_a);
                    traces.push(bt_b);
                }
            } else if llm_narrative.trim().is_empty() {
                emit_phase(
                    "ph_decision",
                    "decision",
                    "提示输入研究指令",
                    "未匹配到明确的选股条件且在线大模型未就绪，返回使用引导",
                    "done",
                );
                llm_narrative = format!(
                    "收到你的消息「{prompt}」。目前尚无具体的选股或分析任务，你可以直接告诉我：\n• 全市场选股：如「找出今天涨停的股票，按板块题材分类」\n• 策略研究/对比：点击左侧快捷心法或输入「对比 20日放量突破 与 缩量回踩 回测」\n• 追问分析：如「从上面涨停股里挑一只明天关注」\n\n（提示：若使用在线大模型对话，请在系统设置中确认已保存可用 API Key 与模型名）"
                );
            }
        }

        let evidence_ids: Vec<String> = traces.iter().map(|t| t.evidence_id.clone()).collect();
        let summary = if !llm_narrative.trim().is_empty() {
            llm_narrative
        } else {
            format_deterministic_traces_fallback(&traces, &artifacts, jev_routing_meta.as_ref())
        };

        let assistant_step_id = format!("stp_a_{}", Utc::now().timestamp_micros());
        let first_kind = artifacts.first().map(|a| a.kind.as_str());
        let first_payload = serde_json::to_string(&artifacts)?;
        let tx = self.wb_conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO harness_steps (id, thread_id, role, mode, content, artifact_kind, artifact_json, evidence_ids_json, created_at)
             VALUES (?1, ?2, 'assistant', 'harness', ?3, ?4, ?5, ?6, ?7)",
            params![
                assistant_step_id,
                thread_id,
                summary,
                first_kind,
                first_payload,
                serde_json::to_string(&evidence_ids)?,
                Utc::now().to_rfc3339()
            ],
        )?;
        if let Some(context) = next_industry {
            tx.execute(
                "INSERT INTO harness_industry_context(step_id,context_json) VALUES(?1,?2)",
                params![assistant_step_id, serde_json::to_string(&context)?],
            )?;
        }
        tx.commit()?;

        Ok(HarnessReply {
            thread_id: thread_id.to_string(),
            step_id: assistant_step_id,
            mode: "harness".into(),
            model_used,
            summary,
            tool_traces: traces,
            evidence_ids,
            artifacts,
            phases,
            jev_routing: jev_routing_meta,
        })
    }

    pub fn run_planner(
        &mut self,
        symbol: &str,
        account_id: i64,
        max_risk_amt: Option<f64>,
    ) -> Result<Value> {
        let tools = ToolRegistry::new(self.wb_conn, self.mkt_conn, self.data_dir);
        let levels = tools.call_tool("market.levels", &json!({"symbol": symbol}))?;
        let account =
            tools.call_tool("ledger.account_summary", &json!({"account_id": account_id}))?;
        let rules = tools.call_tool("memory.query_rules", &json!({}))?;
        let entity = tools.call_tool("memory.query_entity", &json!({"symbol": symbol}))?;

        let current_price = levels.data["current_price"]
            .as_f64()
            .filter(|p| *p > 0.0)
            .context("缺少有效收盘价，无法起草交易计划")?;
        let atr = levels.data["atr"]
            .as_f64()
            .filter(|v| *v > 0.0)
            .context("缺少有效 ATR，无法计算交易风险")?;
        let entry_low = (current_price * 0.99 * 100.0).round() / 100.0;
        let entry_high = (current_price * 1.008 * 100.0).round() / 100.0;
        let stop_loss =
            ((current_price - 1.5 * atr).max(current_price * 0.92) * 100.0).round() / 100.0;
        let tp1 = ((current_price + 3.0 * atr).max(current_price * 1.12) * 100.0).round() / 100.0;

        let total_assets = account.data["total_asset"].as_f64().unwrap_or(1_000_000.0);
        let risk_amt = max_risk_amt.unwrap_or((total_assets * 0.015).max(5_000.0));
        let sizing =
            calculate_position_size(total_assets, risk_amt, entry_high, stop_loss, Some(tp1))?;
        let risk_eval = tools.call_tool(
            "risk.evaluate_plan",
            &json!({
                "symbol": symbol,
                "entry_price": entry_high,
                "stop_loss": stop_loss,
                "planned_qty": sizing.planned_qty,
                "max_risk_amt": risk_amt,
            }),
        )?;

        let evidence_ids = vec![
            levels.evidence_id.clone(),
            account.evidence_id.clone(),
            rules.evidence_id.clone(),
            entity.evidence_id.clone(),
            risk_eval.evidence_id.clone(),
        ];

        let mut thesis = format!(
            "日线截至 {}，基于 ATR(14)={:.2} 定宽止损（20日支撑 {:.2}），按资金 {:.1}% 风险定仓 {} 股，盈亏比 {:.2}R。",
            levels.data["price_as_of"]
                .as_str()
                .context("缺少行情日期")?,
            atr,
            levels.data["support"].as_f64().unwrap_or(stop_loss),
            (risk_amt / total_assets) * 100.0,
            sizing.planned_qty,
            sizing.risk_reward_ratio
        );
        let mut model_used = "deterministic-planner".to_string();
        let mut jev_assessment: Option<Value> = None;

        if self.gateway.is_jev_ready() && self.gateway.config.jev.use_in_planner_review {
            if let Some((assess, conf, jev_model)) = self.assess_plan_with_jev(
                symbol,
                current_price,
                atr,
                entry_high,
                stop_loss,
                tp1,
                sizing.risk_reward_ratio,
                &risk_eval.data,
                rules.data.as_array().map_or(0, Vec::len),
            ) {
                model_used = format!("jev:{jev_model}");
                let stance_label = assess["position_stance_label"]
                    .as_str()
                    .unwrap_or("常规建仓");
                let quality_score = assess["setup_quality"].as_f64().unwrap_or(0.0);
                thesis = format!(
                    "{thesis} [JEV 评估：{stance_label} · 形态评分 {quality_score:.2}/3.0 · 置信度 {:.0}%]",
                    conf * 100.0
                );
                let threshold = self.gateway.config.jev.clamped_threshold();
                let mut assess_obj = assess;
                if conf < threshold
                    && self.gateway.is_online_ready()
                    && let Some((llm_thesis, llm_model)) = self.enrich_plan_thesis_with_llm(
                        symbol,
                        &thesis,
                        &levels.evidence_id,
                        &risk_eval.evidence_id,
                    )
                {
                    thesis = llm_thesis;
                    model_used = format!("jev:{jev_model}->{llm_model}");
                    assess_obj["escalated_to_llm"] = json!(true);
                }
                jev_assessment = Some(assess_obj);
            }
        } else if self.gateway.is_online_ready()
            && let Some((llm_thesis, llm_model)) = self.enrich_plan_thesis_with_llm(
                symbol,
                &thesis,
                &levels.evidence_id,
                &risk_eval.evidence_id,
            )
        {
            thesis = llm_thesis;
            model_used = llm_model;
        }

        Ok(json!({
            "mode": "planner",
            "model_used": model_used,
            "symbol": symbol,
            "draft": {
                "symbol": symbol,
                "name": levels.data["name"],
                "side": "BUY",
                "entry_low": entry_low,
                "entry_high": entry_high,
                "stop_loss": stop_loss,
                "take_profits": [{"target_price": tp1, "close_ratio": 1.0}],
                "max_risk_amt": risk_amt,
                "planned_qty": sizing.planned_qty,
                "risk_reward_ratio": (sizing.risk_reward_ratio * 100.0).round() / 100.0,
                "thesis": thesis
            },
            "risk_check": risk_eval.data,
            "jev_assessment": jev_assessment,
            "evidence_ids": evidence_ids,
            "traces": [levels, account, rules, entity, risk_eval]
        }))
    }

    pub fn run_watcher_single_hop(
        &mut self,
        symbol: &str,
        rule_type: &str,
        trigger_price: f64,
    ) -> Result<Value> {
        let tools = ToolRegistry::new(self.wb_conn, self.mkt_conn, self.data_dir);
        let snap = tools.call_tool("market.snapshot", &json!({"symbol": symbol}))?;
        let plans = tools.call_tool("plan.get_active", &json!({"symbol": symbol}))?;
        let pos = tools.call_tool(
            "ledger.position",
            &json!({"symbol": symbol, "account_id": 1}),
        )?;
        let news = tools.call_tool("mcp.flash_news", &json!({"symbol": symbol}))?;

        let mut attribution = format!(
            "Rust 规则 `{rule_type}` 在价格 {trigger_price:.2} 触发。最新快照：{0}。当前关联激活计划 {1} 份，持仓：{2}。",
            snap.summary,
            plans.data.as_array().map_or(0, Vec::len),
            pos.summary
        );

        let mut model_used = "deterministic-watcher".to_string();
        let mut jev_decision: Option<Value> = None;

        if self.gateway.is_jev_ready()
            && self.gateway.config.jev.use_in_watcher
            && !self.cancel_flag.load(Ordering::Relaxed)
            && let Some((mut decision, conf, jev_model, jev_summary)) = self
                .triage_watcher_with_jev(
                    symbol,
                    rule_type,
                    trigger_price,
                    &snap,
                    plans.data.as_array().map_or(0, Vec::len),
                    &pos,
                    &news,
                )
        {
            model_used = format!("jev:{jev_model}");
            attribution = jev_summary;
            let threshold = self.gateway.config.jev.clamped_threshold();
            if conf < threshold
                && self.gateway.is_online_ready()
                && !self.cancel_flag.load(Ordering::Relaxed)
            {
                let prompt = format!(
                    "盘中规则触发归因（仅限 120 字内）：\n事件：{symbol} {rule_type} @ {trigger_price:.2}\nJEV 初判置信度偏低({:.0}%)：{attribution}\n快照({}): {}\n持仓({}): {}\n快讯({}): {}",
                    conf * 100.0,
                    snap.evidence_id,
                    snap.summary,
                    pos.evidence_id,
                    pos.summary,
                    news.evidence_id,
                    news.summary
                );
                if let Ok(reply) = self.gateway.complete(
                    Some(self.wb_conn),
                    GatewayModeTier::Fast,
                    "你是盘中异动快速归因助手，禁止编造数字，引用给出的事实简要评估对交易计划的影响与风控动作。",
                    &[ChatMessage { role: "user".into(), content: prompt }],
                    &[],
                ) && !reply.content.trim().is_empty()
                {
                    attribution = reply.content;
                    model_used = format!("jev:{jev_model}->{}", reply.model_used);
                    decision["escalated_to_llm"] = json!(true);
                }
            }
            jev_decision = Some(decision);
        } else if self.gateway.is_online_ready() && !self.cancel_flag.load(Ordering::Relaxed) {
            let prompt = format!(
                "盘中规则触发归因（仅限 120 字内）：\n事件：{symbol} {rule_type} @ {trigger_price:.2}\n快照({0}): {1}\n持仓({2}): {3}\n快讯({4}): {5}",
                snap.evidence_id,
                snap.summary,
                pos.evidence_id,
                pos.summary,
                news.evidence_id,
                news.summary
            );
            if let Ok(reply) = self.gateway.complete(
                Some(self.wb_conn),
                GatewayModeTier::Fast,
                "你是盘中异动快速归因助手，禁止编造数字，引用给出的事实简要评估对交易计划的影响与风控动作。",
                &[ChatMessage { role: "user".into(), content: prompt }],
                &[],
            ) && !reply.content.trim().is_empty()
            {
                attribution = reply.content;
                model_used = reply.model_used;
            }
        }

        let evidence_ids = vec![
            snap.evidence_id.clone(),
            plans.evidence_id.clone(),
            pos.evidence_id.clone(),
            news.evidence_id.clone(),
        ];
        Ok(json!({
            "mode": "watcher",
            "model_used": model_used,
            "symbol": symbol,
            "rule_type": rule_type,
            "trigger_price": trigger_price,
            "attribution": attribution,
            "jev_decision": jev_decision,
            "evidence_ids": evidence_ids,
            "traces": [snap, plans, pos, news]
        }))
    }

    pub fn run_reviewer(&mut self, account_id: i64, day: Option<&str>) -> Result<Value> {
        let tools = ToolRegistry::new(self.wb_conn, self.mkt_conn, self.data_dir);
        let exec = tools.call_tool(
            "plan.vs_execution",
            &json!({"account_id": account_id, "day": day}),
        )?;
        let fills = tools.call_tool(
            "ledger.fills_by_range",
            &json!({"account_id": account_id, "limit": 20}),
        )?;
        let perf = tools.call_tool("market.post_performance", &json!({}))?;
        let rules = tools.call_tool("memory.query_rules", &json!({}))?;

        let fill_count = exec.data["fills"].as_array().map_or(0, Vec::len);
        let linked = exec.data["linked_count"].as_u64().unwrap_or(0) as usize;
        let adherence_pct = if fill_count > 0 {
            (linked as f64 / fill_count as f64) * 100.0
        } else {
            100.0
        };

        let mut bias_tags = Vec::new();
        if fill_count > linked {
            bias_tags.push("存在计划外临盘成交");
            let code = format!("RULE_REV_{}", Utc::now().timestamp() % 10_000);
            let reason = format!(
                "复盘显示当日成交 {fill_count} 笔，其中仅 {linked} 笔关联了盘前交易计划（执行率 {adherence_pct:.0}%）。"
            );
            let prop_content = json!({
                "rule_code": code,
                "content": "除预设止损触发外，盘中严禁执行未通过盘前 RiskEngine 评估的临盘买单。",
                "category": "entry"
            });
            let _ = MemoryService::new(self.wb_conn).create_proposal(
                "new_rule",
                Some(&code),
                "盘中禁止计划外冲动追单",
                &reason,
                &prop_content,
            );
        } else {
            bias_tags.push("严格按交易计划执行");
        }

        let mut summary = format!(
            "当日成交 {} 笔（关联计划 {} 笔，计划执行一致率 {:.1}%）。{} 生效纪律 {} 条。",
            fill_count,
            linked,
            adherence_pct,
            if fill_count > linked {
                "已自动生成「盘中禁止计划外追单」待确认记忆提案。"
            } else {
                "纪律执行良好。"
            },
            rules.data.as_array().map_or(0, Vec::len)
        );
        let mut model_used = "deterministic-reviewer".to_string();
        let mut jev_assessment: Option<Value> = None;

        if self.gateway.is_jev_ready() && self.gateway.config.jev.use_in_planner_review {
            if let Some((mut assess, conf, jev_model)) = self.assess_review_with_jev(
                exec.data["day"].as_str().unwrap_or(""),
                fill_count,
                linked,
                adherence_pct,
                &bias_tags,
                rules.data.as_array().map_or(0, Vec::len),
            ) {
                model_used = format!("jev:{jev_model}");
                let grade = assess["discipline_grade"].as_f64().unwrap_or(0.0);
                let bias_label = assess["primary_bias_label"].as_str().unwrap_or("纪律正常");
                summary = format!(
                    "{summary}\nJEV 纪律评分 {grade:.2}/3.0（主偏差：{bias_label} · 置信度 {:.0}%）。",
                    conf * 100.0
                );
                let threshold = self.gateway.config.jev.clamped_threshold();
                if conf < threshold
                    && self.gateway.is_online_ready()
                    && let Some((llm_summary, llm_model)) =
                        self.enrich_review_with_llm(&summary, &exec.evidence_id, &rules.evidence_id)
                {
                    summary = llm_summary;
                    model_used = format!("jev:{jev_model}->{llm_model}");
                    assess["escalated_to_llm"] = json!(true);
                }
                jev_assessment = Some(assess);
            }
        } else if self.gateway.is_online_ready()
            && let Some((llm_summary, llm_model)) =
                self.enrich_review_with_llm(&summary, &exec.evidence_id, &rules.evidence_id)
        {
            summary = llm_summary;
            model_used = llm_model;
        }

        let evidence_ids = vec![
            exec.evidence_id.clone(),
            fills.evidence_id.clone(),
            perf.evidence_id.clone(),
            rules.evidence_id.clone(),
        ];

        Ok(json!({
            "mode": "reviewer",
            "model_used": model_used,
            "day": exec.data["day"],
            "adherence_pct": adherence_pct,
            "fill_count": fill_count,
            "linked_count": linked,
            "bias_tags": bias_tags,
            "summary": summary,
            "jev_assessment": jev_assessment,
            "evidence_ids": evidence_ids,
            "traces": [exec, fills, perf, rules]
        }))
    }

    fn ensure_thread(&self, thread_id: &str, prompt: &str, whole_market: bool) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        let title: String = prompt.chars().take(24).collect();
        let scope = if whole_market {
            "全市场 A 股"
        } else {
            "本地研究股票池"
        };
        self.wb_conn.execute(
            "INSERT OR IGNORE INTO harness_threads (id, title, pool_scope, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                thread_id,
                if title.is_empty() {
                    "新研究会话"
                } else {
                    &title
                },
                scope,
                now,
                now
            ],
        )?;
        self.wb_conn.execute(
            "UPDATE harness_threads SET updated_at = ?1 WHERE id = ?2",
            params![now, thread_id],
        )?;
        Ok(())
    }

    pub fn classify_command_intent(&mut self, text: &str) -> String {
        let t = text.trim();
        if self.gateway.is_jev_ready() && self.gateway.config.jev.use_in_routing {
            let mut qs = BTreeMap::new();
            qs.insert(
                "intent".into(),
                JevQuestion::Choice {
                    instructions: "Classify the trading workbench command into one target mode."
                        .into(),
                    criteria: json!({
                        "reviewer": "Daily post-market review, trade execution audit, or discipline reflection (复盘/偏差/回顾)",
                        "planner": "Drafting a trade plan, position sizing, entry/stop-loss/take-profit levels for a stock (计划/买入/止损/仓位)",
                        "harness": "Stock screening, strategy backtest, A/B comparison, or market research (选股/回测/对比/筛选)"
                    }),
                },
            );
            let state = json!({ "command": t });
            if let Ok(resp) = self
                .gateway
                .decide_with_jev(Some(self.wb_conn), &state, &qs)
                && let Some((choice, conf)) = resp.choice("intent")
                && conf >= self.gateway.config.jev.clamped_threshold()
            {
                return choice.to_string();
            }
        }

        if t.contains("复盘") {
            return "reviewer".into();
        }
        if t.contains("计划") || t.contains("买入") || t.contains("止损") {
            return "planner".into();
        }

        if self.gateway.is_online_ready()
            && let Ok(reply) = self.gateway.complete(
                Some(self.wb_conn),
                GatewayModeTier::Fast,
                "你是指令路由器，只能输出 reviewer、planner 或 harness 之一，不要输出其他任何字符。",
                &[ChatMessage {
                    role: "user".into(),
                    content: t.to_string(),
                }],
                &[],
            )
        {
            let lower = reply.content.trim().to_ascii_lowercase();
            if lower.contains("reviewer") {
                return "reviewer".into();
            }
            if lower.contains("planner") {
                return "planner".into();
            }
        }

        "harness".into()
    }

    fn route_harness_with_jev(
        &mut self,
        prompt: &str,
        explicit_skill_id: Option<&str>,
        explicit_whole_market: bool,
    ) -> Option<(Value, Option<String>, bool, bool, bool)> {
        let mut qs = BTreeMap::new();
        qs.insert(
            "matched_skill".into(),
            JevQuestion::Choice {
                instructions: "Select the quantitative stock selection skill that best fits the user's research request.".into(),
                criteria: json!({
                    "af/volume-breakout": "Volume breakout over 20/55-day highs (放量突破/突破新高)",
                    "af/quiet-pullback": "Low-volume pullback to MA5/MA20 support (缩量回踩/低吸)",
                    "af/ma-bullish-start": "Moving average bullish alignment startup (均线多头启动)",
                    "af/high-retest": "Retest confirmation after stage high (阶段新高回踩确认)",
                    "af/first-yin-rebound": "Strong stock first down day rebound (强势股首阴反包)"
                }),
            },
        );
        qs.insert(
            "wants_whole_market".into(),
            JevQuestion::Noul {
                instructions: "Is the user asking to screen the entire A-share market with ad-hoc valuation/price filters rather than a technical pattern skill?".into(),
            },
        );
        qs.insert(
            "wants_backtest_ab".into(),
            JevQuestion::Noul {
                instructions:
                    "Is the user asking for a strategy comparison, A/B test, or portfolio backtest?"
                        .into(),
            },
        );
        qs.insert(
            "needs_deep_llm".into(),
            JevQuestion::Noul {
                instructions: "Does the prompt require open-ended qualitative reasoning or fundamental explanation beyond running a deterministic screener/backtest?".into(),
            },
        );

        let state = json!({
            "prompt": prompt,
            "explicit_skill_id": explicit_skill_id,
            "explicit_whole_market": explicit_whole_market
        });
        let resp = self
            .gateway
            .decide_with_jev(Some(self.wb_conn), &state, &qs)
            .ok()?;

        let threshold = self.gateway.config.jev.clamped_threshold();
        let (skill, skill_conf) = resp
            .choice("matched_skill")
            .unwrap_or(("af/volume-breakout", 0.0));
        let wm_prob = resp.noul("wants_whole_market").unwrap_or(0.0);
        let ab_prob = resp.noul("wants_backtest_ab").unwrap_or(0.0);
        let deep_prob = resp.noul("needs_deep_llm").unwrap_or(1.0);
        let min_conf = resp.min_confidence(&["matched_skill", "wants_whole_market"]);

        let chosen = if skill_conf >= threshold {
            Some(skill.to_string())
        } else {
            None
        };
        let escalate_llm = deep_prob >= 0.5 || skill_conf < threshold;

        let meta = json!({
            "model": resp.model,
            "matched_skill": skill,
            "skill_confidence": skill_conf,
            "wants_whole_market_prob": wm_prob,
            "wants_backtest_ab_prob": ab_prob,
            "needs_deep_llm_prob": deep_prob,
            "confidence": min_conf,
            "escalated_to_llm": escalate_llm,
            "latency_ms": resp.latency_ms,
        });
        Some((
            meta,
            chosen,
            wm_prob >= threshold,
            ab_prob >= threshold,
            escalate_llm,
        ))
    }

    fn triage_watcher_with_jev(
        &mut self,
        symbol: &str,
        rule_type: &str,
        trigger_price: f64,
        snap: &ToolCallResult,
        active_plans_count: usize,
        pos: &ToolCallResult,
        news: &ToolCallResult,
    ) -> Option<(Value, f64, String, String)> {
        let mut qs = BTreeMap::new();
        qs.insert(
            "action_bias".into(),
            JevQuestion::Choice {
                instructions:
                    "Choose the most appropriate intraday risk-control action for this price alert."
                        .into(),
                criteria: json!({
                    "hold_observe": "Hold current stance and continue monitoring",
                    "tighten_stop": "Tighten trailing stop-loss to protect gains or cap downside",
                    "take_profit_partial": "Scale out / take partial profit near target",
                    "prepare_entry": "Validate entry window and prepare limit order",
                    "risk_alert": "Immediate risk warning: inspect position and news closely"
                }),
            },
        );
        qs.insert(
            "risk_severity".into(),
            JevQuestion::Score {
                instructions: "Rate the intraday risk severity of this alert event.".into(),
                criteria: vec![
                    "low".into(),
                    "medium".into(),
                    "high".into(),
                    "critical".into(),
                ],
            },
        );
        qs.insert(
            "impacts_active_plan".into(),
            JevQuestion::Noul {
                instructions: "Does this alert materially impact or threaten an active trade plan or existing position?".into(),
            },
        );

        let state = json!({
            "symbol": symbol,
            "rule_type": rule_type,
            "trigger_price": trigger_price,
            "snapshot": { "evidence_id": snap.evidence_id, "summary": snap.summary, "data": snap.data },
            "active_plans_count": active_plans_count,
            "position": { "evidence_id": pos.evidence_id, "summary": pos.summary },
            "flash_news": { "evidence_id": news.evidence_id, "summary": news.summary }
        });
        let resp = self
            .gateway
            .decide_with_jev(Some(self.wb_conn), &state, &qs)
            .ok()?;

        let (action, action_conf) = resp.choice("action_bias").unwrap_or(("hold_observe", 0.5));
        let (risk_score, risk_conf) = resp.score("risk_severity").unwrap_or((1.0, 0.5));
        let impact_prob = resp.noul("impacts_active_plan").unwrap_or(0.5);
        let conf = action_conf.min(risk_conf);

        let action_label = watcher_action_label(action);
        let risk_label = risk_severity_label(risk_score);
        let attribution = format!(
            "[JEV 决策 · {}ms] 建议动作：{}（置信度 {:.0}%）| 风险等级：{} ({:.2}/3) | 影响活跃计划概率：{:.0}%。依据快照({}) 与持仓({})。",
            resp.latency_ms,
            action_label,
            conf * 100.0,
            risk_label,
            risk_score,
            impact_prob * 100.0,
            snap.evidence_id,
            pos.evidence_id
        );

        let decision = json!({
            "model": resp.model,
            "action_bias": action,
            "action_bias_label": action_label,
            "risk_severity": risk_score,
            "risk_severity_label": risk_label,
            "impacts_active_plan": impact_prob,
            "confidence": conf,
            "escalated_to_llm": false,
            "latency_ms": resp.latency_ms,
        });
        Some((decision, conf, resp.model, attribution))
    }

    fn assess_plan_with_jev(
        &mut self,
        symbol: &str,
        current_price: f64,
        atr: f64,
        entry_high: f64,
        stop_loss: f64,
        tp1: f64,
        risk_reward_ratio: f64,
        risk_eval: &Value,
        active_rules_count: usize,
    ) -> Option<(Value, f64, String)> {
        let mut qs = BTreeMap::new();
        qs.insert(
            "setup_quality".into(),
            JevQuestion::Score {
                instructions:
                    "Rate the risk/reward and technical setup quality of this draft trade plan."
                        .into(),
                criteria: vec!["weak".into(), "fair".into(), "good".into(), "strong".into()],
            },
        );
        qs.insert(
            "position_stance".into(),
            JevQuestion::Choice {
                instructions:
                    "Recommend the execution sizing stance given risk check and reward ratio."
                        .into(),
                criteria: json!({
                    "standard": "Execute planned standard position size",
                    "half_size": "Start with half size and scale in on confirmation",
                    "defer": "Defer entry due to risk warnings or weak R/R"
                }),
            },
        );
        qs.insert(
            "discipline_compliant".into(),
            JevQuestion::Noul {
                instructions: "Does this draft plan pass risk checks and respect disciplined stop-loss sizing?".into(),
            },
        );

        let state = json!({
            "symbol": symbol,
            "current_price": current_price,
            "atr14": atr,
            "entry_high": entry_high,
            "stop_loss": stop_loss,
            "take_profit_1": tp1,
            "risk_reward_ratio": risk_reward_ratio,
            "risk_eval": risk_eval,
            "active_rules_count": active_rules_count
        });
        let resp = self
            .gateway
            .decide_with_jev(Some(self.wb_conn), &state, &qs)
            .ok()?;

        let (quality, q_conf) = resp.score("setup_quality").unwrap_or((1.5, 0.5));
        let (stance, s_conf) = resp.choice("position_stance").unwrap_or(("standard", 0.5));
        let compliant = resp.noul("discipline_compliant").unwrap_or(0.5);
        let conf = q_conf.min(s_conf);
        let stance_label = match stance {
            "half_size" => "半仓试错",
            "defer" => "暂缓介入",
            _ => "标准定仓",
        };

        let assess = json!({
            "model": resp.model,
            "setup_quality": quality,
            "position_stance": stance,
            "position_stance_label": stance_label,
            "discipline_compliant": compliant,
            "confidence": conf,
            "escalated_to_llm": false,
            "latency_ms": resp.latency_ms,
        });
        Some((assess, conf, resp.model))
    }

    fn enrich_plan_thesis_with_llm(
        &mut self,
        symbol: &str,
        base_thesis: &str,
        levels_evi: &str,
        risk_evi: &str,
    ) -> Option<(String, String)> {
        let reply = self
            .gateway
            .complete(
                Some(self.wb_conn),
                GatewayModeTier::Strong,
                "你是交易计划定仓助手，严禁编造任何数值，仅基于给定数据用100字内中文提炼执行要点并引用 evidence_id。",
                &[ChatMessage {
                    role: "user".into(),
                    content: format!(
                        "标的：{symbol}\n基础测算：{base_thesis}\n证据ID：{levels_evi}, {risk_evi}"
                    ),
                }],
                &[],
            )
            .ok()?;
        let text = reply.content.trim();
        if text.is_empty() {
            None
        } else {
            Some((text.to_string(), reply.model_used))
        }
    }

    fn assess_review_with_jev(
        &mut self,
        day: &str,
        fill_count: usize,
        linked_count: usize,
        adherence_pct: f64,
        bias_tags: &[&str],
        active_rules_count: usize,
    ) -> Option<(Value, f64, String)> {
        let mut qs = BTreeMap::new();
        qs.insert(
            "discipline_grade".into(),
            JevQuestion::Score {
                instructions: "Grade today's trading discipline and plan adherence.".into(),
                criteria: vec![
                    "poor".into(),
                    "fair".into(),
                    "good".into(),
                    "excellent".into(),
                ],
            },
        );
        qs.insert(
            "primary_bias".into(),
            JevQuestion::Choice {
                instructions: "Identify the primary behavioral execution pattern today.".into(),
                criteria: json!({
                    "disciplined": "Executed strictly according to pre-market plans",
                    "fomo_chasing": "Unplanned impulsive buying / chasing",
                    "overtrading": "Excessive fill frequency relative to plans",
                    "stop_loss_hesitation": "Failed to follow stop-loss discipline",
                    "no_trades": "No fills recorded today"
                }),
            },
        );
        qs.insert(
            "needs_rule_tightening".into(),
            JevQuestion::Noul {
                instructions: "Should the trader tighten or add a procedural risk rule based on today's adherence?".into(),
            },
        );

        let state = json!({
            "day": day,
            "fill_count": fill_count,
            "linked_count": linked_count,
            "adherence_pct": adherence_pct,
            "bias_tags": bias_tags,
            "active_rules_count": active_rules_count
        });
        let resp = self
            .gateway
            .decide_with_jev(Some(self.wb_conn), &state, &qs)
            .ok()?;

        let (grade, g_conf) = resp.score("discipline_grade").unwrap_or((2.0, 0.5));
        let (bias, b_conf) = resp.choice("primary_bias").unwrap_or(("disciplined", 0.5));
        let tighten = resp.noul("needs_rule_tightening").unwrap_or(0.0);
        let conf = g_conf.min(b_conf);
        let bias_label = match bias {
            "fomo_chasing" => "计划外追单冲动",
            "overtrading" => "过度交易倾向",
            "stop_loss_hesitation" => "止损执行犹豫",
            "no_trades" => "空仓观望",
            _ => "纪律执行良好",
        };

        let assess = json!({
            "model": resp.model,
            "discipline_grade": grade,
            "primary_bias": bias,
            "primary_bias_label": bias_label,
            "needs_rule_tightening": tighten,
            "confidence": conf,
            "escalated_to_llm": false,
            "latency_ms": resp.latency_ms,
        });
        Some((assess, conf, resp.model))
    }

    fn enrich_review_with_llm(
        &mut self,
        base_summary: &str,
        exec_evi: &str,
        rules_evi: &str,
    ) -> Option<(String, String)> {
        let reply = self
            .gateway
            .complete(
                Some(self.wb_conn),
                GatewayModeTier::Strong,
                "你是盘后交易复盘教练，严禁编造数字，基于事实给出120字内中文复盘点评与改进建议，并保留 evidence_id。",
                &[ChatMessage {
                    role: "user".into(),
                    content: format!(
                        "复盘事实：{base_summary}\n证据ID：{exec_evi}, {rules_evi}"
                    ),
                }],
                &[],
            )
            .ok()?;
        let text = reply.content.trim();
        if text.is_empty() {
            None
        } else {
            Some((text.to_string(), reply.model_used))
        }
    }

    fn load_thread_context(
        &self,
        thread_id: &str,
    ) -> (Vec<ChatMessage>, Option<Value>, Option<FlowRequest>) {
        let Ok(mut stmt) = self.wb_conn.prepare(
            "SELECT role, content, artifact_json, created_at FROM harness_steps
             WHERE thread_id = ?1 ORDER BY rowid DESC LIMIT 8",
        ) else {
            return (Vec::new(), None, None);
        };
        let Ok(rows) = stmt.query_map(params![thread_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, String>(3)?,
            ))
        }) else {
            return (Vec::new(), None, None);
        };
        let mut collected: Vec<_> = rows.filter_map(Result::ok).collect();
        collected.reverse();
        let mut prior_flow = None;

        let mut prior_candidates: Option<Value> = None;
        let mut msgs = Vec::new();
        for (role, content, art_raw, created_at) in &collected {
            if role == "user" {
                prior_flow = chrono::DateTime::parse_from_rfc3339(created_at)
                    .ok()
                    .and_then(|stamp| {
                        FlowRequest::detect(
                            content,
                            prior_flow.as_ref(),
                            stamp.with_timezone(&crate::model::shanghai()).date_naive(),
                        )
                    });
            }
            if let Some(raw) = art_raw
                && let Ok(arts) = serde_json::from_str::<Vec<Value>>(raw)
            {
                for a in arts {
                    if a["kind"] == "candidates"
                        && a["payload"]["hits"]
                            .as_array()
                            .is_some_and(|h| !h.is_empty())
                    {
                        prior_candidates = Some(a["payload"].clone());
                    }
                }
            }
            let norm_role = if role == "user" { "user" } else { "assistant" };
            let trimmed: String = content.chars().take(1200).collect();
            if !trimmed.is_empty() {
                msgs.push(ChatMessage {
                    role: norm_role.into(),
                    content: trimmed,
                });
            }
        }
        (msgs, prior_candidates, prior_flow)
    }
}

fn rank_followup_candidates(prev_payload: &Value, top_k: usize) -> Vec<Value> {
    let Some(hits) = prev_payload["hits"].as_array() else {
        return Vec::new();
    };
    let mut scored: Vec<(f64, Value)> = hits
        .iter()
        .map(|h| {
            let lbc = h["evidence"]["lbc"].as_f64().unwrap_or(1.0);
            let turnover = h["evidence"]["turnover_rate"].as_f64().unwrap_or(8.0);
            let seal_wan = h["evidence"]["seal_wan"].as_f64().unwrap_or(0.0);
            let board_tag = h["board_tag"].as_str().unwrap_or("");
            let blast_penalty = if board_tag.contains("炸板 0次") {
                25.0
            } else if board_tag.contains("炸板 1次") {
                5.0
            } else {
                -15.0
            };
            let turn_score = if (4.0..=18.0).contains(&turnover) {
                20.0
            } else if turnover < 4.0 {
                10.0
            } else {
                5.0
            };
            let seal_score = (seal_wan / 5000.0).min(25.0);
            // Prefer 2~3连板 active leaders or clean early-seal 首板
            let board_score = if (2.0..=4.0).contains(&lbc) {
                35.0
            } else if lbc >= 5.0 {
                20.0
            } else {
                18.0
            };
            let total = board_score + blast_penalty + turn_score + seal_score;
            let mut enriched = h.clone();
            if let Some(obj) = enriched.as_object_mut() {
                obj.insert("rank_score".into(), json!((total * 10.0).round() / 10.0));
            }
            (total, enriched)
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored.into_iter().take(top_k).map(|(_, v)| v).collect()
}

fn format_followup_candidates_context(picks: &[Value], levels: &[Value]) -> String {
    let mut out = Vec::new();
    for (idx, h) in picks.iter().enumerate() {
        let sym = h["symbol"].as_str().unwrap_or("");
        let name = h["name"].as_str().unwrap_or("");
        let close = h["close"].as_f64().unwrap_or(0.0);
        let pct = h["pct_chg"].as_f64().unwrap_or(0.0);
        let sec = h["sector"].as_str().unwrap_or("-");
        let board = h["board_tag"].as_str().unwrap_or("");
        let seal = h["evidence"]["seal_wan"].as_f64().unwrap_or(0.0);
        let turn = h["evidence"]["turnover_rate"].as_f64().unwrap_or(0.0);
        let cons = h["concepts"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str())
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .unwrap_or_default();
        let lvl = levels.iter().find(|l| l["symbol"].as_str() == Some(sym));
        let lvl_str = if let Some(l) = lvl {
            format!(
                " · 20日支撑 ¥{:.2} / ATR ¥{:.2}",
                l["support"].as_f64().unwrap_or(close * 0.94),
                l["atr"].as_f64().unwrap_or(close * 0.03)
            )
        } else {
            String::new()
        };
        out.push(format!(
            "{}. {sym} {name} | 现价 ¥{close:.2} ({pct:+.2}%) | 行业:{sec} | {board} | 封单:{seal:.0}万 · 换手:{turn:.2}% | 题材:[{cons}]{lvl_str}",
            idx + 1
        ));
    }
    out.join("\n")
}

fn format_offline_followup_recommendation(
    picks: &[Value],
    levels: &[Value],
    acct_trace: &ToolCallResult,
    traces: &[ToolCallResult],
) -> String {
    let Some(first) = picks.first() else {
        return "上轮候选池为空，无法进一步筛选推荐标的。".into();
    };
    let sym = first["symbol"].as_str().unwrap_or("");
    let name = first["name"].as_str().unwrap_or("");
    let close = first["close"].as_f64().unwrap_or(0.0);
    let sec = first["sector"].as_str().unwrap_or("-");
    let board = first["board_tag"].as_str().unwrap_or("涨停");
    let seal = first["evidence"]["seal_wan"].as_f64().unwrap_or(0.0);
    let turn = first["evidence"]["turnover_rate"].as_f64().unwrap_or(0.0);
    let cons = first["concepts"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str())
                .take(4)
                .collect::<Vec<_>>()
                .join("、")
        })
        .unwrap_or_else(|| "市场主线".into());

    let lvl = levels.iter().find(|l| l["symbol"].as_str() == Some(sym));
    let support = lvl
        .and_then(|l| l["support"].as_f64())
        .unwrap_or((close * 0.94 * 100.0).round() / 100.0);
    let stop_loss = ((close * 0.94).max(support) * 100.0).round() / 100.0;
    let evis: Vec<String> = traces.iter().map(|t| t.evidence_id.clone()).collect();

    let runners: String = picks
        .iter()
        .skip(1)
        .take(2)
        .map(|h| {
            format!(
                "• {} {}（¥{:.2} · {} · {}）",
                h["name"].as_str().unwrap_or(""),
                h["symbol"].as_str().unwrap_or(""),
                h["close"].as_f64().unwrap_or(0.0),
                h["sector"].as_str().unwrap_or("-"),
                h["board_tag"].as_str().unwrap_or("")
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    format!(
        "【基于上轮涨停池的明早开盘重点观察推荐（量化研究参考，不构成投资建议）】\n\n\
        首选观察：**{name} ({sym})**\n\
        • 所属板块与题材：{sec}（核心概念：{cons}）\n\
        • 涨停强度特征：{board} · 封单 {seal:.0} 万元 · 换手率 {turn:.2}%\n\
        • 明早竞价观察区间：若竞价高开 +1.5% ~ +5.0% 且开盘 10 分钟分时均线上方放量承接，优先关注；若大幅高开超 +7% 或低开破分时均线则放弃追高。\n\
        • 风控参考位：20日参考支撑 ¥{support:.2}，短线严格止损参考 ¥{stop_loss:.2}。\n\
        • 账户校验：{}。\n\n\
        同梯队备选观察：\n{runners}\n\n\
        证据溯源：{:?}",
        acct_trace.summary, evis
    )
}

fn friendly_tool_label(tool_name: &str) -> &'static str {
    match tool_name {
        "skill.list" => "查看内置选股策略库",
        "skill.run" => "运行量化策略筛选",
        "backtest.run" => "执行历史组合回测",
        "market.screen" => "扫描全市场实时行情",
        "market.fund_flow" => "核对大盘和行业资金流",
        "market.industry_leaders" => "查询行业成分与个股排名",
        "market.sync_bars" => "拉取全市场与 90 日历史 K 线",
        "market.levels" => "测算支撑阻力位与波动风控",
        "market.snapshot" => "获取标的实时盘口快照",
        "ledger.account_summary" => "核对账户可用资金与持仓",
        "memory.query_entity" => "查阅标的长期研究档案",
        "memory.query_rules" => "核对生效中的交易纪律规则",
        "mcp.flash_news" => "扫描热点题材与市场快讯",
        _ => "执行定量分析",
    }
}

fn format_tool_args_hint(tool_name: &str, args: &Value) -> String {
    match tool_name {
        "skill.run" | "backtest.run" => args["skill_id"]
            .as_str()
            .map(|s| format!("策略：{s}"))
            .unwrap_or_else(|| "准备执行策略".into()),
        "market.levels" | "market.snapshot" | "memory.query_entity" => args["symbol"]
            .as_str()
            .map(|s| format!("标的：{s}"))
            .unwrap_or_default(),
        "market.screen" => args["query"]
            .as_str()
            .map(|q| format!("条件：{q}"))
            .unwrap_or_default(),
        _ => "读取中…".into(),
    }
}

fn watcher_action_label(action: &str) -> &'static str {
    match action {
        "tighten_stop" => "上移/收紧止损",
        "take_profit_partial" => "分批止盈",
        "prepare_entry" => "准备介入",
        "risk_alert" => "高风险警示",
        _ => "持有观察",
    }
}

fn risk_severity_label(score: f64) -> &'static str {
    if score >= 2.5 {
        "极高风险"
    } else if score >= 1.5 {
        "高风险"
    } else if score >= 0.75 {
        "中等风险"
    } else {
        "低风险"
    }
}

fn infer_skill_from_prompt(prompt: &str) -> &'static str {
    if prompt.contains("回踩") {
        "af/quiet-pullback"
    } else if prompt.contains("多头") || prompt.contains("均线") {
        "af/ma-bullish-start"
    } else if prompt.contains("新高") {
        "af/high-retest"
    } else if prompt.contains("首阴") || prompt.contains("反包") {
        "af/first-yin-rebound"
    } else {
        "af/volume-breakout"
    }
}

fn build_skill_draft(base_skill_id: &str, prompt: &str) -> Value {
    let clean_name: String = prompt.chars().take(16).collect();
    let slug = format!("harness-{}", Utc::now().timestamp() % 10000);
    json!({
        "slug": slug,
        "name": if clean_name.trim().is_empty() { "Harness 沉淀策略".into() } else { format!("沉淀 · {}", clean_name.trim()) },
        "base_skill_id": base_skill_id,
        "category": "trend_breakout",
        "logic_md": format!("源自选股 Harness 研究指令「{}」，基于 `{}` 校验与回测验证后固化。", prompt.trim(), base_skill_id)
    })
}

fn compact_market_screen_digest(data: &Value) -> String {
    let target_date = data["target_date"].as_str().unwrap_or("");
    let hits = data["hits"].as_array().cloned().unwrap_or_default();
    let mut lines = vec![format!("交易日：{target_date}，共命中 {} 只", hits.len())];

    if let Some(secs) = data["sector_groups"].as_array()
        && !secs.is_empty()
    {
        lines.push("\n【所属行业板块汇总】".into());
        for g in secs.iter().take(18) {
            let name = g["name"].as_str().unwrap_or("");
            let cnt = g["count"].as_u64().unwrap_or(0);
            let stocks = g["stocks"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str())
                        .take(8)
                        .collect::<Vec<_>>()
                        .join("、")
                })
                .unwrap_or_default();
            lines.push(format!("- {name} ({cnt}只): {stocks}"));
        }
    }

    if let Some(cons) = data["concept_groups"].as_array()
        && !cons.is_empty()
    {
        lines.push("\n【高频热点题材汇总】".into());
        for g in cons.iter().take(12) {
            let name = g["name"].as_str().unwrap_or("");
            let cnt = g["count"].as_u64().unwrap_or(0);
            let stocks = g["stocks"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str())
                        .take(6)
                        .collect::<Vec<_>>()
                        .join("、")
                })
                .unwrap_or_default();
            lines.push(format!("- {name} ({cnt}只): {stocks}"));
        }
    }

    lines.push("\n【明细样本（含概念标签与连板）】".into());
    for h in hits.iter().take(45) {
        let sym = h["symbol"].as_str().unwrap_or("");
        let nm = h["name"].as_str().unwrap_or("");
        let close = h["close"].as_f64().unwrap_or(0.0);
        let pct = h["pct_chg"].as_f64().unwrap_or(0.0);
        let sec = h["sector"].as_str().unwrap_or("-");
        let board = h["board_tag"].as_str().unwrap_or("");
        let cons = h["concepts"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str())
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .unwrap_or_default();
        lines.push(format!(
            "• {sym} {nm} | 现价 ¥{close:.2} ({pct:+.2}%) | 行业:{sec} | {board} | 题材:[{cons}]"
        ));
    }
    lines.join("\n")
}

fn format_deterministic_theme_summary(data: &Value, evidence_id: &str) -> String {
    let target_date = data["target_date"].as_str().unwrap_or("");
    let hits_cnt = data["hits"].as_array().map_or(0, Vec::len);
    let mut out = vec![format!(
        "全市场实时扫描完成（{target_date} · 共命中 {hits_cnt} 只，证据 `{evidence_id}`）："
    )];

    if let Some(secs) = data["sector_groups"].as_array()
        && !secs.is_empty()
    {
        out.push("\n【按行业板块分类】".into());
        for g in secs.iter().take(12) {
            let name = g["name"].as_str().unwrap_or("");
            let cnt = g["count"].as_u64().unwrap_or(0);
            let stocks = g["stocks"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str())
                        .take(8)
                        .collect::<Vec<_>>()
                        .join("、")
                })
                .unwrap_or_default();
            out.push(format!("• {name}（{cnt}只）：{stocks}"));
        }
    }

    if let Some(cons) = data["concept_groups"].as_array()
        && !cons.is_empty()
    {
        out.push("\n【按核心题材聚类】".into());
        for g in cons.iter().take(8) {
            let name = g["name"].as_str().unwrap_or("");
            let cnt = g["count"].as_u64().unwrap_or(0);
            let stocks = g["stocks"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str())
                        .take(6)
                        .collect::<Vec<_>>()
                        .join("、")
                })
                .unwrap_or_default();
            out.push(format!("• {name}（{cnt}只）：{stocks}"));
        }
    }

    out.push(
        "\n可在右侧画布点击任意行业/题材标签快速过滤，或点击「K 线 / 起草计划」联动盯盘。".into(),
    );
    out.join("\n")
}

fn friendly_skill_title(skill_id: &str) -> &str {
    match skill_id {
        "af/quiet-pullback" => "缩量回踩",
        "af/ma-bullish-start" => "均线多头",
        "af/high-retest" => "前高回踩",
        "af/volume-breakout" => "放量突破",
        "af/first-yin-rebound" => "首阴反包",
        "af/announcement-resonance" => "公告共振",
        "af/earnings-surprise" => "业绩超预期",
        "af/ab-compare" => "A/B对照",
        _ => skill_id,
    }
}

fn trace_hits(trace: &ToolCallResult) -> Option<&Vec<Value>> {
    trace
        .data
        .get("hits")
        .and_then(|v| v.as_array())
        .filter(|arr| !arr.is_empty())
}

fn append_best_candidate_artifacts(
    artifacts: &mut Vec<HarnessArtifact>,
    chosen_skill: &str,
    prompt: &str,
    traces: &[ToolCallResult],
    explicit_skill: Option<&str>,
) {
    let skill_traces: Vec<&ToolCallResult> = traces
        .iter()
        .filter(|t| t.tool_name == "skill.run")
        .collect();
    let winning_skills: Vec<&ToolCallResult> = skill_traces
        .iter()
        .copied()
        .filter(|t| trace_hits(t).is_some())
        .collect();

    if explicit_skill.is_none() && winning_skills.len() > 1 {
        let mut by_sym: std::collections::HashMap<String, (Vec<String>, Value)> =
            std::collections::HashMap::new();
        let mut target_date = String::new();
        let mut max_evaluated = 0u64;
        let mut max_total = 0u64;
        let mut first_sid = chosen_skill.to_string();

        for (idx, t) in winning_skills.iter().enumerate() {
            let sid = t.data["skill_id"].as_str().unwrap_or(chosen_skill);
            if idx == 0 {
                first_sid = sid.to_string();
            }
            if target_date.is_empty() {
                target_date = t.data["target_date"].as_str().unwrap_or("").to_string();
            }
            max_evaluated = max_evaluated.max(t.data["evaluated_count"].as_u64().unwrap_or(0));
            max_total = max_total.max(t.data["total_universe"].as_u64().unwrap_or(0));
            let sname = friendly_skill_title(sid).to_string();
            if let Some(hits) = trace_hits(t) {
                for h in hits {
                    let Some(sym) = h["symbol"].as_str() else {
                        continue;
                    };
                    let entry = by_sym
                        .entry(sym.to_string())
                        .or_insert_with(|| (Vec::new(), h.clone()));
                    if !entry.0.contains(&sname) {
                        entry.0.push(sname.clone());
                    }
                }
            }
        }

        let mut merged_hits: Vec<(usize, f64, Value)> = by_sym
            .into_values()
            .map(|(names, mut obj)| {
                let pct = obj["pct_chg"].as_f64().unwrap_or(0.0);
                let resonance = names.len();
                obj["board_tag"] = json!(format!("命中：{}", names.join(" · ")));
                obj["rank_score"] = json!((resonance as f64) * 100.0 + pct);
                (resonance, pct, obj)
            })
            .collect();
        merged_hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.total_cmp(&a.1)));
        let hits_vec: Vec<Value> = merged_hits.into_iter().map(|(_, _, v)| v).collect();

        artifacts.push(HarnessArtifact {
            kind: "candidates".into(),
            title: "选股结果 · 多策略组合精选".into(),
            payload: json!({
                "skill_id": "multi_strategy",
                "target_date": target_date,
                "evaluated_count": max_evaluated,
                "total_universe": max_total,
                "hits": hits_vec,
            }),
            skill_draft: Some(build_skill_draft(&first_sid, prompt)),
        });

        let mut seen_sids = std::collections::HashSet::new();
        for t in winning_skills {
            let sid = t.data["skill_id"].as_str().unwrap_or(chosen_skill);
            if seen_sids.insert(sid.to_string()) {
                artifacts.push(HarnessArtifact {
                    kind: "candidates".into(),
                    title: format!("选股结果 · {sid}"),
                    payload: t.data.clone(),
                    skill_draft: Some(build_skill_draft(sid, prompt)),
                });
            }
        }
        return;
    }

    if let Some(best) = winning_skills
        .iter()
        .copied()
        .find(|t| t.data["skill_id"].as_str() == Some(chosen_skill))
        .or_else(|| {
            winning_skills
                .iter()
                .copied()
                .max_by_key(|t| trace_hits(t).map_or(0, Vec::len))
        })
    {
        let sid = best.data["skill_id"].as_str().unwrap_or(chosen_skill);
        artifacts.push(HarnessArtifact {
            kind: "candidates".into(),
            title: format!("选股结果 · {sid}"),
            payload: best.data.clone(),
            skill_draft: Some(build_skill_draft(sid, prompt)),
        });
        return;
    }

    if let Some(ms_trace) = traces
        .iter()
        .rfind(|t| t.tool_name == "market.screen" && trace_hits(t).is_some())
    {
        artifacts.push(HarnessArtifact {
            kind: "candidates".into(),
            title: "全市场筛选结果".into(),
            payload: ms_trace.data.clone(),
            skill_draft: None,
        });
        return;
    }

    if let Some(eval_trace) = skill_traces.last().copied() {
        let sid = eval_trace.data["skill_id"].as_str().unwrap_or(chosen_skill);
        artifacts.push(HarnessArtifact {
            kind: "candidates".into(),
            title: format!("选股结果 · {sid}"),
            payload: eval_trace.data.clone(),
            skill_draft: Some(build_skill_draft(sid, prompt)),
        });
    } else if let Some(ms_trace) = traces.iter().rfind(|t| t.tool_name == "market.screen") {
        let is_cands = ms_trace.data.get("hits").is_some();
        artifacts.push(HarnessArtifact {
            kind: if is_cands {
                "candidates".into()
            } else {
                "whole_market".into()
            },
            title: "全市场筛选结果".into(),
            payload: ms_trace.data.clone(),
            skill_draft: None,
        });
    }
}

fn format_deterministic_traces_fallback(
    traces: &[ToolCallResult],
    artifacts: &[HarnessArtifact],
    jev_meta: Option<&Value>,
) -> String {
    let mut level_map: std::collections::HashMap<String, (f64, f64, f64)> =
        std::collections::HashMap::new();
    for t in traces.iter().filter(|t| t.tool_name == "market.levels") {
        if let (Some(sym), Some(sup), Some(res), Some(atr)) = (
            t.data["symbol"].as_str(),
            t.data["support"].as_f64(),
            t.data["resistance"].as_f64(),
            t.data["atr"].as_f64(),
        ) {
            level_map.insert(sym.to_string(), (sup, res, atr));
        }
    }

    let header = if let Some(meta) = jev_meta {
        format!(
            "JEV 决策路由已完成（{} · 置信度 {:.0}% · {}ms），",
            meta["matched_skill"].as_str().unwrap_or("auto"),
            meta["confidence"].as_f64().unwrap_or(0.0) * 100.0,
            meta["latency_ms"].as_u64().unwrap_or(0)
        )
    } else {
        String::new()
    };

    if let Some(cand_art) = artifacts.iter().find(|a| {
        a.kind == "candidates" && a.payload["hits"].as_array().is_some_and(|h| !h.is_empty())
    }) {
        let hits = cand_art.payload["hits"]
            .as_array()
            .expect("checked non-empty");
        let mut lines = vec![format!(
            "{header}已完成本轮选股研究（**{}**，共命中 **{}** 只，以下为重点候选摘要）：",
            cand_art.title,
            hits.len()
        )];
        for h in hits.iter().take(5) {
            let sym = h["symbol"].as_str().unwrap_or("");
            let nm = h["name"].as_str().unwrap_or("");
            let close = h["close"].as_f64().unwrap_or(0.0);
            let pct = h["pct_chg"].as_f64().unwrap_or(0.0);
            let tag = h["board_tag"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| h["sector"].as_str())
                .unwrap_or("");
            let lvl_note = level_map
                .get(sym)
                .map(|(s, r, a)| format!(" · 20日支撑 ¥{s:.2} / 压力 ¥{r:.2} / ATR ¥{a:.2}"))
                .unwrap_or_default();
            if tag.is_empty() {
                lines.push(format!(
                    "• **{sym} {nm}** · ¥{close:.2} ({pct:+.2}%){lvl_note}"
                ));
            } else {
                lines.push(format!(
                    "• **{sym} {nm}** · ¥{close:.2} ({pct:+.2}%) · {tag}{lvl_note}"
                ));
            }
        }
        lines.push(
            "\n完整候选明细与关键指标已在右侧画布展开，可点击任意标的查看 K 线或「起草计划」（仅作量化研究与盘前观察参考，不构成投资建议）。".into(),
        );
        return lines.join("\n");
    }

    format!(
        "{header}本轮策略条件下暂未命中候选标的（已核对多策略规则与最新行情）。可切换其他选股心法、放宽条件，或开启左上角「全市场 AI 选股」；完整调用记录已在下方「数据溯源」折叠收起。"
    )
}

fn resolve_inline_skill_invocation(
    wb_conn: &Connection,
    prompt: &str,
    explicit_skill_id: Option<&str>,
) -> Option<String> {
    if let Some(sid) = explicit_skill_id
        && !sid.trim().is_empty()
    {
        return None;
    }
    let skills = SkillService::new(wb_conn).list_skills().ok()?;
    let lower = prompt.to_lowercase();
    let mut matched_ids = Vec::new();

    for s in &skills {
        let sid_low = s.id.to_lowercase();
        let name_low = s.name.to_lowercase();
        let short_name = name_low
            .split(['（', '(', ' ', '/'])
            .next()
            .unwrap_or("")
            .trim();
        let hit_id = lower.contains(&format!("/{sid_low}"))
            || lower.contains(&format!("@{sid_low}"))
            || lower.contains(&sid_low);
        let hit_name = (!name_low.is_empty()
            && (lower.contains(&format!("/{name_low}"))
                || lower.contains(&format!("@{name_low}"))))
            || (short_name.chars().count() >= 2
                && (lower.contains(&format!("/{short_name}"))
                    || lower.contains(&format!("@{short_name}"))));
        if (hit_id || hit_name) && !matched_ids.contains(&s.id) {
            matched_ids.push(s.id.clone());
        }
    }

    if matched_ids.len() == 1 {
        matched_ids.into_iter().next()
    } else {
        None
    }
}
