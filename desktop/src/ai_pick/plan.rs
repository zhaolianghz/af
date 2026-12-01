use std::{cmp::Ordering, fmt};

use anyhow::{Result, anyhow};
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

use super::Row;

mod audit;
mod model;
#[cfg(test)]
pub use model::interpret;
pub use model::{interpret_checked, interpret_local};

const MAX_DEPTH: usize = 6;
const MAX_CONDITIONS: usize = 32;
const MAX_SORT_FIELDS: usize = 3;
const MAX_LIMIT: usize = 10_000;

#[derive(Debug)]
struct Clarification(String);

impl fmt::Display for Clarification {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Clarification {}

fn clarification(message: impl Into<String>) -> anyhow::Error {
    Clarification(message.into()).into()
}

pub fn is_clarification(error: &anyhow::Error) -> bool {
    error.is::<Clarification>()
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Source {
    Quote,
    Valuation,
    Name,
}

#[derive(Debug)]
struct Metric {
    key: &'static str,
    label: &'static str,
    unit: &'static str,
    source: Source,
}

impl Metric {
    const fn new(
        key: &'static str,
        label: &'static str,
        unit: &'static str,
        source: Source,
    ) -> Self {
        Self {
            key,
            label,
            unit,
            source,
        }
    }

    fn read(&self, row: &Row) -> Option<f64> {
        if self.source == Source::Name {
            let name = row.name.as_deref()?.trim();
            if name.is_empty() {
                return None;
            }
            let name = name.to_ascii_uppercase();
            // Exchanges can prefix the short name on ex-rights/dividend dates.
            let name = ["XD", "XR", "DR"]
                .iter()
                .find_map(|p| name.strip_prefix(p))
                .unwrap_or(&name)
                .trim_start();
            let risk = ["ST", "*ST", "SST", "S*ST"]
                .iter()
                .any(|p| name.starts_with(p));
            return Some(if risk { 1.0 } else { 0.0 });
        }
        row.values.get(self.key).copied().filter(|v| v.is_finite())
    }

    fn format(&self, value: f64) -> String {
        if self.source == Source::Name {
            return if value == 1.0 {
                "1（ST）"
            } else {
                "0（非 ST）"
            }
            .to_owned();
        }
        let value = if value == 0.0 { 0.0 } else { value };
        format!("{value}{}", self.unit)
    }
}

// This catalog is also sent to the planner, so every field has one unit and source.
const METRICS: &[Metric] = &[
    Metric::new("last_price", "最新价", "元", Source::Quote),
    Metric::new("price_change", "涨跌额", "元", Source::Quote),
    Metric::new("price_change_ratio_pct", "涨跌幅", "%", Source::Quote),
    Metric::new("open_price", "开盘价", "元", Source::Quote),
    Metric::new("high_price", "日内最高价", "元", Source::Quote),
    Metric::new("low_price", "日内最低价", "元", Source::Quote),
    Metric::new("prev_price", "昨收价", "元", Source::Quote),
    Metric::new("volume", "成交量", "股", Source::Quote),
    Metric::new("turnover", "成交额", "元", Source::Quote),
    Metric::new("pe_ttm", "滚动市盈率（TTM）", "倍", Source::Valuation),
    Metric::new("pe_mrq", "市盈率（MRQ）", "倍", Source::Valuation),
    Metric::new("pb_mrq", "市净率（MRQ）", "倍", Source::Valuation),
    Metric::new("ps_ttm", "滚动市销率（TTM）", "倍", Source::Valuation),
    Metric::new("pcf_ttm", "滚动市现率（TTM）", "倍", Source::Valuation),
    Metric::new("is_st", "ST 标记", "0 为非 ST，1 为 ST", Source::Name),
];

fn metric(key: &str) -> Result<&'static Metric> {
    METRICS.iter().find(|metric| metric.key == key).ok_or_else(|| {
        clarification("条件包含当前数据源无法核验的指标。可使用最新行情、成交量额、估值倍数或 ST 标记，请调整条件。")
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Operator {
    Gt,
    Gte,
    Lt,
    Lte,
    Eq,
    Ne,
}

impl Operator {
    fn parse(op: &str) -> Result<Self> {
        Ok(match op {
            "gt" => Self::Gt,
            "gte" => Self::Gte,
            "lt" => Self::Lt,
            "lte" => Self::Lte,
            "eq" => Self::Eq,
            "ne" => Self::Ne,
            _ => {
                return Err(clarification(
                    "请给出明确的数值比较关系，如大于、至少、小于、至多、等于或不等于。",
                ));
            }
        })
    }

    fn sign(self) -> &'static str {
        match self {
            Self::Gt => ">",
            Self::Gte => "≥",
            Self::Lt => "<",
            Self::Lte => "≤",
            Self::Eq => "=",
            Self::Ne => "≠",
        }
    }

    fn matches(self, actual: f64, value: f64) -> bool {
        match self {
            Self::Gt => actual > value,
            Self::Gte => actual >= value,
            Self::Lt => actual < value,
            Self::Lte => actual <= value,
            Self::Eq => actual == value,
            Self::Ne => actual != value,
        }
    }
}

#[derive(Debug)]
enum Filter {
    Compare {
        metric: &'static Metric,
        op: Operator,
        value: f64,
    },
    All(Vec<Filter>),
    Any(Vec<Filter>),
}

impl Filter {
    fn describe(&self) -> String {
        match self {
            Self::Compare { metric, op, value } => {
                format!("{} {} {}", metric.label, op.sign(), metric.format(*value))
            }
            Self::All(children) | Self::Any(children) => {
                let joiner = if matches!(self, Self::All(_)) {
                    " 且 "
                } else {
                    " 或 "
                };
                let conditions = children.iter().map(Self::describe).collect::<Vec<_>>();
                format!("（{}）", conditions.join(joiner))
            }
        }
    }

    fn uses_source(&self, source: Source) -> bool {
        match self {
            Self::Compare { metric, .. } => metric.source == source,
            Self::All(children) | Self::Any(children) => {
                children.iter().any(|child| child.uses_source(source))
            }
        }
    }

    // None is unknown. Retain witnesses only for branches proven true.
    fn evaluate(&self, row: &Row, reasons: &mut Vec<String>) -> Option<bool> {
        let start = reasons.len();
        let result = match self {
            Self::Compare { metric, op, value } => {
                let actual = metric.read(row)?;
                if !op.matches(actual, *value) {
                    return Some(false);
                }
                reasons.push(format!(
                    "{} {} {} {}",
                    metric.label,
                    metric.format(actual),
                    op.sign(),
                    metric.format(*value)
                ));
                Some(true)
            }
            Self::All(children) => {
                let mut result = Some(true);
                for child in children {
                    match child.evaluate(row, reasons) {
                        Some(false) => {
                            result = Some(false);
                            break;
                        }
                        None => result = None,
                        Some(true) => {}
                    }
                }
                result
            }
            Self::Any(children) => {
                let mut result = Some(false);
                for child in children {
                    match child.evaluate(row, reasons) {
                        Some(true) => result = Some(true),
                        None if result == Some(false) => result = None,
                        _ => {}
                    }
                }
                result
            }
        };
        if result != Some(true) {
            reasons.truncate(start);
        }
        result
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Direction {
    Asc,
    Desc,
}

impl Direction {
    fn describe(&self) -> &'static str {
        match self {
            Self::Asc => "从低到高",
            Self::Desc => "从高到低",
        }
    }
}

#[derive(Debug)]
struct Sort {
    metric: &'static Metric,
    direction: Direction,
}

#[derive(Debug)]
pub struct Plan {
    filter: Option<Filter>,
    sort: Vec<Sort>,
    limit: Option<usize>,
}

// Require the model to set filter/limit to null explicitly when they do not apply.
fn nullable<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<T>, D::Error> {
    Option::deserialize(d)
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
enum ModelPlan {
    Ok {
        #[serde(deserialize_with = "nullable")]
        filter: Option<RawFilter>,
        sort: Vec<RawSort>,
        #[serde(deserialize_with = "nullable")]
        limit: Option<usize>,
    },
    Clarify {
        message: String,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSort {
    field: String,
    direction: Direction,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFilter {
    all: Option<Vec<RawFilter>>,
    any: Option<Vec<RawFilter>>,
    field: Option<String>,
    op: Option<String>,
    value: Option<f64>,
}

impl RawFilter {
    fn validate(self, depth: usize, leaves: &mut usize) -> Result<Filter> {
        if depth > MAX_DEPTH {
            return Err(clarification(format!(
                "条件嵌套超过 {MAX_DEPTH} 层，请简化条件组合。"
            )));
        }
        match (self.all, self.any, self.field, self.op, self.value) {
            (None, None, Some(field), Some(op), Some(value)) => {
                *leaves += 1;
                if *leaves > MAX_CONDITIONS {
                    return Err(clarification(format!(
                        "一次最多支持 {MAX_CONDITIONS} 项数值条件，请分次筛选。"
                    )));
                }
                let metric = metric(&field)?;
                let op = Operator::parse(&op)?;
                if !value.is_finite() {
                    return Err(clarification("请为每个条件指定有限的数值。"));
                }
                if metric.source == Source::Name
                    && (!matches!(op, Operator::Eq | Operator::Ne) || !matches!(value, 0.0 | 1.0))
                {
                    return Err(clarification("ST 条件可指定“只看 ST”或“排除 ST”。"));
                }
                Ok(Filter::Compare { metric, op, value })
            }
            (all, any, None, None, None) if all.is_some() != any.is_some() => {
                let require_all = all.is_some();
                let children = all.or(any).unwrap_or_default();
                if children.is_empty() {
                    return Err(clarification(
                        "一个条件组为空，请补充要满足的指标或排序方式。",
                    ));
                }
                let children = children
                    .into_iter()
                    .map(|c| c.validate(depth + 1, leaves))
                    .collect::<Result<_>>()?;
                Ok(if require_all {
                    Filter::All(children)
                } else {
                    Filter::Any(children)
                })
            }
            _ => Err(clarification(
                "有条件无法按指定结构执行，请写明各项指标、比较值以及“且”或“或”的关系。",
            )),
        }
    }
}

struct Candidate<'a> {
    row: &'a Row,
    reasons: Vec<String>,
    sort_values: Vec<f64>,
}

impl Candidate<'_> {
    fn into_json(self, rank: Option<usize>, uses_valuations: bool) -> Value {
        json!({
            "symbol": self.row.symbol,
            "name": self.row.name,
            "price": self.row.values.get("last_price").filter(|v| v.is_finite()),
            "quote_ms": self.row.quote_ms,
            "valuation_ms": self.row.valuation_ms.filter(|_| uses_valuations),
            "reasons": self.reasons,
            "rank": rank,
        })
    }
}

impl Plan {
    fn parse(content: &str, key: Option<&str>) -> Result<Self> {
        let response: ModelPlan = serde_json::from_str(content)
            .map_err(|_| anyhow!("模型返回的 JSON 计划含有未知字段、缺少必要字段或格式错误。请核对模型是否支持 JSON 输出后重试。"))?;
        let (filter, sorts, limit) = match response {
            ModelPlan::Ok {
                filter,
                sort,
                limit,
            } => (filter, sort, limit),
            ModelPlan::Clarify { message } => {
                let message = message.trim();
                if message.is_empty()
                    || message.chars().count() > 400
                    || message.chars().any(char::is_control)
                    || key.is_some_and(|key| !key.is_empty() && message.contains(key))
                {
                    return Err(clarification(
                        "请写明筛选指标、阈值或排序依据，并说明需要的数量。",
                    ));
                }
                return Err(clarification(message));
            }
        };
        let mut leaves = 0;
        let filter = filter.map(|f| f.validate(1, &mut leaves)).transpose()?;
        if filter.is_none() && sorts.is_empty() {
            return Err(clarification(
                "请指定至少一个可核验的条件，或说明按哪项指标排序。",
            ));
        }
        if sorts.len() > MAX_SORT_FIELDS {
            return Err(clarification(format!(
                "一次最多支持 {MAX_SORT_FIELDS} 项排序指标，请指定优先顺序。"
            )));
        }
        let mut sort: Vec<Sort> = Vec::with_capacity(sorts.len());
        for raw in sorts {
            let metric = metric(&raw.field)?;
            if sort.iter().any(|s| s.metric.key == metric.key) {
                return Err(clarification(format!(
                    "{}有重复的排序要求，请指定一个方向。",
                    metric.label
                )));
            }
            sort.push(Sort {
                metric,
                direction: raw.direction,
            });
        }
        if let Some(limit) = limit {
            if !(1..=MAX_LIMIT).contains(&limit) {
                return Err(clarification(format!(
                    "请指定 1 到 {MAX_LIMIT} 之间的正整数作为返回数量。"
                )));
            }
            if sort.is_empty() {
                return Err(clarification(
                    "请指定取前几名时所用的排序指标和方向，例如按成交额从高到低。",
                ));
            }
        }
        Ok(Self {
            filter,
            sort,
            limit,
        })
    }

    fn uses_source(&self, source: Source) -> bool {
        self.filter.as_ref().is_some_and(|f| f.uses_source(source))
            || self.sort.iter().any(|s| s.metric.source == source)
    }
    pub fn needs_valuations(&self) -> bool {
        self.uses_source(Source::Valuation)
    }
    pub fn needs_names(&self) -> bool {
        self.uses_source(Source::Name)
    }

    pub fn has_sort(&self) -> bool {
        !self.sort.is_empty()
    }

    pub fn describe(&self) -> Vec<String> {
        let mut items = Vec::new();
        if let Some(filter) = &self.filter {
            items.push(filter.describe());
        }
        if !self.sort.is_empty() {
            let fields = self
                .sort
                .iter()
                .map(|s| format!("{}{}", s.metric.label, s.direction.describe()))
                .collect::<Vec<_>>();
            items.push(format!(
                "按{}排序，同值按证券代码升序",
                fields.join("，再按")
            ));
        }
        if let Some(limit) = self.limit {
            items.push(format!("取前 {limit} 名"));
        }
        items
    }

    pub fn screen(&self, rows: &[Row]) -> Result<Value> {
        let uses_valuations = self.needs_valuations();
        let mut rankable = Vec::new();
        let mut without_sort = Vec::new();
        let mut predicate_missing = 0;
        let mut sort_missing = 0;
        for row in rows {
            let mut reasons = Vec::new();
            let pass = self
                .filter
                .as_ref()
                .map_or(Some(true), |f| f.evaluate(row, &mut reasons));
            match pass {
                Some(true) => {}
                Some(false) => continue,
                None => {
                    predicate_missing += 1;
                    continue;
                }
            }
            let sort_values = self
                .sort
                .iter()
                .map(|s| s.metric.read(row))
                .collect::<Option<Vec<_>>>();
            if let Some(sort_values) = sort_values {
                rankable.push(Candidate {
                    row,
                    reasons,
                    sort_values,
                });
            } else {
                sort_missing += 1;
                // Without a top-N cutoff, a confirmed filter match can still be shown unranked.
                if self.limit.is_none() && self.filter.is_some() {
                    let missing_fields = self
                        .sort
                        .iter()
                        .filter(|s| s.metric.read(row).is_none())
                        .map(|s| s.metric.label)
                        .collect::<Vec<_>>();
                    reasons.push(format!("缺少{}，未参与排序", missing_fields.join("、")));
                    without_sort.push(Candidate {
                        row,
                        reasons,
                        sort_values: Vec::new(),
                    });
                }
            }
        }
        rankable.sort_by(|a, b| {
            for ((left, right), sort) in a.sort_values.iter().zip(&b.sort_values).zip(&self.sort) {
                // Metric::read already excluded NaN and infinity.
                let order = left.partial_cmp(right).unwrap_or(Ordering::Equal);
                if order != Ordering::Equal {
                    return match sort.direction {
                        Direction::Asc => order,
                        Direction::Desc => order.reverse(),
                    };
                }
            }
            a.row.symbol.cmp(&b.row.symbol)
        });
        without_sort.sort_by(|a, b| a.row.symbol.cmp(&b.row.symbol));
        let rankable_count = rankable.len();
        let sort_only = self.filter.is_none();
        let matched = if sort_only {
            rankable_count
        } else {
            rankable_count + sort_missing
        };
        if let Some(limit) = self.limit {
            rankable.truncate(limit);
        }
        let mut candidates = Vec::with_capacity(rankable.len() + without_sort.len());
        for (index, mut candidate) in rankable.into_iter().enumerate() {
            let rank = (!self.sort.is_empty()).then_some(index + 1);
            if let Some(rank) = rank {
                let values = self
                    .sort
                    .iter()
                    .zip(&candidate.sort_values)
                    .map(|(s, value)| {
                        format!(
                            "{} {}（{}）",
                            s.metric.label,
                            s.metric.format(*value),
                            s.direction.describe()
                        )
                    })
                    .collect::<Vec<_>>();
                let position = match self.limit {
                    Some(limit) => format!("可核验数据中第 {rank} 名 ≤ 限定的前 {limit} 名"),
                    None => format!("可核验数据中第 {rank} 名"),
                };
                candidate
                    .reasons
                    .push(format!("{}，{position}", values.join("，")));
            }
            candidates.push(candidate.into_json(rank, uses_valuations));
        }
        candidates.extend(
            without_sort
                .into_iter()
                .map(|c| c.into_json(None, uses_valuations)),
        );
        let missing = predicate_missing + sort_missing;
        Ok(json!({
            "evaluated": rows.len() - missing,
            "missing": missing,
            "predicate_missing": predicate_missing,
            "sort_missing": sort_missing,
            "sort_only": sort_only,
            "rankable": rankable_count,
            "ranking_complete": self.sort.is_empty() || missing == 0,
            "matched": matched,
            "candidates": candidates,
        }))
    }
}

#[cfg(test)]
mod tests;
