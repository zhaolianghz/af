use crate::market::indicator::{atr, ema, sma};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "value")]
pub enum Expr {
    Close,
    Open,
    High,
    Low,
    Volume,
    Constant(f64),
    Sma(Box<Expr>, usize),
    Ema(Box<Expr>, usize),
    Max(Box<Expr>, usize),
    Min(Box<Expr>, usize),
    Atr(usize),
    PctChg(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CmpOp {
    Gt,
    Gte,
    Lt,
    Lte,
    Eq,
    CrossOver,
    CrossUnder,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op")]
pub enum Condition {
    And { conditions: Vec<Condition> },
    Or { conditions: Vec<Condition> },
    Not { condition: Box<Condition> },
    Compare { left: Expr, cmp: CmpOp, right: Expr },
}

#[derive(Debug, Clone)]
pub struct BarData {
    pub date: String,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

impl Expr {
    pub fn evaluate(&self, bars: &[BarData]) -> Vec<f64> {
        let n = bars.len();
        match self {
            Expr::Close => bars.iter().map(|b| b.close).collect(),
            Expr::Open => bars.iter().map(|b| b.open).collect(),
            Expr::High => bars.iter().map(|b| b.high).collect(),
            Expr::Low => bars.iter().map(|b| b.low).collect(),
            Expr::Volume => bars.iter().map(|b| b.volume).collect(),
            Expr::Constant(val) => vec![*val; n],
            Expr::Sma(inner, period) => {
                let inner_vals = inner.evaluate(bars);
                let res = sma(&inner_vals, *period);
                res.into_iter().map(|opt| opt.unwrap_or(f64::NAN)).collect()
            }
            Expr::Ema(inner, period) => {
                let inner_vals = inner.evaluate(bars);
                let res = ema(&inner_vals, *period);
                res.into_iter().map(|opt| opt.unwrap_or(f64::NAN)).collect()
            }
            Expr::Max(inner, period) => {
                let inner_vals = inner.evaluate(bars);
                let p = *period;
                let mut out = Vec::with_capacity(n);
                for i in 0..n {
                    if i + 1 < p {
                        out.push(f64::NAN);
                    } else {
                        let max_val = inner_vals[i + 1 - p..=i]
                            .iter()
                            .fold(f64::NEG_INFINITY, |a, &b| a.max(b));
                        out.push(max_val);
                    }
                }
                out
            }
            Expr::Min(inner, period) => {
                let inner_vals = inner.evaluate(bars);
                let p = *period;
                let mut out = Vec::with_capacity(n);
                for i in 0..n {
                    if i + 1 < p {
                        out.push(f64::NAN);
                    } else {
                        let min_val = inner_vals[i + 1 - p..=i]
                            .iter()
                            .fold(f64::INFINITY, |a, &b| a.min(b));
                        out.push(min_val);
                    }
                }
                out
            }
            Expr::Atr(period) => {
                let highs: Vec<f64> = bars.iter().map(|b| b.high).collect();
                let lows: Vec<f64> = bars.iter().map(|b| b.low).collect();
                let closes: Vec<f64> = bars.iter().map(|b| b.close).collect();
                let res = atr(&highs, &lows, &closes, *period);
                res.into_iter().map(|opt| opt.unwrap_or(f64::NAN)).collect()
            }
            Expr::PctChg(period) => {
                let p = *period;
                let mut out = Vec::with_capacity(n);
                for i in 0..n {
                    if i < p || bars[i - p].close <= 0.0 {
                        out.push(f64::NAN);
                    } else {
                        let pct = (bars[i].close - bars[i - p].close) / bars[i - p].close * 100.0;
                        out.push(pct);
                    }
                }
                out
            }
        }
    }
}

impl Condition {
    pub fn evaluate(&self, bars: &[BarData]) -> Vec<bool> {
        let n = bars.len();
        match self {
            Condition::And { conditions } => {
                let mut res = vec![true; n];
                for cond in conditions {
                    let c_res = cond.evaluate(bars);
                    for i in 0..n {
                        res[i] = res[i] && c_res[i];
                    }
                }
                res
            }
            Condition::Or { conditions } => {
                let mut res = vec![false; n];
                for cond in conditions {
                    let c_res = cond.evaluate(bars);
                    for i in 0..n {
                        res[i] = res[i] || c_res[i];
                    }
                }
                res
            }
            Condition::Not { condition } => {
                let c_res = condition.evaluate(bars);
                c_res.into_iter().map(|b| !b).collect()
            }
            Condition::Compare { left, cmp, right } => {
                let l_vals = left.evaluate(bars);
                let r_vals = right.evaluate(bars);
                let mut res = Vec::with_capacity(n);

                for i in 0..n {
                    let l = l_vals[i];
                    let r = r_vals[i];
                    if l.is_nan() || r.is_nan() {
                        res.push(false);
                        continue;
                    }

                    let match_res = match cmp {
                        CmpOp::Gt => l > r,
                        CmpOp::Gte => l >= r,
                        CmpOp::Lt => l < r,
                        CmpOp::Lte => l <= r,
                        CmpOp::Eq => (l - r).abs() < 1e-6,
                        CmpOp::CrossOver => {
                            if i > 0 && !l_vals[i - 1].is_nan() && !r_vals[i - 1].is_nan() {
                                l_vals[i - 1] <= r_vals[i - 1] && l > r
                            } else {
                                false
                            }
                        }
                        CmpOp::CrossUnder => {
                            if i > 0 && !l_vals[i - 1].is_nan() && !r_vals[i - 1].is_nan() {
                                l_vals[i - 1] >= r_vals[i - 1] && l < r
                            } else {
                                false
                            }
                        }
                    };
                    res.push(match_res);
                }
                res
            }
        }
    }
}
