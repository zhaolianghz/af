use super::ast::*;
use super::validator::ValidatedSkill;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillBar {
    pub date: String,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
    #[serde(default)]
    pub amount: f64,
    #[serde(default)]
    pub turnover_rate: f64,
    #[serde(default)]
    pub pct_chg: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct InstrumentMeta {
    pub symbol: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub is_st: bool,
    #[serde(default)]
    pub suspended: bool,
    #[serde(default)]
    pub listed_days: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndicatorSeriesInput {
    pub meta: InstrumentMeta,
    pub bars: Vec<SkillBar>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillHit {
    pub symbol: String,
    pub name: String,
    pub date: String,
    pub close: f64,
    pub pct_chg: f64,
    pub rank_score: Option<f64>,
    pub evidence: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sector: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concepts: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board_tag: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillSkipped {
    pub symbol: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalResult {
    pub skill_id: String,
    pub skill_version: String,
    pub target_date: String,
    pub warmup_bars: usize,
    pub total_universe: usize,
    pub evaluated_count: usize,
    pub hits: Vec<SkillHit>,
    pub skipped: Vec<SkillSkipped>,
}

fn bar_pct_chg(bars: &[SkillBar], idx: usize) -> f64 {
    if let Some(p) = bars[idx].pct_chg
        && p.is_finite()
    {
        return p;
    }
    if idx == 0 || bars[idx - 1].close <= 0.0 || !bars[idx - 1].close.is_finite() {
        return f64::NAN;
    }
    (bars[idx].close - bars[idx - 1].close) / bars[idx - 1].close * 100.0
}

fn is_limit_up_one_tick(bars: &[SkillBar], idx: usize) -> bool {
    let b = &bars[idx];
    let pct = bar_pct_chg(bars, idx);
    (b.open - b.high).abs() < 1e-6
        && (b.high - b.low).abs() < 1e-6
        && (b.low - b.close).abs() < 1e-6
        && pct.is_finite()
        && pct >= 9.5
}

fn field_at(bars: &[SkillBar], idx: usize, field: QuoteField) -> f64 {
    let b = &bars[idx];
    match field {
        QuoteField::Open => b.open,
        QuoteField::High => b.high,
        QuoteField::Low => b.low,
        QuoteField::Close => b.close,
        QuoteField::Volume => b.volume,
        QuoteField::Amount => b.amount,
        QuoteField::TurnoverRate => b.turnover_rate,
        QuoteField::PctChg => bar_pct_chg(bars, idx),
    }
}

fn eval_indicator(
    bars: &[SkillBar],
    t: usize,
    indicator: IndicatorKind,
    field: Option<QuoteField>,
    window: usize,
    exclude_current: bool,
) -> f64 {
    let f = field.unwrap_or(QuoteField::Close);
    let end_offset = usize::from(exclude_current);
    if t < end_offset {
        return f64::NAN;
    }
    let end = t - end_offset;

    match indicator {
        IndicatorKind::Sma => {
            if end + 1 < window {
                return f64::NAN;
            }
            let start = end + 1 - window;
            let mut sum = 0.0;
            for idx in start..=end {
                let v = field_at(bars, idx, f);
                if !v.is_finite() {
                    return f64::NAN;
                }
                sum += v;
            }
            sum / window as f64
        }
        IndicatorKind::Ema => {
            if end + 1 < window {
                return f64::NAN;
            }
            let mult = 2.0 / (window as f64 + 1.0);
            let mut sum = 0.0;
            for idx in 0..window {
                let v = field_at(bars, idx, f);
                if !v.is_finite() {
                    return f64::NAN;
                }
                sum += v;
            }
            let mut val = sum / window as f64;
            for idx in window..=end {
                let v = field_at(bars, idx, f);
                if !v.is_finite() {
                    return f64::NAN;
                }
                val = (v - val) * mult + val;
            }
            val
        }
        IndicatorKind::Hhv => {
            if end + 1 < window {
                return f64::NAN;
            }
            let start = end + 1 - window;
            let mut max_v = f64::NEG_INFINITY;
            for idx in start..=end {
                let v = field_at(bars, idx, f);
                if !v.is_finite() {
                    return f64::NAN;
                }
                if v > max_v {
                    max_v = v;
                }
            }
            max_v
        }
        IndicatorKind::Llv => {
            if end + 1 < window {
                return f64::NAN;
            }
            let start = end + 1 - window;
            let mut min_v = f64::INFINITY;
            for idx in start..=end {
                let v = field_at(bars, idx, f);
                if !v.is_finite() {
                    return f64::NAN;
                }
                if v < min_v {
                    min_v = v;
                }
            }
            min_v
        }
        IndicatorKind::Atr => {
            if end < window {
                return f64::NAN;
            }
            let start = end + 1 - window;
            let mut sum = 0.0;
            for idx in start..=end {
                let prev_c = bars[idx - 1].close;
                let b = &bars[idx];
                if !prev_c.is_finite() || !b.high.is_finite() || !b.low.is_finite() {
                    return f64::NAN;
                }
                let tr = (b.high - b.low)
                    .max((b.high - prev_c).abs())
                    .max((b.low - prev_c).abs());
                sum += tr;
            }
            sum / window as f64
        }
        IndicatorKind::Rsi => {
            if end < window {
                return f64::NAN;
            }
            let start = end + 1 - window;
            let mut gains = 0.0;
            let mut losses = 0.0;
            for idx in start..=end {
                let prev = bars[idx - 1].close;
                let curr = bars[idx].close;
                if !prev.is_finite() || !curr.is_finite() {
                    return f64::NAN;
                }
                let diff = curr - prev;
                if diff > 0.0 {
                    gains += diff;
                } else {
                    losses += -diff;
                }
            }
            if losses < 1e-12 && gains < 1e-12 {
                50.0
            } else if losses < 1e-12 {
                100.0
            } else {
                let rs = (gains / window as f64) / (losses / window as f64);
                100.0 - (100.0 / (1.0 + rs))
            }
        }
        IndicatorKind::VolRatio => {
            // Current bar volume divided by prior `window`-bar average volume.
            if t < window {
                return f64::NAN;
            }
            let start = t - window;
            let mut sum = 0.0;
            for bar in &bars[start..t] {
                let v = bar.volume;
                if !v.is_finite() {
                    return f64::NAN;
                }
                sum += v;
            }
            let avg = sum / window as f64;
            if avg <= 1e-12 || !bars[t].volume.is_finite() {
                f64::NAN
            } else {
                bars[t].volume / avg
            }
        }
        IndicatorKind::RetN => {
            if end < window {
                return f64::NAN;
            }
            let prev = bars[end - window].close;
            let curr = bars[end].close;
            if prev <= 1e-12 || !prev.is_finite() || !curr.is_finite() {
                f64::NAN
            } else {
                (curr - prev) / prev * 100.0
            }
        }
    }
}

pub fn eval_expr(
    expr: &Expr,
    bars: &[SkillBar],
    idx: usize,
    params: &BTreeMap<String, f64>,
) -> f64 {
    match expr {
        Expr::Field { field, offset } => {
            let off = *offset as usize;
            if idx < off {
                return f64::NAN;
            }
            field_at(bars, idx - off, *field)
        }
        Expr::Indicator {
            indicator,
            field,
            window,
            exclude_current,
            offset,
        } => {
            let off = *offset as usize;
            if idx < off {
                return f64::NAN;
            }
            let w = match window {
                IntOrParam::Int(v) => *v as usize,
                IntOrParam::Param(p) => {
                    params.get(&p.param).copied().unwrap_or(0.0).round() as usize
                }
            };
            if w == 0 {
                return f64::NAN;
            }
            eval_indicator(bars, idx - off, *indicator, *field, w, *exclude_current)
        }
        Expr::Math { math, args } => {
            let a = eval_expr(&args[0], bars, idx, params);
            let b = eval_expr(&args[1], bars, idx, params);
            if !a.is_finite() || !b.is_finite() {
                return f64::NAN;
            }
            let out = match math {
                MathOp::Add => a + b,
                MathOp::Sub => a - b,
                MathOp::Mul => a * b,
                MathOp::Div => {
                    if b.abs() < 1e-12 {
                        return f64::NAN;
                    }
                    a / b
                }
            };
            if out.is_finite() { out } else { f64::NAN }
        }
        Expr::Param { param } => params.get(param).copied().unwrap_or(f64::NAN),
        Expr::Const { value } => *value,
    }
}

pub fn eval_condition(
    cond: &Condition,
    bars: &[SkillBar],
    idx: usize,
    params: &BTreeMap<String, f64>,
) -> bool {
    match cond {
        Condition::All { all } => all.iter().all(|c| eval_condition(c, bars, idx, params)),
        Condition::Any { any } => any.iter().any(|c| eval_condition(c, bars, idx, params)),
        Condition::Not { not } => !eval_condition(not, bars, idx, params),
        Condition::Between { left, right, .. } => {
            let v = eval_expr(left, bars, idx, params);
            let lo = eval_expr(&right[0], bars, idx, params);
            let hi = eval_expr(&right[1], bars, idx, params);
            v.is_finite() && lo.is_finite() && hi.is_finite() && v >= lo && v <= hi
        }
        Condition::Compare { op, left, right } => {
            let l = eval_expr(left, bars, idx, params);
            let r = eval_expr(right, bars, idx, params);
            if !l.is_finite() || !r.is_finite() {
                return false;
            }
            match op {
                CmpOp::Gt => l > r,
                CmpOp::Gte => l >= r,
                CmpOp::Lt => l < r,
                CmpOp::Lte => l <= r,
                CmpOp::Eq => (l - r).abs() < 1e-6,
                CmpOp::CrossAbove => {
                    if idx == 0 {
                        return false;
                    }
                    let pl = eval_expr(left, bars, idx - 1, params);
                    let pr = eval_expr(right, bars, idx - 1, params);
                    pl.is_finite() && pr.is_finite() && pl <= pr && l > r
                }
                CmpOp::CrossBelow => {
                    if idx == 0 {
                        return false;
                    }
                    let pl = eval_expr(left, bars, idx - 1, params);
                    let pr = eval_expr(right, bars, idx - 1, params);
                    pl.is_finite() && pr.is_finite() && pl >= pr && l < r
                }
            }
        }
    }
}

/// Evaluates a validated skill across every bar index of a single symbol for portfolio backtest.
pub fn evaluate_dsl_series(skill: &ValidatedSkill, bars: &[SkillBar]) -> Vec<bool> {
    let mut signals = vec![false; bars.len()];
    let warmup = skill.summary.warmup_bars;
    let filters = &skill.rule.universe_filters;
    for i in 0..bars.len() {
        if i + 1 < warmup {
            continue;
        }
        if filters.exclude_suspended && bars[i].volume <= 0.0 {
            continue;
        }
        if filters.exclude_limit_up_one_tick && is_limit_up_one_tick(bars, i) {
            continue;
        }
        signals[i] = eval_condition(&skill.rule.entry_rule, bars, i, &skill.resolved_params);
    }
    signals
}

/// Deterministic single-day evaluation across a universe of symbols.
pub fn evaluate_dsl_on_day(
    skill: &ValidatedSkill,
    universe: &[IndicatorSeriesInput],
    target_date: &str,
) -> EvalResult {
    let warmup = skill.summary.warmup_bars;
    let filters = &skill.rule.universe_filters;
    let mut hits = Vec::new();
    let mut skipped = Vec::new();
    let mut evaluated_count = 0usize;

    for item in universe {
        let meta = &item.meta;
        if filters.exclude_st
            && (meta.is_st || meta.name.starts_with("ST") || meta.name.starts_with("*ST"))
        {
            skipped.push(SkillSkipped {
                symbol: meta.symbol.clone(),
                reason: "ST 风险警示标的已剔除".into(),
            });
            continue;
        }
        if let Some(min_days) = filters.min_listed_days
            && let Some(actual) = meta.listed_days
            && actual < min_days
        {
            skipped.push(SkillSkipped {
                symbol: meta.symbol.clone(),
                reason: format!("上市天数 {actual} 少于最低要求 {min_days} 日"),
            });
            continue;
        }
        if meta.suspended {
            skipped.push(SkillSkipped {
                symbol: meta.symbol.clone(),
                reason: "停牌标的已剔除".into(),
            });
            continue;
        }

        let Some(idx) = item.bars.iter().position(|b| b.date == target_date) else {
            skipped.push(SkillSkipped {
                symbol: meta.symbol.clone(),
                reason: format!("缺少目标日 {target_date} 行情"),
            });
            continue;
        };

        if idx + 1 < warmup {
            skipped.push(SkillSkipped {
                symbol: meta.symbol.clone(),
                reason: format!("历史 K 线 {} 根不足预热期 {warmup} 根", idx + 1),
            });
            continue;
        }
        if filters.exclude_suspended && item.bars[idx].volume <= 0.0 {
            skipped.push(SkillSkipped {
                symbol: meta.symbol.clone(),
                reason: "当日成交量为 0 或停牌".into(),
            });
            continue;
        }
        if filters.exclude_limit_up_one_tick && is_limit_up_one_tick(&item.bars, idx) {
            skipped.push(SkillSkipped {
                symbol: meta.symbol.clone(),
                reason: "一字涨停无法买入已剔除".into(),
            });
            continue;
        }

        evaluated_count += 1;
        if eval_condition(
            &skill.rule.entry_rule,
            &item.bars,
            idx,
            &skill.resolved_params,
        ) {
            let rank_score = skill.rule.rank_by.as_ref().and_then(|rb| {
                let s = eval_expr(&rb.expr, &item.bars, idx, &skill.resolved_params);
                s.is_finite().then_some((s * 10000.0).round() / 10000.0)
            });
            let mut evidence = BTreeMap::new();
            for (k, expr) in &skill.rule.evidence_fields {
                let v = eval_expr(expr, &item.bars, idx, &skill.resolved_params);
                if v.is_finite() {
                    evidence.insert(k.clone(), (v * 10000.0).round() / 10000.0);
                }
            }
            let pct = bar_pct_chg(&item.bars, idx);
            hits.push(SkillHit {
                symbol: meta.symbol.clone(),
                name: meta.name.clone(),
                date: target_date.to_string(),
                close: item.bars[idx].close,
                pct_chg: if pct.is_finite() {
                    (pct * 100.0).round() / 100.0
                } else {
                    0.0
                },
                rank_score,
                evidence,
                sector: None,
                concepts: None,
                board_tag: None,
            });
        }
    }

    if let Some(rank) = &skill.rule.rank_by {
        hits.sort_by(|a, b| {
            let ord = match (a.rank_score, b.rank_score) {
                (Some(sa), Some(sb)) => match rank.direction {
                    RankDirection::Desc => sb.total_cmp(&sa),
                    RankDirection::Asc => sa.total_cmp(&sb),
                },
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            };
            ord.then_with(|| a.symbol.cmp(&b.symbol))
        });
    } else {
        hits.sort_by(|a, b| a.symbol.cmp(&b.symbol));
    }

    EvalResult {
        skill_id: skill.frontmatter.id.clone(),
        skill_version: skill.frontmatter.version.clone(),
        target_date: target_date.to_string(),
        warmup_bars: warmup,
        total_universe: universe.len(),
        evaluated_count,
        hits,
        skipped,
    }
}
