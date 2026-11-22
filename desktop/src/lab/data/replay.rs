use super::*;
use serde::Serialize;
use std::collections::HashMap;

struct Frozen {
    dataset: Value,
    pool: Value,
    strategy: Value,
    members: Vec<String>,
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
        Ok(Self {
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
    evaluate(db, ctx, parse_rules(rules)?, false, &|| Ok(()))
}

pub fn replay(
    db: &Connection,
    ctx: &Value,
    rules: &Value,
    cancel: &dyn Fn() -> Result<()>,
) -> Result<Value> {
    evaluate(db, ctx, parse_rules(rules)?, true, cancel)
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

fn evaluate(
    db: &Connection,
    ctx: &Value,
    rules: BreakoutRules,
    signals: bool,
    cancel: &dyn Fn() -> Result<()>,
) -> Result<Value> {
    cancel()?;
    let frozen = Frozen::load(db, ctx)?;
    let warm = frozen.first.saturating_sub(rules.lookback());
    let days = &frozen.calendar[warm..=frozen.last];
    let tapes = read_tapes(db, &frozen, warm, cancel)?;
    let mut totals = Coverage::default();
    let mut timeline = Vec::new();
    let mut issues = Vec::new();
    let mut history = Vec::with_capacity(rules.lookback());
    for pos in frozen.first - warm..days.len() {
        cancel()?;
        let mut cov = Coverage {
            total: tapes.len(),
            ..Coverage::default()
        };
        let mut hits = 0;
        let mut rows = Vec::new();
        for (tape, symbol) in tapes.iter().zip(&frozen.members) {
            match window(tape, pos, days, rules.lookback()) {
                Ok((today, past)) => {
                    cov.valid += 1;
                    if signals {
                        history.clear();
                        history.extend(past.iter().filter_map(|c| c.historic()));
                        let (hit, row) = signal(symbol, today, &history, rules, days, pos);
                        hits += usize::from(hit);
                        rows.push(row);
                    }
                }
                Err(issue) => {
                    match issue.status {
                        "suspended" => cov.suspended += 1,
                        "short" => cov.short += 1,
                        _ => cov.gap += 1,
                    }
                    if signals && frozen.strict && issue.status == "gap" {
                        bail!("等待行情：{symbol} {}，{}", days[pos], issue.reason);
                    }
                    let row = issue.row(&days[pos], symbol);
                    if signals {
                        rows.push(row);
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
    out["rules"] = json!(rules);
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
