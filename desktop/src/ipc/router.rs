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
        let wb = WorkbenchDb::open(dir)?;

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
                    let total_assets = payload["total_assets"].as_f64().unwrap_or(1000000.0);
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
                _ => bail!("未知行情操作: {}", op),
            }
        }

        // 6. Backtest Domain
        if op == "backtest.run" {
            let config: BacktestConfig =
                serde_json::from_value(payload["config"].clone()).unwrap_or_default();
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

        // 7. AI Assistant Domain
        if op == "ai.chat" {
            let query = payload["query"].as_str().context("缺少问题输入")?;
            let reply = DeterministicPlanner::answer_query(query);
            return Ok(serde_json::to_value(reply)?);
        }

        // 8. Research Lab Domain
        if op.starts_with("lab.")
            || op.starts_with("data.")
            || op.starts_with("engine.")
            || op.starts_with("skill.")
            || op.starts_with("flow.")
            || op.starts_with("desk.")
        {
            let res = lab::call(dir, payload)?;
            return Ok(res);
        }

        bail!("未支持的操作: {}", op)
    }
}
