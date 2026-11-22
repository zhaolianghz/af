use super::*;
use crate::lab::pattern::Pattern;
use serde::Serialize;
use std::collections::HashMap;

struct Frozen {
    dataset: Value,
    pool: Value,
    strategy: Value,
    members: Vec<String>,
    membership: Option<Membership>,
    calendar: Vec<String>,
    first: usize,
    last: usize,
    strict: bool,
}

impl Frozen {
    fn load(db: &Connection, ctx: &Value) -> Result<Self> {
        let dataset = version(db, SETS, required_id(ctx, "dataset")?)?;
        let pool = version(db, POOLS, required_id(ctx, "pool")?)?;
        let strategy = version(db, STRATEGIES, required_id(ctx, "strategy")?)?;
        let members = serde_json::from_value(pool["symbols"].clone())?;
        let calendar: Vec<String> = serde_json::from_value(dataset["days"].clone())?;
        let locate = |key: &str| -> Result<usize> {
            let s = ctx[key]
                .as_str()
                .with_context(|| format!("缺少回放日期 {key}"))?;
            parse_date(s)?;
            calendar
                .binary_search_by(|d| d.as_str().cmp(s))
                .map_err(|_| anyhow::anyhow!("{s} 不在该数据集的交易日历内"))
        };
        let first = locate("start")?;
        let last = locate("end")?;
        ensure!(first <= last, "结束日早于起始日");
        let strict = match ctx["coverage"].as_str() {
            Some("strict") => true,
            Some("partial") => false,
            _ => bail!("请选择严格覆盖或仅计算完整样本"),
        };
        let membership = pool
            .get("membership")
            .cloned()
            .map(serde_json::from_value)
            .transpose()?;
        Ok(Self {
            membership,
            dataset,
            pool,
            strategy,
            members,
            calendar,
            first,
            last,
            strict,
        })
    }

    fn provenance(&self, ctx: &Value) -> Value {
        json!({"context":ctx,"symbols":self.members,"names":self.dataset["names"],"source":self.dataset["source"],
            "adjust":self.dataset["adjust"],"price_unit":self.dataset["price_unit"],"volume_unit":self.dataset["volume_unit"],
            "as_of":self.calendar[self.last],"filename":self.dataset["filename"],"digest":self.dataset["digest"],
            "endpoint":self.dataset["endpoint"],"history_tool":self.dataset["history_tool"],
            "calendar":self.dataset["calendar"],"dataset_name":self.dataset["name"],"dataset_version":self.dataset["version"],
            "pool_name":self.pool["name"],"pool_version":self.pool["version"],"strategy_name":self.strategy["name"],
            "strategy_version":self.strategy["version"],"captured_at":self.dataset["created_at"]})
    }
}

pub fn describe(db: &Connection, ctx: &Value) -> Result<Value> {
    let frozen = Frozen::load(db, ctx)?;
    let mut out = frozen.provenance(ctx);
    out["days"] = json!(frozen.calendar);
    out["dataset"] = frozen.dataset;
    out["pool"] = frozen.pool;
    out["strategy"] = frozen.strategy;
    Ok(out)
}

pub fn check(db: &Connection, ctx: &Value, rules: &Value) -> Result<Value> {
    evaluate(db, ctx, Rule::Project(parse_rules(rules)?), false, &|| {
        Ok(())
    })
}

pub fn replay(
    db: &Connection,
    ctx: &Value,
    rules: &Value,
    cancel: &dyn Fn() -> Result<()>,
) -> Result<Value> {
    evaluate(db, ctx, Rule::Project(parse_rules(rules)?), true, cancel)
}

#[derive(Clone, Copy)]
enum Rule {
    Project(BreakoutRules),
    Named(Pattern, bool),
}

pub(in crate::lab) fn run_pattern(
    db: &Connection,
    ctx: &Value,
    method: Pattern,
    hits_only: bool,
    cancel: &dyn Fn() -> Result<()>,
) -> Result<Value> {
    evaluate(db, ctx, Rule::Named(method, hits_only), true, cancel)
}

#[derive(Clone, Copy)]
enum Cell {
    Missing,
    Suspended(Option<Bar>),
    Observed(Bar),
}

impl Cell {
    fn historic(self) -> Option<Bar> {
        match self {
            Self::Missing => None,
            Self::Suspended(bar) => bar,
            Self::Observed(bar) => Some(bar),
        }
    }
}

fn read_tapes(
    db: &Connection,
    frozen: &Frozen,
    warm: usize,
    cancel: &dyn Fn() -> Result<()>,
) -> Result<Vec<Vec<Cell>>> {
    let days = &frozen.calendar[warm..=frozen.last];
    let by_day: HashMap<&str, usize> = days
        .iter()
        .enumerate()
        .map(|(i, d)| (d.as_str(), i))
        .collect();
    let mut sql=db.prepare("SELECT day,suspended,high,close,volume FROM data_bars WHERE dataset=?1 AND symbol=?2 AND day BETWEEN ?3 AND ?4 ORDER BY day")?;
    let mut tapes = Vec::with_capacity(frozen.members.len());
    for (i, symbol) in frozen.members.iter().enumerate() {
        if i % 16 == 0 {
            cancel()?;
        }
        let mut tape = vec![Cell::Missing; days.len()];
        let mut result = sql.query(params![
            id(&frozen.dataset)?,
            symbol,
            days[0],
            days[days.len() - 1]
        ])?;
        while let Some(row) = result.next()? {
            let day: String = row.get(0)?;
            let index = *by_day.get(day.as_str()).context("日线日期超出冻结日历")?;
            let high: Option<f64> = row.get(2)?;
            let close: Option<f64> = row.get(3)?;
            let volume: Option<f64> = row.get(4)?;
            let bar = high
                .zip(close)
                .zip(volume)
                .map(|((high, close), volume)| Bar {
                    high,
                    close,
                    volume,
                });
            tape[index] = if row.get::<_, bool>(1)? {
                Cell::Suspended(bar)
            } else {
                Cell::Observed(bar.context("数据集中的正常交易记录缺少价格或成交量")?)
            };
        }
        tapes.push(tape);
    }
    Ok(tapes)
}

#[derive(Default, Serialize)]
struct Coverage {
    total: usize,
    valid: usize,
    suspended: usize,
    short: usize,
    gap: usize,
}

impl Coverage {
    fn add(&mut self, other: &Self) {
        self.total += other.total;
        self.valid += other.valid;
        self.suspended += other.suspended;
        self.short += other.short;
        self.gap += other.gap;
    }
}

struct Issue {
    status: &'static str,
    missing_days: usize,
    missing_dates: Vec<String>,
    reason: String,
}

impl Issue {
    fn row(self, date: &str, symbol: &str) -> Value {
        json!({"symbol":symbol,"date":date,"status":self.status,"reason":self.reason,
            "missing_days":self.missing_days,"missing_dates":self.missing_dates})
    }
}

fn window<'a>(
    tape: &'a [Cell],
    pos: usize,
    days: &[String],
    lookback: usize,
) -> std::result::Result<(Bar, &'a [Cell]), Issue> {
    let today = match tape[pos] {
        Cell::Observed(today) => today,
        Cell::Suspended(_) => {
            return Err(Issue {
                status: "suspended",
                reason: "目标交易日已确认停牌".into(),
                missing_days: 0,
                missing_dates: vec![],
            });
        }
        Cell::Missing => {
            return Err(Issue {
                status: "gap",
                reason: format!("缺少 {} 的目标日线", days[pos]),
                missing_days: 1,
                missing_dates: vec![days[pos].clone()],
            });
        }
    };
    let first = pos.saturating_sub(lookback);
    let past = &tape[first..pos];
    let mut gap = Vec::new();
    let mut halted = Vec::new();
    for (cell, day) in past.iter().zip(&days[first..pos]) {
        match cell {
            Cell::Missing => gap.push(day.clone()),
            Cell::Suspended(None) => halted.push(day.clone()),
            _ => {}
        }
    }
    if !gap.is_empty() {
        return Err(Issue {
            status: "gap",
            reason: format!(
                "预热窗口缺少 {} 个交易日，首个未知缺口 {}",
                gap.len(),
                gap[0]
            ),
            missing_days: gap.len(),
            missing_dates: gap,
        });
    }
    let lacking = lookback - past.len() + halted.len();
    if lacking > 0 {
        let reason = if halted.is_empty() {
            format!("数据集起点之前还需 {lacking} 个交易日")
        } else {
            format!(
                "此前 {lookback} 日的有效历史还差 {lacking} 日，其中 {} 日确认停牌且缺少日线，最早为 {}",
                halted.len(),
                halted[0]
            )
        };
        return Err(Issue {
            status: "short",
            reason,
            missing_days: lacking,
            missing_dates: halted,
        });
    }
    Ok((today, past))
}

fn signal(
    symbol: &str,
    today: Bar,
    bars: &[Bar],
    rules: BreakoutRules,
    days: &[String],
    pos: usize,
) -> (bool, Value) {
    let pick = rules.evaluate(symbol, bars, today);
    let hit = pick.qualifies_at(rules.k);
    let price_pass = pick.price_pass();
    let volume_pass = pick.volume_pass(rules.k);
    let reason = match (price_pass, volume_pass) {
        (true, true) => "收盘价突破前高，成交量达到门槛",
        (false, true) => "收盘价未严格高于前高",
        (_, false) if pick.average_volume == 0.0 => "此前均量为零，放量条件不成立",
        (true, false) => "成交量未达到放量门槛",
        (false, false) => "价格与成交量均未达到门槛",
    };
    let high_back = bars
        .iter()
        .rev()
        .take(rules.n)
        .position(|b| b.high == pick.previous_high)
        .unwrap_or(0);
    (
        hit,
        json!({"symbol":symbol,"status":if hit {"hit"} else {"miss"},"close":pick.close,"previous_high":pick.previous_high,
        "volume":pick.volume,"average_volume":pick.average_volume,"volume_ratio":(pick.average_volume>0.0).then(||pick.volume/pick.average_volume),
        "volume_threshold":pick.average_volume*rules.k,"price_pass":price_pass,"volume_pass":volume_pass,
        "price_start":days[pos-rules.n],"volume_start":days[pos-rules.m],"previous_date":days[pos-1],
        "previous_high_date":days[pos-1-high_back],"reason":reason}),
    )
}

#[derive(Default, Serialize)]
struct FollowUpCounts {
    observed: usize,
    pending: usize,
    suspended: usize,
    gap: usize,
    above_reference: usize,
}

fn follow_up(
    tape: &[Cell],
    dates: &[String],
    pos: usize,
    offset: usize,
    close: f64,
    reference: f64,
    counts: &mut FollowUpCounts,
) -> Value {
    let index = pos + offset;
    let Some(cell) = tape.get(index) else {
        counts.pending += 1;
        return json!({"status":"pending"});
    };
    match cell {
        Cell::Missing => {
            counts.gap += 1;
            json!({"status":"gap","date":dates[index]})
        }
        Cell::Suspended(_) => {
            counts.suspended += 1;
            json!({"status":"suspended","date":dates[index]})
        }
        Cell::Observed(bar) => {
            counts.observed += 1;
            counts.above_reference += usize::from(bar.close > reference);
            json!({"status":"observed","date":dates[index],"close":bar.close,
            "change":bar.close/close-1.0,"above_reference":bar.close>reference})
        }
    }
}

fn evaluate(
    db: &Connection,
    ctx: &Value,
    rule: Rule,
    signals: bool,
    cancel: &dyn Fn() -> Result<()>,
) -> Result<Value> {
    cancel()?;
    let frozen = Frozen::load(db, ctx)?;
    let lookback = match rule {
        Rule::Project(r) => r.lookback(),
        Rule::Named(p, _) => p.lookback(),
    };
    let warm = frozen.first.saturating_sub(lookback);
    let days = &frozen.calendar[warm..=frozen.last];
    let mut tapes = read_tapes(db, &frozen, warm, cancel)?;
    if matches!(rule, Rule::Named(..)) {
        for cell in tapes.iter_mut().flatten() {
            if matches!(cell, Cell::Suspended(_)) {
                *cell = Cell::Suspended(None);
            }
        }
    }
    let mut totals = Coverage::default();
    let mut timeline = Vec::new();
    let mut t1 = FollowUpCounts::default();
    let mut t5 = FollowUpCounts::default();
    let mut issues = Vec::new();
    let mut history = Vec::with_capacity(lookback);
    for pos in frozen.first - warm..days.len() {
        cancel()?;
        let mut cov = Coverage::default();
        let mut hits = 0;
        let mut rows = Vec::new();
        for (tape, symbol) in tapes.iter().zip(&frozen.members) {
            if let Some(periods) = &frozen.membership
                && !periods[symbol].iter().any(|(start, end)| {
                    start <= &days[pos] && end.as_ref().is_none_or(|end| &days[pos] < end)
                })
            {
                continue;
            }
            cov.total += 1;
            match window(tape, pos, days, lookback) {
                Ok((today, past)) => {
                    cov.valid += 1;
                    if signals {
                        history.clear();
                        history.extend(past.iter().filter_map(|c| c.historic()));
                        let (hit, row) = match rule {
                            Rule::Project(rules) => {
                                signal(symbol, today, &history, rules, days, pos)
                            }
                            Rule::Named(method, _) => {
                                let (hit, mut row) = method.signal(symbol, today, &history);
                                row["window_start"] = json!(days[pos - lookback]);
                                row["previous_date"] = json!(days[pos - 1]);
                                if hit {
                                    let reference =
                                        row["reference"].as_f64().context("缺少信号参考价")?;
                                    row["t1"] = follow_up(
                                        tape,
                                        days,
                                        pos,
                                        1,
                                        today.close,
                                        reference,
                                        &mut t1,
                                    );
                                    row["t5"] = follow_up(
                                        tape,
                                        days,
                                        pos,
                                        5,
                                        today.close,
                                        reference,
                                        &mut t5,
                                    );
                                }
                                (hit, row)
                            }
                        };
                        hits += usize::from(hit);
                        if hit || !matches!(rule, Rule::Named(_, true)) {
                            rows.push(row);
                        }
                    }
                }
                Err(issue) => {
                    match issue.status {
                        "suspended" => cov.suspended += 1,
                        "short" => cov.short += 1,
                        _ => cov.gap += 1,
                    }
                    if signals && frozen.strict && issue.status == "gap" {
                        if matches!(rule, Rule::Project(_)) {
                            bail!("等待行情：{symbol} {}，{}", days[pos], issue.reason);
                        }
                        if issues.is_empty() {
                            issues.push(json!({"symbol":symbol,"date":days[pos],"status":"gap","reason":issue.reason}));
                        }
                    }
                    let row = issue.row(&days[pos], symbol);
                    if signals {
                        if !matches!(rule, Rule::Named(_, true)) {
                            rows.push(row);
                        }
                    } else {
                        issues.push(row);
                    }
                }
            }
        }
        totals.add(&cov);
        if signals {
            let mut day = json!({"date":days[pos],"total":cov.total,"valid":cov.valid,"hits":hits,
                "suspended":cov.suspended,"short":cov.short,"gap":cov.gap});
            day["rows"] = Value::Array(rows);
            timeline.push(day);
        }
    }
    let mut out = frozen.provenance(ctx);
    match rule {
        Rule::Project(rules) => out["rules"] = json!(rules),
        Rule::Named(method, _) => {
            out["hits_only"] = json!(matches!(rule, Rule::Named(_, true)));
            out["pattern"] = json!(method.title());
            out["pattern_version"] = json!(1);
            out["reference_label"] = json!(match method {
                Pattern::VolumeBreakout => "突破前高",
                Pattern::QuietPullback => "回踩日收盘",
            });
            out["performance"] = crate::lab::pattern::performance(&timeline);
            out["follow_up"] = json!({"t1":t1,"t5":t5});
            out["issues"] = json!(issues);
            // The project's parameterized breakout template is not the evaluated rule.
            out.as_object_mut().unwrap().remove("strategy_name");
            out.as_object_mut().unwrap().remove("strategy_version");
        }
    }
    out["partial"] = json!(totals.short > 0 || totals.gap > 0);
    out["waiting"] = json!(frozen.strict && totals.gap > 0);
    out["coverage"] = json!(totals);
    if signals {
        out["days"] = Value::Array(timeline);
    } else {
        out["issues"] = Value::Array(issues);
    }
    Ok(out)
}
