use crate::{
    lab::dsl::{BarData, Condition},
    trade::ledger::{FeeConfig, calculate_fees},
};
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BacktestConfig {
    pub initial_cash: f64,
    pub max_positions: usize,
    pub stop_loss_pct: Option<f64>,   // e.g. 0.08 (8%)
    pub take_profit_pct: Option<f64>, // e.g. 0.20 (20%)
    pub max_hold_days: Option<usize>, // e.g. 20
    pub commission_rate: f64,         // e.g. 0.00025
    pub stamp_duty_rate: f64,         // e.g. 0.0005
    pub min_commission: f64,          // e.g. 5.0
    pub transfer_rate: f64,           // e.g. 0.00001
}

impl Default for BacktestConfig {
    fn default() -> Self {
        Self {
            initial_cash: 1000000.0,
            max_positions: 5,
            stop_loss_pct: Some(0.08),
            take_profit_pct: Some(0.20),
            max_hold_days: Some(20),
            commission_rate: 0.00025,
            stamp_duty_rate: 0.0005,
            min_commission: 5.0,
            transfer_rate: 0.00001,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DailyNav {
    pub date: String,
    pub total_asset: f64,
    pub cash: f64,
    pub market_val: f64,
    pub nav: f64,
    pub drawdown_pct: f64,
    pub holding_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TradeLog {
    pub symbol: String,
    pub entry_date: String,
    pub entry_price: f64,
    pub exit_date: String,
    pub exit_price: f64,
    pub qty: i64,
    pub pnl: f64,
    pub return_pct: f64,
    pub holding_days: usize,
    pub exit_reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BacktestResult {
    pub total_return_pct: f64,
    pub annualized_return_pct: f64,
    pub max_drawdown_pct: f64,
    pub sharpe_ratio: f64,
    pub win_rate_pct: f64,
    pub profit_loss_ratio: f64,
    pub total_trades: usize,
    pub daily_nav: Vec<DailyNav>,
    pub trades: Vec<TradeLog>,
    pub skipped_logs: Vec<String>,
}

#[derive(Debug, Clone)]
struct ActivePosition {
    symbol: String,
    qty: i64,
    entry_date: String,
    entry_price: f64,
    holding_days: usize,
    frozen_until_day_idx: usize, // A-share T+1 freeze
}

pub struct BacktestEngine {
    pub config: BacktestConfig,
}

impl BacktestEngine {
    pub fn new(config: BacktestConfig) -> Self {
        Self { config }
    }

    pub fn run(
        &self,
        symbols: &[String],
        bars_map: &HashMap<String, Vec<BarData>>,
        calendar: &[String],
        entry_cond: &Condition,
        exit_cond: Option<&Condition>,
    ) -> Result<BacktestResult> {
        if calendar.is_empty() {
            bail!("交易日历不能为空");
        }

        let fee_cfg = FeeConfig {
            commission_rate: self.config.commission_rate,
            min_commission: self.config.min_commission,
            transfer_rate: self.config.transfer_rate,
            stamp_rate: self.config.stamp_duty_rate,
        };

        // Precompute signal series per symbol
        let mut entry_signals: HashMap<String, Vec<bool>> = HashMap::new();
        let mut exit_signals: HashMap<String, Vec<bool>> = HashMap::new();
        let mut date_to_bar: HashMap<String, HashMap<String, BarData>> = HashMap::new();

        for sym in symbols {
            if let Some(bars) = bars_map.get(sym) {
                let e_sig = entry_cond.evaluate(bars);
                entry_signals.insert(sym.clone(), e_sig);

                if let Some(x_cond) = exit_cond {
                    let x_sig = x_cond.evaluate(bars);
                    exit_signals.insert(sym.clone(), x_sig);
                }

                for b in bars.iter() {
                    date_to_bar
                        .entry(b.date.clone())
                        .or_default()
                        .insert(sym.clone(), b.clone());
                }
            }
        }

        let mut cash = self.config.initial_cash;
        let mut positions: Vec<ActivePosition> = Vec::new();
        let mut closed_trades: Vec<TradeLog> = Vec::new();
        let mut daily_nav: Vec<DailyNav> = Vec::new();
        let mut skipped_logs: Vec<String> = Vec::new();

        let mut peak_asset = self.config.initial_cash;

        // Iterate calendar day by day
        for (day_idx, date) in calendar.iter().enumerate() {
            let day_bars = date_to_bar.get(date);

            // 1. Process deferred or pending exits on day T (executed at open)
            let mut remaining_positions = Vec::new();
            for mut pos in positions {
                pos.holding_days += 1;
                let bar_opt = day_bars.and_then(|m| m.get(&pos.symbol));

                let mut should_exit = false;
                let mut reason = String::new();

                if let Some(bar) = bar_opt {
                    // Check if eligible to sell (A-share T+1 check)
                    let is_sellable = day_idx > pos.frozen_until_day_idx;

                    if is_sellable {
                        let cur_return = (bar.open - pos.entry_price) / pos.entry_price;

                        if let Some(sl) = self.config.stop_loss_pct {
                            if cur_return <= -sl {
                                should_exit = true;
                                reason = format!("止损触发 ({:.2}%)", cur_return * 100.0);
                            }
                        }

                        if !should_exit {
                            if let Some(tp) = self.config.take_profit_pct {
                                if cur_return >= tp {
                                    should_exit = true;
                                    reason = format!("止盈触发 (+{:.2}%)", cur_return * 100.0);
                                }
                            }
                        }

                        if !should_exit {
                            if let Some(max_h) = self.config.max_hold_days {
                                if pos.holding_days >= max_h {
                                    should_exit = true;
                                    reason = format!("达到最大持有天数 ({}日)", max_h);
                                }
                            }
                        }

                        if !should_exit && exit_cond.is_some() {
                            if let Some(sigs) = exit_signals.get(&pos.symbol) {
                                if day_idx > 0 && sigs.get(day_idx - 1).copied().unwrap_or(false) {
                                    should_exit = true;
                                    reason = "策略出场信号".to_string();
                                }
                            }
                        }
                    }

                    // A-Share 1-word limit down check: cannot sell if locked down
                    let is_limit_down = (bar.open - bar.close).abs() < 1e-4
                        && (bar.high - bar.low).abs() < 1e-4
                        && (bar.close - pos.entry_price) / pos.entry_price <= -0.098;

                    if should_exit && is_limit_down {
                        skipped_logs
                            .push(format!("{}: {} 触及一字跌停，卖出顺延", date, pos.symbol));
                        should_exit = false; // defer
                    }

                    if should_exit {
                        let sell_price = bar.open;
                        let (comm, stamp, trans) =
                            calculate_fees("SELL", sell_price, pos.qty, &fee_cfg);
                        let net_proceeds = sell_price * pos.qty as f64 - (comm + stamp + trans);
                        cash += net_proceeds;

                        let cost = pos.entry_price * pos.qty as f64;
                        let pnl = net_proceeds - cost;
                        let ret_pct = pnl / cost * 100.0;

                        closed_trades.push(TradeLog {
                            symbol: pos.symbol.clone(),
                            entry_date: pos.entry_date.clone(),
                            entry_price: pos.entry_price,
                            exit_date: date.clone(),
                            exit_price: sell_price,
                            qty: pos.qty,
                            pnl,
                            return_pct: ret_pct,
                            holding_days: pos.holding_days,
                            exit_reason: reason,
                        });
                        continue;
                    }
                }

                remaining_positions.push(pos);
            }
            positions = remaining_positions;

            // 2. Process Entry Signals from previous day (T-1 signal matched at T open)
            if day_idx > 0 {
                let prev_day_idx = day_idx - 1;
                let mut buy_candidates = Vec::new();

                for sym in symbols {
                    // Check if already held
                    if positions.iter().any(|p| &p.symbol == sym) {
                        continue;
                    }

                    if let Some(sigs) = entry_signals.get(sym) {
                        if sigs.get(prev_day_idx).copied().unwrap_or(false) {
                            buy_candidates.push(sym.clone());
                        }
                    }
                }

                let available_slots = self.config.max_positions.saturating_sub(positions.len());
                if available_slots > 0 && !buy_candidates.is_empty() {
                    let per_slot_cash = cash / available_slots as f64;

                    for sym in buy_candidates.into_iter().take(available_slots) {
                        if let Some(bar) = day_bars.and_then(|m| m.get(&sym)) {
                            // A-share 1-word limit up check: open == high == low == close & up >= 9.8%
                            let is_limit_up = (bar.open - bar.close).abs() < 1e-4
                                && (bar.high - bar.low).abs() < 1e-4
                                && bar.open > 0.0; // simplified limit up check

                            if is_limit_up && bar.open >= bar.low * 1.095 {
                                skipped_logs.push(format!("{}: {} 一字涨停无法买入", date, sym));
                                continue;
                            }

                            let buy_price = bar.open;
                            if buy_price <= 0.0 {
                                continue;
                            }

                            // 100-share lot size constraint
                            let max_shares =
                                (per_slot_cash / buy_price / 100.0).floor() as i64 * 100;
                            if max_shares < 100 {
                                skipped_logs
                                    .push(format!("{}: {} 可用资金不足一手，跳过", date, sym));
                                continue;
                            }

                            let (comm, stamp, trans) =
                                calculate_fees("BUY", buy_price, max_shares, &fee_cfg);
                            let total_cost = buy_price * max_shares as f64 + comm + stamp + trans;

                            if cash >= total_cost {
                                cash -= total_cost;
                                positions.push(ActivePosition {
                                    symbol: sym,
                                    qty: max_shares,
                                    entry_date: date.clone(),
                                    entry_price: buy_price,
                                    holding_days: 0,
                                    frozen_until_day_idx: day_idx, // T+1 rule: cannot sell today
                                });
                            }
                        }
                    }
                }
            }

            // 3. Mark to market at T close
            let mut mkt_val = 0.0;
            for pos in &positions {
                let close_p = day_bars
                    .and_then(|m| m.get(&pos.symbol))
                    .map(|b| b.close)
                    .unwrap_or(pos.entry_price);
                mkt_val += close_p * pos.qty as f64;
            }

            let total_asset = cash + mkt_val;
            peak_asset = peak_asset.max(total_asset);
            let drawdown_pct = if peak_asset > 0.0 {
                (peak_asset - total_asset) / peak_asset * 100.0
            } else {
                0.0
            };
            let nav = total_asset / self.config.initial_cash;

            daily_nav.push(DailyNav {
                date: date.clone(),
                total_asset,
                cash,
                market_val: mkt_val,
                nav,
                drawdown_pct,
                holding_count: positions.len(),
            });
        }

        // Summary Statistics
        let final_nav = daily_nav.last().map(|d| d.nav).unwrap_or(1.0);
        let total_return_pct = (final_nav - 1.0) * 100.0;
        let trading_days = calendar.len();
        let annualized_return_pct = if trading_days > 0 {
            ((final_nav).powf(250.0 / trading_days as f64) - 1.0) * 100.0
        } else {
            0.0
        };

        let max_drawdown_pct = daily_nav.iter().map(|d| d.drawdown_pct).fold(0.0, f64::max);

        // Daily returns for Sharpe ratio calculation
        let mut daily_returns = Vec::new();
        for i in 1..daily_nav.len() {
            let r = (daily_nav[i].nav - daily_nav[i - 1].nav) / daily_nav[i - 1].nav;
            daily_returns.push(r);
        }

        let sharpe_ratio = if !daily_returns.is_empty() {
            let mean = daily_returns.iter().sum::<f64>() / daily_returns.len() as f64;
            let variance = daily_returns
                .iter()
                .map(|r| (r - mean).powi(2))
                .sum::<f64>()
                / daily_returns.len() as f64;
            let std_dev = variance.sqrt();
            let rf_daily = 0.02 / 250.0;
            if std_dev > 1e-6 {
                (mean - rf_daily) / std_dev * (250.0_f64).sqrt()
            } else {
                0.0
            }
        } else {
            0.0
        };

        let total_trades = closed_trades.len();
        let winning_trades = closed_trades.iter().filter(|t| t.pnl > 0.0).count();
        let win_rate_pct = if total_trades > 0 {
            (winning_trades as f64 / total_trades as f64) * 100.0
        } else {
            0.0
        };

        let win_sum: f64 = closed_trades
            .iter()
            .filter(|t| t.pnl > 0.0)
            .map(|t| t.pnl)
            .sum();
        let loss_sum: f64 = closed_trades
            .iter()
            .filter(|t| t.pnl < 0.0)
            .map(|t| t.pnl.abs())
            .sum();
        let loss_count = total_trades - winning_trades;

        let avg_win = if winning_trades > 0 {
            win_sum / winning_trades as f64
        } else {
            0.0
        };
        let avg_loss = if loss_count > 0 {
            loss_sum / loss_count as f64
        } else {
            0.0
        };
        let profit_loss_ratio = if avg_loss > 0.0 {
            avg_win / avg_loss
        } else {
            0.0
        };

        Ok(BacktestResult {
            total_return_pct,
            annualized_return_pct,
            max_drawdown_pct,
            sharpe_ratio,
            win_rate_pct,
            profit_loss_ratio,
            total_trades,
            daily_nav,
            trades: closed_trades,
            skipped_logs,
        })
    }
}
