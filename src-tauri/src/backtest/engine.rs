use crate::{
    lab::dsl::{BarData, Condition},
    skills::{IndicatorSeriesInput, ValidatedSkill, evaluate_dsl_series},
    trade::ledger::{FeeConfig, calculate_fees},
};
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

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

pub type ProgressCb<'a> = &'a dyn Fn(usize, usize, &str);

pub struct BacktestEngine {
    pub config: BacktestConfig,
}

impl BacktestEngine {
    pub fn new(config: BacktestConfig) -> Self {
        Self { config }
    }

    pub fn run_skill(
        &self,
        skill: &ValidatedSkill,
        universe: &[IndicatorSeriesInput],
        calendar: &[String],
    ) -> Result<BacktestResult> {
        self.run_skill_with_control(skill, universe, calendar, None, None)
    }

    pub fn run_skill_with_control(
        &self,
        skill: &ValidatedSkill,
        universe: &[IndicatorSeriesInput],
        calendar: &[String],
        cancel_flag: Option<&AtomicBool>,
        progress_cb: Option<ProgressCb<'_>>,
    ) -> Result<BacktestResult> {
        let mut symbols = Vec::with_capacity(universe.len());
        let mut bars_map = HashMap::new();
        let mut entry_signals = HashMap::new();
        let mut st_symbols = HashSet::new();

        for item in universe {
            if cancel_flag.is_some_and(|f| f.load(Ordering::Relaxed)) {
                bail!("回测任务已取消");
            }
            let sym = item.meta.symbol.clone();
            if item.meta.is_st || item.meta.name.contains("ST") {
                st_symbols.insert(sym.clone());
            }
            let sigs = evaluate_dsl_series(skill, &item.bars);
            let bar_data: Vec<BarData> = item
                .bars
                .iter()
                .map(|b| BarData {
                    date: b.date.clone(),
                    open: b.open,
                    high: b.high,
                    low: b.low,
                    close: b.close,
                    volume: b.volume,
                })
                .collect();
            symbols.push(sym.clone());
            bars_map.insert(sym.clone(), bar_data);
            entry_signals.insert(sym, sigs);
        }

        self.run_with_signals_inner(
            &symbols,
            &bars_map,
            calendar,
            &entry_signals,
            None,
            Some(&st_symbols),
            cancel_flag,
            progress_cb,
        )
    }

    pub fn run(
        &self,
        symbols: &[String],
        bars_map: &HashMap<String, Vec<BarData>>,
        calendar: &[String],
        entry_cond: &Condition,
        exit_cond: Option<&Condition>,
    ) -> Result<BacktestResult> {
        let mut entry_signals: HashMap<String, Vec<bool>> = HashMap::new();
        let mut exit_signals: HashMap<String, Vec<bool>> = HashMap::new();

        for sym in symbols {
            if let Some(bars) = bars_map.get(sym) {
                entry_signals.insert(sym.clone(), entry_cond.evaluate(bars));
                if let Some(x_cond) = exit_cond {
                    exit_signals.insert(sym.clone(), x_cond.evaluate(bars));
                }
            }
        }

        self.run_with_signals(
            symbols,
            bars_map,
            calendar,
            &entry_signals,
            exit_cond.map(|_| &exit_signals),
        )
    }

    pub fn run_with_signals(
        &self,
        symbols: &[String],
        bars_map: &HashMap<String, Vec<BarData>>,
        calendar: &[String],
        entry_signals: &HashMap<String, Vec<bool>>,
        exit_signals: Option<&HashMap<String, Vec<bool>>>,
    ) -> Result<BacktestResult> {
        self.run_with_signals_inner(
            symbols,
            bars_map,
            calendar,
            entry_signals,
            exit_signals,
            None,
            None,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn run_with_signals_inner(
        &self,
        symbols: &[String],
        bars_map: &HashMap<String, Vec<BarData>>,
        calendar: &[String],
        entry_signals: &HashMap<String, Vec<bool>>,
        exit_signals: Option<&HashMap<String, Vec<bool>>>,
        st_symbols: Option<&HashSet<String>>,
        cancel_flag: Option<&AtomicBool>,
        progress_cb: Option<ProgressCb<'_>>,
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

        let mut date_to_bar: HashMap<String, HashMap<String, BarData>> = HashMap::new();
        let mut prev_close_by_sym_date: HashMap<&str, HashMap<&str, f64>> = HashMap::new();
        let mut entry_sig_by_sym_date: HashMap<&str, HashMap<&str, bool>> = HashMap::new();
        let mut exit_sig_by_sym_date: HashMap<&str, HashMap<&str, bool>> = HashMap::new();

        for sym in symbols {
            if let Some(bars) = bars_map.get(sym) {
                for (i, b) in bars.iter().enumerate() {
                    date_to_bar
                        .entry(b.date.clone())
                        .or_default()
                        .insert(sym.clone(), b.clone());
                    if i > 0 {
                        prev_close_by_sym_date
                            .entry(sym.as_str())
                            .or_default()
                            .insert(b.date.as_str(), bars[i - 1].close);
                    }
                }
                if let Some(sigs) = entry_signals.get(sym) {
                    let sig_map = entry_sig_by_sym_date.entry(sym.as_str()).or_default();
                    for (bar, sig) in bars.iter().zip(sigs.iter()) {
                        sig_map.insert(bar.date.as_str(), *sig);
                    }
                }
                if let Some(ex_all) = exit_signals
                    && let Some(sigs) = ex_all.get(sym)
                {
                    let sig_map = exit_sig_by_sym_date.entry(sym.as_str()).or_default();
                    for (bar, sig) in bars.iter().zip(sigs.iter()) {
                        sig_map.insert(bar.date.as_str(), *sig);
                    }
                }
            }
        }

        let mut cash = self.config.initial_cash;
        let mut positions: Vec<ActivePosition> = Vec::new();
        let mut closed_trades: Vec<TradeLog> = Vec::new();
        let mut daily_nav: Vec<DailyNav> = Vec::new();
        let mut skipped_logs: Vec<String> = Vec::new();

        let mut peak_asset = self.config.initial_cash;
        let total_days = calendar.len();

        // Iterate calendar day by day
        for (day_idx, date) in calendar.iter().enumerate() {
            if cancel_flag.is_some_and(|f| f.load(Ordering::Relaxed)) {
                bail!("回测任务已取消");
            }
            if let Some(cb) = progress_cb
                && (day_idx == 0 || day_idx + 1 == total_days || day_idx.is_multiple_of(15))
            {
                cb(day_idx + 1, total_days, date);
            }
            let day_bars = date_to_bar.get(date);
            let prev_cal_date = day_idx.checked_sub(1).and_then(|idx| calendar.get(idx));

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

                        if let Some(sl) = self.config.stop_loss_pct
                            && cur_return <= -sl
                        {
                            should_exit = true;
                            reason = format!("止损触发 ({:.2}%)", cur_return * 100.0);
                        }

                        if !should_exit
                            && let Some(tp) = self.config.take_profit_pct
                            && cur_return >= tp
                        {
                            should_exit = true;
                            reason = format!("止盈触发 (+{:.2}%)", cur_return * 100.0);
                        }

                        if !should_exit
                            && let Some(max_h) = self.config.max_hold_days
                            && pos.holding_days >= max_h
                        {
                            should_exit = true;
                            reason = format!("达到最大持有天数 ({}日)", max_h);
                        }

                        if !should_exit
                            && let Some(prev_date) = prev_cal_date
                            && exit_sig_by_sym_date
                                .get(pos.symbol.as_str())
                                .and_then(|m| m.get(prev_date.as_str()))
                                .copied()
                                .unwrap_or(false)
                        {
                            should_exit = true;
                            reason = "策略出场信号".to_string();
                        }
                    }

                    // A-Share 1-word limit down check against symbol's previous close
                    let is_st = st_symbols.is_some_and(|s| s.contains(&pos.symbol))
                        || pos.symbol.starts_with("ST")
                        || pos.symbol.starts_with("*ST");
                    let limit_threshold = board_limit_threshold(&pos.symbol, is_st);
                    let prev_close = prev_close_by_sym_date
                        .get(pos.symbol.as_str())
                        .and_then(|m| m.get(date.as_str()))
                        .copied();
                    let is_flat_bar =
                        (bar.open - bar.close).abs() < 1e-4 && (bar.high - bar.low).abs() < 1e-4;
                    let is_limit_down = is_flat_bar
                        && prev_close
                            .is_some_and(|pc| pc > 0.0 && (bar.open - pc) / pc <= -limit_threshold);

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

            // 2. Process Entry Signals from previous calendar day (T-1 signal matched at T open)
            if let Some(prev_date) = prev_cal_date {
                let mut buy_candidates = Vec::new();

                for sym in symbols {
                    if positions.iter().any(|p| &p.symbol == sym) {
                        continue;
                    }
                    if entry_sig_by_sym_date
                        .get(sym.as_str())
                        .and_then(|m| m.get(prev_date.as_str()))
                        .copied()
                        .unwrap_or(false)
                    {
                        buy_candidates.push(sym.clone());
                    }
                }

                let available_slots = self.config.max_positions.saturating_sub(positions.len());
                if available_slots > 0 && !buy_candidates.is_empty() {
                    let per_slot_cash = cash / available_slots as f64;

                    for sym in buy_candidates.into_iter().take(available_slots) {
                        if let Some(bar) = day_bars.and_then(|m| m.get(&sym)) {
                            let is_st = st_symbols.is_some_and(|s| s.contains(&sym))
                                || sym.starts_with("ST")
                                || sym.starts_with("*ST");
                            let limit_threshold = board_limit_threshold(&sym, is_st);
                            let prev_close = prev_close_by_sym_date
                                .get(sym.as_str())
                                .and_then(|m| m.get(date.as_str()))
                                .copied();
                            let is_flat_bar = (bar.open - bar.close).abs() < 1e-4
                                && (bar.high - bar.low).abs() < 1e-4;
                            let is_limit_up = is_flat_bar
                                && prev_close.is_some_and(|pc| {
                                    pc > 0.0 && (bar.open - pc) / pc >= limit_threshold
                                });

                            if is_limit_up {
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

fn board_limit_threshold(symbol: &str, is_st: bool) -> f64 {
    if is_st {
        0.048
    } else if symbol.ends_with(".BJ") {
        0.295
    } else if symbol.starts_with("30") || symbol.starts_with("68") {
        0.195
    } else {
        0.095
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_bar(date: &str, open: f64, high: f64, low: f64, close: f64) -> BarData {
        BarData {
            date: date.to_string(),
            open,
            high,
            low,
            close,
            volume: 1_000_000.0,
        }
    }

    #[test]
    fn signals_align_by_symbol_date_for_suspended_or_late_listed_stocks() {
        let calendar = vec![
            "2026-11-02".to_string(),
            "2026-11-03".to_string(),
            "2026-11-04".to_string(),
            "2026-11-05".to_string(),
            "2026-11-06".to_string(),
        ];
        // Late-listed stock only starts trading on 2026-11-04 (missing first 2 calendar days!)
        let bars = vec![
            mk_bar("2026-11-04", 10.0, 10.2, 9.9, 10.1),
            mk_bar("2026-11-05", 10.2, 10.6, 10.1, 10.5),
            mk_bar("2026-11-06", 11.0, 11.2, 10.8, 11.1),
        ];
        let mut bars_map = HashMap::new();
        bars_map.insert("600519.SH".to_string(), bars);
        let mut entry_signals = HashMap::new();
        // Signal fires on stock's bar[0] == 2026-11-04 -> must buy at 2026-11-05 open (10.2)
        entry_signals.insert("600519.SH".to_string(), vec![true, false, false]);
        let mut exit_signals = HashMap::new();
        // Exit fires on stock's bar[1] == 2026-11-05 -> must sell at 2026-11-06 open (11.0)
        exit_signals.insert("600519.SH".to_string(), vec![false, true, false]);

        let engine = BacktestEngine::new(BacktestConfig {
            stop_loss_pct: None,
            take_profit_pct: None,
            max_hold_days: None,
            ..BacktestConfig::default()
        });
        let res = engine
            .run_with_signals(
                &["600519.SH".to_string()],
                &bars_map,
                &calendar,
                &entry_signals,
                Some(&exit_signals),
            )
            .unwrap();
        assert_eq!(res.trades.len(), 1);
        assert_eq!(res.trades[0].entry_date, "2026-11-05");
        assert!((res.trades[0].entry_price - 10.2).abs() < 1e-6);
        assert_eq!(res.trades[0].exit_date, "2026-11-06");
        assert!((res.trades[0].exit_price - 11.0).abs() < 1e-6);
    }

    #[test]
    fn one_word_limit_up_blocks_entry_and_limit_down_defers_exit() {
        let calendar = vec![
            "2026-11-10".to_string(),
            "2026-11-11".to_string(),
            "2026-11-12".to_string(),
            "2026-11-13".to_string(),
        ];
        // A: one-word limit-up on 11-11 (+10% from 10.00 -> flat 11.00) must be blocked!
        let sym_up = "600839.SH".to_string();
        let bars_up = vec![
            mk_bar("2026-11-10", 9.8, 10.1, 9.7, 10.0),
            mk_bar("2026-11-11", 11.0, 11.0, 11.0, 11.0),
            mk_bar("2026-11-12", 11.1, 11.2, 10.8, 10.9),
            mk_bar("2026-11-13", 10.9, 11.0, 10.7, 10.8),
        ];
        // B: enters on 11-11 open (10.00), hits one-word limit-down on 11-12 (-10% from 10.00 -> flat 9.00) -> deferred!
        // Opens tradable on 11-13 (8.50) -> exits at 8.50!
        let sym_down = "000001.SZ".to_string();
        let bars_down = vec![
            mk_bar("2026-11-10", 9.9, 10.1, 9.8, 10.0),
            mk_bar("2026-11-11", 10.0, 10.2, 9.9, 10.0),
            mk_bar("2026-11-12", 9.0, 9.0, 9.0, 9.0),
            mk_bar("2026-11-13", 8.5, 8.8, 8.4, 8.7),
        ];

        let mut bars_map = HashMap::new();
        bars_map.insert(sym_up.clone(), bars_up);
        bars_map.insert(sym_down.clone(), bars_down);

        let mut entry_signals = HashMap::new();
        entry_signals.insert(sym_up.clone(), vec![true, false, false, false]);
        entry_signals.insert(sym_down.clone(), vec![true, false, false, false]);

        let engine = BacktestEngine::new(BacktestConfig {
            stop_loss_pct: Some(0.05),
            take_profit_pct: None,
            max_hold_days: None,
            ..BacktestConfig::default()
        });
        let res = engine
            .run_with_signals(
                &[sym_up, sym_down],
                &bars_map,
                &calendar,
                &entry_signals,
                None,
            )
            .unwrap();

        assert!(
            res.skipped_logs
                .iter()
                .any(|s| s.contains("600839.SH") && s.contains("一字涨停无法买入")),
            "expected limit-up skip log, got {:?}",
            res.skipped_logs
        );
        assert!(
            res.skipped_logs
                .iter()
                .any(|s| s.contains("000001.SZ") && s.contains("触及一字跌停，卖出顺延")),
            "expected limit-down defer log, got {:?}",
            res.skipped_logs
        );
        assert_eq!(res.trades.len(), 1);
        assert_eq!(res.trades[0].symbol, "000001.SZ");
        assert_eq!(res.trades[0].exit_date, "2026-11-13");
        assert!((res.trades[0].exit_price - 8.5).abs() < 1e-6);
    }
}
