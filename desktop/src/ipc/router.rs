use super::protocol::{RpcRequest, RpcResponse};
use crate::{
    ai::planner::DeterministicPlanner,
    backtest::engine::{BacktestConfig, BacktestEngine},
    lab,
    lab::dsl::{BarData, Condition},
    market::{alert::AlertEngine, feed::current_session},
    storage::WorkbenchDb,
    trade::{
        broker::{BrokerAdapter, OrderRequest, PaperBroker},
        ledger::LedgerService,
        plan::{PlanService, TradePlan, calculate_position_size},
        watchlist::WatchlistService,
    },
};
use anyhow::{Context, Result, bail};
use chrono::{Datelike, Utc};
use serde_json::{Value, json};
use std::{collections::HashMap, path::Path};

pub struct RpcRouter;

impl RpcRouter {
    pub fn handle(dir: &Path, req: RpcRequest) -> RpcResponse {
        let id = req.id;
        match Self::dispatch(dir, &req.op, &req.payload) {
            Ok(val) => RpcResponse::success(id, val),
            Err(e) => RpcResponse::failure(id, "RPC_ERROR", &format!("{:#}", e)),
        }
    }

    fn dispatch(dir: &Path, op: &str, payload: &Value) -> Result<Value> {
        if op.starts_with("lab.") {
            // Older clients wrap a full --lab request inside the RPC payload.
            return lab::call(dir, payload);
        }
        if matches!(
            op.split('.').next(),
            Some("data" | "file" | "chat" | "desk" | "engine" | "flow" | "schedule" | "skill")
        ) {
            return lab::dispatch(dir, op, payload);
        }
        let wb = WorkbenchDb::open(dir)?;

        if matches!(op, "trade.review.day" | "trade.review.save") {
            let account = payload["account_id"].as_i64().unwrap_or(1);
            let day = match payload.get("day") {
                Some(value) => chrono::NaiveDate::parse_from_str(
                    value.as_str().context("复盘日期无效")?,
                    "%Y-%m-%d",
                )?,
                None => Utc::now()
                    .with_timezone(&crate::model::shanghai())
                    .date_naive(),
            }
            .to_string();
            if op == "trade.review.save" {
                wb.save_daily_note(
                    account,
                    &day,
                    payload["content"].as_str().context("缺少笔记内容")?,
                    payload["previous"].as_str().context("缺少笔记原文")?,
                )?;
                return Ok(json!({"day": day}));
            }
            let content = wb.daily_note(account, &day)?;
            let execution = crate::trade::review::DayExecution::load(&wb.conn, account, day)?;
            return Ok(json!({"execution": execution, "content": content}));
        }

        // 1. Trade Watchlist Domain
        if op.starts_with("trade.watchlist.") {
            let svc = WatchlistService::new(&wb.conn);
            match op {
                "trade.watchlist.list" => {
                    let list = svc.list_watchlists()?;
                    return Ok(serde_json::to_value(list)?);
                }
                "trade.watchlist.create" => {
                    let name = payload["name"].as_str().context("缺少自选组名称")?;
                    let wl = svc.create_watchlist(name)?;
                    return Ok(serde_json::to_value(wl)?);
                }
                "trade.watchlist.delete" => {
                    let id = payload["id"].as_i64().context("缺少自选组ID")?;
                    svc.delete_watchlist(id)?;
                    return Ok(json!({"deleted": id}));
                }
                "trade.watchlist.items" => {
                    let wl_id = payload["watchlist_id"].as_i64().unwrap_or(1);
                    let items = svc.get_items(wl_id)?;
                    return Ok(serde_json::to_value(items)?);
                }
                "trade.watchlist.add_item" => {
                    let wl_id = payload["watchlist_id"].as_i64().unwrap_or(1);
                    let symbol = payload["symbol"].as_str().context("缺少股票代码")?;
                    let note = payload["note"].as_str();
                    let tags: Vec<String> =
                        serde_json::from_value(payload["tags"].clone()).unwrap_or_default();
                    let item = svc.add_item(wl_id, symbol, None, &tags, note)?;
                    return Ok(serde_json::to_value(item)?);
                }
                "trade.watchlist.remove_item" => {
                    let wl_id = payload["watchlist_id"].as_i64().unwrap_or(1);
                    let symbol = payload["symbol"].as_str().context("缺少股票代码")?;
                    svc.remove_item(wl_id, symbol)?;
                    return Ok(json!({"removed": symbol}));
                }
                _ => bail!("未知自选操作: {}", op),
            }
        }

        // 2. Trade Plan Domain
        if op.starts_with("trade.plan.") {
            let svc = PlanService::new(&wb.conn);
            match op {
                "trade.plan.list" => {
                    let aid = payload["account_id"].as_i64();
                    let status = payload["status"].as_str();
                    let plans = svc.list_plans(aid, status)?;
                    return Ok(serde_json::to_value(plans)?);
                }
                "trade.plan.save" => {
                    let plan: TradePlan =
                        serde_json::from_value(payload.clone()).context("计划数据格式无效")?;
                    let plan_id = svc.save_plan(&plan)?;
                    return Ok(json!({"id": plan_id}));
                }
                "trade.plan.update_status" => {
                    let id = payload["id"].as_i64().context("缺少计划ID")?;
                    let st = payload["status"].as_str().context("缺少计划新状态")?;
                    svc.update_status(id, st)?;
                    return Ok(json!({"id": id, "status": st}));
                }
                "trade.plan.calculate_position" => {
                    let total_assets = if let Some(id) = payload["account_id"].as_i64() {
                        LedgerService::new(&wb.conn)
                            .get_account_summary(id)?
                            .total_asset
                    } else {
                        payload["total_assets"].as_f64().unwrap_or(1000000.0)
                    };
                    let max_risk = payload["max_risk_amt"].as_f64().unwrap_or(10000.0);
                    let entry_price = payload["entry_price"].as_f64().context("缺少买入价格")?;
                    let stop_loss = payload["stop_loss"].as_f64().context("缺少止损价格")?;
                    let target = payload["target_price"].as_f64();
                    let res = calculate_position_size(
                        total_assets,
                        max_risk,
                        entry_price,
                        stop_loss,
                        target,
                    )?;
                    return Ok(serde_json::to_value(res)?);
                }
                _ => bail!("未知计划操作: {}", op),
            }
        }

        // 3. Trade Ledger Domain
        if op.starts_with("trade.ledger.") {
            let svc = LedgerService::new(&wb.conn);
            match op {
                "trade.ledger.accounts" => {
                    let accounts = svc.list_accounts()?;
                    return Ok(serde_json::to_value(accounts)?);
                }
                "trade.ledger.summary" => {
                    let aid = payload["account_id"].as_i64().unwrap_or(1);
                    let summary = svc.get_account_summary(aid)?;
                    return Ok(serde_json::to_value(summary)?);
                }
                "trade.ledger.fills" => {
                    let aid = payload["account_id"].as_i64().unwrap_or(1);
                    let limit = payload["limit"].as_i64().unwrap_or(50);
                    let fills = svc.list_fills(aid, limit)?;
                    return Ok(serde_json::to_value(fills)?);
                }
                "trade.ledger.import_csv" => {
                    let aid = payload["account_id"].as_i64().unwrap_or(1);
                    let csv = payload["csv"].as_str().context("缺少CSV内容")?;
                    let imported = svc.import_csv(aid, csv)?;
                    return Ok(json!({"imported_count": imported}));
                }
                _ => bail!("未知账本操作: {}", op),
            }
        }

        // 4. Trade Broker Domain
        if op.starts_with("trade.broker.") {
            let ledger = LedgerService::new(&wb.conn);
            let broker = PaperBroker::new(ledger, None);
            match op {
                "trade.broker.preview" => {
                    let req: OrderRequest =
                        serde_json::from_value(payload.clone()).context("委托参数无效")?;
                    let preview = broker.preview_order(&req)?;
                    return Ok(serde_json::to_value(preview)?);
                }
                "trade.broker.submit" => {
                    let req: OrderRequest =
                        serde_json::from_value(payload.clone()).context("委托参数无效")?;
                    let token = payload["confirm_token"]
                        .as_str()
                        .unwrap_or("manual_confirm");
                    let receipt = broker.submit_order(&req, token)?;
                    return Ok(serde_json::to_value(receipt)?);
                }
                _ => bail!("未知券商适配操作: {}", op),
            }
        }

        // 5. Market Feed & Alert Domain
        if op.starts_with("market.") {
            match op {
                "market.feed.session" => {
                    let s = current_session(Utc::now());
                    return Ok(json!({
                        "session": format!("{:?}", s),
                        "description": s.description(),
                        "is_active": s.is_active(),
                    }));
                }
                "market.alert.rules" => {
                    let engine = AlertEngine::new(&wb.conn);
                    let sym = payload["symbol"].as_str();
                    let rules = engine.list_rules(sym)?;
                    return Ok(serde_json::to_value(rules)?);
                }
                "market.alert.events" => {
                    let engine = AlertEngine::new(&wb.conn);
                    let limit = payload["limit"].as_i64().unwrap_or(50);
                    let events = engine.list_events(limit)?;
                    return Ok(serde_json::to_value(events)?);
                }
                "market.profile.list" => {
                    let mut stmt = wb.conn.prepare(
                        "SELECT market_id, name, timezone, currency, lot_size, settlement_days, price_limit_pct, sessions_json, fee_template_json, is_default
                         FROM market_profiles ORDER BY is_default DESC, market_id ASC",
                    )?;
                    let rows = stmt.query_map([], |r| {
                        let sess_str: String = r.get(7)?;
                        let fee_str: String = r.get(8)?;
                        Ok(crate::market::MarketProfile {
                            market_id: r.get(0)?,
                            name: r.get(1)?,
                            timezone: r.get(2)?,
                            currency: r.get(3)?,
                            lot_size: r.get(4)?,
                            settlement_days: r.get(5)?,
                            price_limit_pct: r.get(6)?,
                            sessions: serde_json::from_str(&sess_str).unwrap_or_default(),
                            fee_template: serde_json::from_str(&fee_str).unwrap_or(
                                crate::market::FeeTemplate {
                                    commission_rate: 0.0003,
                                    min_commission: 5.0,
                                    stamp_duty_sell: 0.0005,
                                    transfer_fee_rate: 0.00001,
                                },
                            ),
                            is_default: r.get::<_, i64>(9)? != 0,
                        })
                    })?;
                    let mut list = Vec::new();
                    for r in rows {
                        list.push(r?);
                    }
                    return Ok(serde_json::to_value(list)?);
                }
                "market.macro.indices" => {
                    let quotes = crate::market::profile::generate_macro_indices();
                    return Ok(serde_json::to_value(quotes)?);
                }
                "market.sector.momentum" => {
                    let items = crate::market::sector::generate_sector_momentum();
                    return Ok(serde_json::to_value(items)?);
                }
                "market.narratives.rumors" => {
                    let rumors = crate::market::sector::generate_market_rumors();
                    return Ok(serde_json::to_value(rumors)?);
                }
                _ => bail!("未知行情操作: {}", op),
            }
        }

        // 6. Backtest Domain
        if op == "backtest.run" {
            let config: BacktestConfig = match payload.get("config") {
                Some(value) => serde_json::from_value(value.clone()).context("回测参数无效")?,
                None => BacktestConfig::default(),
            };
            anyhow::ensure!(
                config.initial_cash.is_finite()
                    && config.initial_cash > 0.0
                    && config.max_positions > 0,
                "初始资金和最大持仓数必须大于零"
            );
            let symbols: Vec<String> = serde_json::from_value(payload["symbols"].clone())
                .unwrap_or_else(|_| vec!["600519.SH".into(), "000001.SZ".into()]);

            let engine = BacktestEngine::new(config);

            // Default simple momentum condition if not specified
            let default_entry = Condition::Compare {
                left: crate::lab::dsl::Expr::Close,
                cmp: crate::lab::dsl::CmpOp::Gt,
                right: crate::lab::dsl::Expr::Sma(Box::new(crate::lab::dsl::Expr::Close), 20),
            };

            let entry_cond: Condition = payload["entry_condition"]
                .as_object()
                .and_then(|_| serde_json::from_value(payload["entry_condition"].clone()).ok())
                .unwrap_or(default_entry);

            // Synthesize sample bars or retrieve from market database
            let mut bars_map: HashMap<String, Vec<BarData>> = HashMap::new();
            let mut calendar = Vec::new();

            // Generate sample historical series for demonstration / testing
            let base_date = chrono::NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
            for i in 0..60 {
                let d = base_date + chrono::Duration::days(i);
                if d.weekday() != chrono::Weekday::Sat && d.weekday() != chrono::Weekday::Sun {
                    let d_str = d.format("%Y-%m-%d").to_string();
                    calendar.push(d_str.clone());
                    for (s_idx, sym) in symbols.iter().enumerate() {
                        let base_p = 20.0 + (s_idx as f64) * 10.0;
                        let wave = ((i as f64) * 0.2).sin() * 2.0;
                        let close = base_p + wave + (i as f64) * 0.1;
                        let b = BarData {
                            date: d_str.clone(),
                            open: close * 0.99,
                            high: close * 1.02,
                            low: close * 0.98,
                            close,
                            volume: 100000.0 + (i as f64) * 5000.0,
                        };
                        bars_map.entry(sym.clone()).or_default().push(b);
                    }
                }
            }

            let result = engine.run(&symbols, &bars_map, &calendar, &entry_cond, None)?;
            return Ok(serde_json::to_value(result)?);
        }

        // 7. AI Assistant & Multi-Agent Domain
        if op.starts_with("ai.") {
            let gw_config: crate::ai::LlmConfig = wb
                .get_setting("llm_gateway_config")?
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();

            match op {
                "ai.chat" => {
                    let query = payload["query"].as_str().context("缺少问题输入")?;
                    let reply = DeterministicPlanner::answer_query(query);
                    return Ok(serde_json::to_value(reply)?);
                }
                "ai.agent.run" => {
                    let role = payload["role"].as_str().context("缺少 Agent 角色")?;
                    let mut orch = crate::ai::AgentOrchestrator::new(&wb.conn, gw_config);
                    let res = orch.run_agent(role, payload)?;
                    return Ok(res);
                }
                "ai.command_palette" => {
                    let text = payload["text"].as_str().unwrap_or("今日复盘");
                    let mut orch = crate::ai::AgentOrchestrator::new(&wb.conn, gw_config);
                    let res = orch.command_palette(text)?;
                    return Ok(res);
                }
                "ai.gateway.config" => {
                    return Ok(serde_json::to_value(gw_config)?);
                }
                "ai.gateway.save_config" => {
                    let cfg_val = payload["config"].clone();
                    wb.set_setting("llm_gateway_config", &cfg_val)?;
                    return Ok(json!({"status": "saved"}));
                }
                _ => bail!("未支持的 AI 操作: {}", op),
            }
        }

        // 8. Memory Domain (Procedural, Semantic, Episodic & Proposals)
        if op.starts_with("memory.") {
            let mem = crate::memory::MemoryService::new(&wb.conn);
            match op {
                "memory.rules.list" => {
                    let rules = mem.list_rules()?;
                    return Ok(serde_json::to_value(rules)?);
                }
                "memory.rules.create" => {
                    let code = payload["rule_code"].as_str().context("缺少规则代码")?;
                    let title = payload["title"].as_str().context("缺少规则标题")?;
                    let content = payload["content"].as_str().context("缺少规则内容")?;
                    let category = payload["category"].as_str().unwrap_or("custom");
                    let rule = mem.create_rule(code, title, content, category)?;
                    return Ok(serde_json::to_value(rule)?);
                }
                "memory.rules.update" => {
                    let id = payload["id"].as_i64().context("缺少规则ID")?;
                    let title = payload["title"].as_str().context("缺少规则标题")?;
                    let content = payload["content"].as_str().context("缺少规则内容")?;
                    let category = payload["category"].as_str().unwrap_or("custom");
                    mem.update_rule(id, title, content, category)?;
                    return Ok(json!({"updated": id}));
                }
                "memory.rules.toggle" => {
                    let id = payload["id"].as_i64().context("缺少规则ID")?;
                    let is_active = payload["is_active"].as_bool().unwrap_or(true);
                    mem.toggle_rule(id, is_active)?;
                    return Ok(json!({"toggled": id, "is_active": is_active}));
                }
                "memory.rules.delete" => {
                    let id = payload["id"].as_i64().context("缺少规则ID")?;
                    mem.delete_rule(id)?;
                    return Ok(json!({"deleted": id}));
                }
                "memory.entities.get" => {
                    let symbol = payload["symbol"].as_str().context("缺少股票代码")?;
                    let ent = mem.get_entity(symbol)?;
                    return Ok(serde_json::to_value(ent)?);
                }
                "memory.entities.list" => {
                    let list = mem.list_entities()?;
                    return Ok(serde_json::to_value(list)?);
                }
                "memory.entities.save" => {
                    let ent: crate::memory::SemanticEntity =
                        serde_json::from_value(payload["entity"].clone())?;
                    mem.save_entity(&ent)?;
                    return Ok(json!({"status": "saved", "symbol": ent.symbol}));
                }
                "memory.episodes.list" => {
                    let sym = payload["symbol"].as_str();
                    let limit = payload["limit"].as_u64().unwrap_or(30) as usize;
                    let eps = mem.list_episodes(sym, limit)?;
                    return Ok(serde_json::to_value(eps)?);
                }
                "memory.proposals.list" => {
                    let status = payload["status"].as_str();
                    let props = mem.list_proposals(status)?;
                    return Ok(serde_json::to_value(props)?);
                }
                "memory.proposals.action" => {
                    let id = payload["id"].as_i64().context("缺少提议ID")?;
                    let action = payload["action"].as_str().unwrap_or("accept"); // "accept" or "reject"
                    mem.resolve_proposal(id, action)?;
                    return Ok(json!({"resolved": id, "action": action}));
                }
                "memory.search" => {
                    let q = payload["query"].as_str().unwrap_or("");
                    let search_res = mem.search_memory(q)?;
                    return Ok(serde_json::to_value(search_res)?);
                }
                _ => bail!("未支持的记忆操作: {}", op),
            }
        }

        bail!("未支持的操作: {}", op)
    }
}
