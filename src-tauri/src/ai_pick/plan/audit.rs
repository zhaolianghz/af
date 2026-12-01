//! A model can return valid JSON while forgetting part of the request. These
//! checks can veto that reply. They never create, amend, or execute a plan.
use anyhow::Result;

use super::{Direction, Filter, Metric, Operator, Plan, clarification, metric};

const UNSUPPORTED: &[(&str, &[&str])] = &[
    (
        "历史行情",
        &[
            "均线",
            "移动平均",
            "日线",
            "周线",
            "月线",
            "连续",
            "连涨",
            "连跌",
            "连板",
            "历史",
            "创新高",
            "创新低",
            "新高突破",
            "放量",
            "缩量",
            "上周",
            "上月",
            "去年",
            "上穿",
            "下穿",
            "金叉",
            "死叉",
            "macd",
            "kdj",
            "rsi",
            "布林",
        ],
    ),
    (
        "行业、板块或指数成份",
        &[
            "行业",
            "板块",
            "概念股",
            "成分股",
            "成份股",
            "半导体",
            "银行股",
            "白酒股",
            "医药股",
            "科创板",
            "创业板",
            "沪深300",
            "中证500",
            "中证1000",
            "上证50",
        ],
    ),
    (
        "资金流、财务或交易统计",
        &[
            "净流入",
            "净流出",
            "主力资金",
            "资金流向",
            "北向资金",
            "融资余额",
            "换手率",
            "量比",
            "振幅",
            "涨停",
            "跌停",
            "市值",
            "同比",
            "环比",
            "营收",
            "净利润",
            "股息",
            "分红",
            "毛利率",
            "负债率",
            "净资产收益率",
            "roe",
            "市场均值",
            "中位数",
            "静态市盈率",
            "静态pe",
            "预测市盈率",
        ],
    ),
    (
        "公告或资讯",
        &[
            "新闻",
            "公告",
            "舆情",
            "利好",
            "利空",
            "研报",
            "消息面",
            "消息",
        ],
    ),
];

// Match explicit metric names so an omitted condition or ranking field is visible.
// Other ways to describe a metric remain available to the model.
const NAMES: &[(&str, &[&str])] = &[
    (
        "last_price",
        &["现价", "股价", "最新价", "当前价格", "现行价格"],
    ),
    (
        "price_change_ratio_pct",
        &["涨跌幅", "涨幅", "跌幅", "涨跌比例"],
    ),
    ("price_change", &["涨跌额", "上涨金额", "下跌金额"]),
    ("open_price", &["开盘价", "今开价", "今开"]),
    ("high_price", &["最高价", "日高价"]),
    ("low_price", &["最低价", "日低价"]),
    (
        "prev_price",
        &["昨收价", "昨收", "昨日收盘价", "昨天收盘价", "前收盘价"],
    ),
    ("volume", &["成交量", "成交总量"]),
    ("turnover", &["成交额", "成交金额", "成交总额"]),
    (
        "pe_ttm",
        &[
            "滚动市盈率",
            "市盈率(ttm)",
            "市盈率ttm",
            "ttm市盈率",
            "pettm",
            "pe(ttm)",
            "市盈率",
            "pe",
        ],
    ),
    (
        "pe_mrq",
        &["市盈率(mrq)", "市盈率mrq", "mrq市盈率", "pemrq", "pe(mrq)"],
    ),
    ("pb_mrq", &["市净率", "pb"]),
    ("ps_ttm", &["市销率", "ps"]),
    ("pcf_ttm", &["市现率", "pcf"]),
    ("is_st", &["*st", "st"]),
];

fn normalize(prompt: &str) -> String {
    let text: String = prompt
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| {
            let c = match c {
                '，' => '，',
                '！'..='～' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
                '−' | '﹣' => '-',
                _ => c,
            };
            c.to_ascii_lowercase()
        })
        .collect();
    text.char_indices()
        .filter_map(|(at, c)| {
            let thousands_separator = c == ','
                && text[..at]
                    .bytes()
                    .next_back()
                    .is_some_and(|b| b.is_ascii_digit())
                && text[at + 1..]
                    .bytes()
                    .take_while(u8::is_ascii_digit)
                    .count()
                    == 3;
            (!thousands_separator).then_some(c)
        })
        .collect()
}

fn temporal_unit(text: &str) -> bool {
    [
        "个交易日",
        "交易日",
        "个星期",
        "个季度",
        "个月",
        "天",
        "日",
        "周",
        "月",
        "年",
    ]
    .iter()
    .any(|unit| text.starts_with(unit))
}

fn explicitly_ignored(before: &str, after: &str) -> bool {
    ["不限制", "不区分", "不考虑", "忽略", "不限"]
        .iter()
        .any(|s| before.ends_with(s))
        || ["不限", "不限制", "无要求"]
            .iter()
            .any(|s| after.starts_with(s))
}

fn validate_scope(text: &str) -> Result<()> {
    for &(data, words) in UNSUPPORTED {
        for &word in words {
            for (at, _) in text.match_indices(word) {
                if !explicitly_ignored(&text[..at], &text[at + word.len()..]) {
                    return Err(clarification(format!(
                        "“{word}”需要{data}数据。当前可筛最新行情、成交量额、估值倍数与 ST 标记，请调整这项条件。"
                    )));
                }
            }
        }
    }
    for anchor in ["最近", "过去", "近", "过去的", "此前", "近来"] {
        for (at, _) in text.match_indices(anchor) {
            let tail = &text[at + anchor.len()..];
            if number(tail).is_some_and(|(_, rest)| temporal_unit(rest)) {
                return Err(clarification(
                    "这项条件使用多个交易日或历史区间。请改为针对最新行情截面设置数值或排序条件。",
                ));
            }
        }
    }
    for (start, c) in text.char_indices() {
        if (digit(c).is_some() || c == '十')
            && number(&text[start..]).is_some_and(|(n, rest)| n >= 2.0 && temporal_unit(rest))
        {
            return Err(clarification(
                "所述日期或多日区间需要历史行情。请使用最新行情截面中的指标。",
            ));
        }
    }
    Ok(())
}

struct Mention<'a> {
    metric: &'static Metric,
    start: usize,
    end: usize,
    word: &'a str,
}

fn mentions(text: &str) -> Vec<Mention<'_>> {
    let mut found = Vec::new();
    let mut next = 0;
    for (at, _) in text.char_indices() {
        if at < next {
            continue;
        }
        let rest = &text[at..];
        let mut best: Option<(&str, &str)> = None;
        for &(key, words) in NAMES {
            for &word in words.iter().chain(std::iter::once(&key)) {
                if !rest.starts_with(word) || best.is_some_and(|(_, best)| best.len() >= word.len())
                {
                    continue;
                }
                if word.is_ascii()
                    && (text[..at]
                        .bytes()
                        .next_back()
                        .is_some_and(|c| c.is_ascii_alphabetic())
                        || rest[word.len()..]
                            .bytes()
                            .next()
                            .is_some_and(|c| c.is_ascii_alphabetic()))
                {
                    continue;
                }
                best = Some((key, word));
            }
        }
        if let Some((key, word)) = best {
            next = at + word.len();
            if !explicitly_ignored(&text[..at], &text[next..]) {
                found.push(Mention {
                    metric: metric(key).expect("field alias must refer to the catalog"),
                    start: at,
                    end: next,
                    word,
                });
            }
        }
    }
    found
}

fn digit(c: char) -> Option<char> {
    match c {
        '0'..='9' => Some(c),
        '零' | '〇' => Some('0'),
        '一' => Some('1'),
        '二' | '两' => Some('2'),
        '三' => Some('3'),
        '四' => Some('4'),
        '五' => Some('5'),
        '六' => Some('6'),
        '七' => Some('7'),
        '八' => Some('8'),
        '九' => Some('9'),
        _ => None,
    }
}

// Read an explicitly written number, including common Chinese number units.
// The suffix stays available to distinguish 元, %, 手 and a requested count.
fn number(text: &str) -> Option<(f64, &str)> {
    let text = text.strip_prefix("百分之").unwrap_or(text);
    let mut token = String::new();
    let mut total = 0.0;
    let mut section = 0.0;
    let mut small = 0.0;
    let mut end = 0;
    let mut numeric = false;
    let mut negative = false;
    for (at, c) in text.char_indices() {
        if let Some(d) = digit(c) {
            token.push(d);
            numeric = true;
        } else if at == 0 && matches!(c, '-' | '+' | '负' | '正') {
            negative = matches!(c, '-' | '负');
        } else if matches!(c, '.' | '点')
            && text[at + c.len_utf8()..]
                .chars()
                .next()
                .and_then(digit)
                .is_some()
        {
            token.push('.');
        } else if matches!(c, '十' | '百' | '千' | '万' | '亿') {
            numeric = true;
            let value = if token.is_empty() {
                None
            } else {
                Some(token.parse::<f64>().ok()?)
            };
            token.clear();
            match c {
                '十' | '百' | '千' => {
                    let scale = match c {
                        '十' => 10.0,
                        '百' => 100.0,
                        _ => 1000.0,
                    };
                    small += value.unwrap_or(1.0) * scale;
                }
                '万' => {
                    section +=
                        (small + value.unwrap_or(if small == 0.0 { 1.0 } else { 0.0 })) * 10_000.0;
                    small = 0.0;
                }
                '亿' => {
                    total += (section
                        + small
                        + value.unwrap_or(if section + small == 0.0 { 1.0 } else { 0.0 }))
                        * 100_000_000.0;
                    section = 0.0;
                    small = 0.0;
                }
                _ => unreachable!(),
            }
        } else {
            break;
        }
        end = at + c.len_utf8();
    }
    if !numeric {
        return None;
    }
    let tail = if token.is_empty() {
        0.0
    } else {
        token.parse::<f64>().ok()?
    };
    let value = total + section + small + tail;
    Some((if negative { -value } else { value }, &text[end..]))
}

fn requested_limit(text: &str) -> Result<Option<usize>> {
    let mut count = None;
    let mut next = 0;
    for (at, c) in text.char_indices() {
        if at < next || !(digit(c).is_some() || c == '十') {
            continue;
        }
        let Some((value, rest)) = number(&text[at..]) else {
            continue;
        };
        next = text.len() - rest.len();
        let before = &text[..at];
        if temporal_unit(rest) {
            continue;
        }
        let ordinal = before.ends_with('第') && rest.starts_with('名');
        let top = before.ends_with('前') || before.ends_with("top") || before.ends_with("倒数");
        let count_verb = ["取", "选", "选出", "列出", "返回", "显示", "展示", "给我"]
            .iter()
            .any(|s| before.ends_with(s));
        let stock_count = ["只", "支", "个标的", "个股票", "家公司"]
            .iter()
            .any(|word| rest.starts_with(word))
            || count_verb && ["名", "条", "家", "个"].iter().any(|s| rest.starts_with(s));
        if !(ordinal || top || stock_count) {
            continue;
        }
        if top && rest.starts_with('%') {
            return Err(clarification(
                "百分位排名需要额外的统计口径。请把范围改写为具体名次或数量。",
            ));
        }
        if ordinal && value != 1.0 {
            return Err(clarification(
                "当前可取前若干名。单取指定名次时，请改为查看截至该名次的结果。",
            ));
        }
        if value < 1.0 || value.fract() != 0.0 || value > super::MAX_LIMIT as f64 {
            return Err(clarification(format!(
                "请把股票数量写成 1 到 {} 之间的整数。",
                super::MAX_LIMIT
            )));
        }
        let value = value as usize;
        if count.is_some_and(|previous| previous != value) {
            return Err(clarification(
                "请求涉及不同的返回数量。请明确一次筛选最终需要多少只股票。",
            ));
        }
        count = Some(value);
    }
    if count.is_none()
        && [
            "最高的一只",
            "最低的一只",
            "最大的一只",
            "最小的一只",
            "最高的那只",
            "最低的那只",
        ]
        .iter()
        .any(|s| text.contains(s))
    {
        count = Some(1);
    }
    Ok(count)
}

fn filter_has(
    filter: Option<&Filter>,
    required: bool,
    test: &impl Fn(&Metric, Operator, f64) -> bool,
) -> bool {
    let Some(filter) = filter else {
        return false;
    };
    match filter {
        Filter::Compare { metric, op, value } => test(metric, *op, *value),
        Filter::Any(children) if required => {
            children.iter().all(|c| filter_has(Some(c), required, test))
        }
        Filter::All(children) | Filter::Any(children) => {
            children.iter().any(|c| filter_has(Some(c), required, test))
        }
    }
}

fn has_alternatives(filter: &Filter) -> bool {
    match filter {
        Filter::Any(items) => items.len() > 1 || items.iter().any(has_alternatives),
        Filter::All(items) => items.iter().any(has_alternatives),
        Filter::Compare { .. } => false,
    }
}

const COMPARISONS: &[(Operator, &[&str])] = &[
    (
        Operator::Gte,
        &[
            "大于或等于",
            "高于或等于",
            "大于等于",
            "不少于",
            "不低于",
            "不小于",
            "至少",
            ">=",
            "≥",
        ],
    ),
    (
        Operator::Lte,
        &[
            "小于或等于",
            "低于或等于",
            "小于等于",
            "不超过",
            "不高于",
            "不大于",
            "不多于",
            "最多",
            "至多",
            "<=",
            "≤",
        ],
    ),
    (Operator::Ne, &["不等于", "!=", "≠"]),
    (
        Operator::Gt,
        &["超过", "大于", "高于", "多于", "超出", "超", ">"],
    ),
    (Operator::Lt, &["低于", "小于", "少于", "不到", "不足", "<"]),
    (Operator::Eq, &["等于", "恰好为", "正好为", "="]),
];

fn same_value(left: f64, right: f64) -> bool {
    left == right || (left - right).abs() <= f64::EPSILON * left.abs().max(right.abs()) * 4.0
}

fn threshold(mention: &Mention<'_>, op: Operator, value: f64, unit: &str) -> (Operator, f64) {
    let value = if mention.metric.key == "price_change_ratio_pct" && unit.starts_with('成') {
        value * 10.0
    } else {
        value
    };
    if mention.metric.key == "volume" && unit.starts_with('手') {
        return (op, value * 100.0);
    }
    if mention.word == "跌幅" || mention.word == "下跌金额" {
        let inverted = match op {
            Operator::Gt => Operator::Lt,
            Operator::Gte => Operator::Lte,
            Operator::Lt => Operator::Gt,
            Operator::Lte => Operator::Gte,
            op => op,
        };
        return (inverted, -value.abs());
    }
    if mention.metric.unit == "元" {
        if unit.starts_with('角') {
            return (op, value * 0.1);
        }
        if unit.starts_with('分') {
            return (op, value * 0.01);
        }
    }
    (op, value)
}

fn direct_comparison(mention: &Mention<'_>, after: &str) -> Option<(Operator, f64)> {
    let tail = ["需要", "要求", "必须", "要"]
        .iter()
        .find_map(|s| after.strip_prefix(s))
        .unwrap_or(after);
    for &(op, words) in COMPARISONS {
        if let Some(rest) = words.iter().find_map(|w| tail.strip_prefix(w)) {
            let (value, unit) = number(rest)?;
            return Some(threshold(mention, op, value, unit));
        }
    }
    let (value, unit) = number(tail.strip_prefix('在').unwrap_or(tail))?;
    let postfix = ["元", "股", "手", "倍", "%"]
        .iter()
        .find_map(|s| unit.strip_prefix(s))
        .unwrap_or(unit);
    if ["及以上", "或以上", "以上"]
        .iter()
        .any(|s| postfix.starts_with(s))
    {
        Some(threshold(mention, Operator::Gte, value, unit))
    } else if ["及以下", "或以下", "以下"]
        .iter()
        .any(|s| postfix.starts_with(s))
    {
        Some(threshold(mention, Operator::Lte, value, unit))
    } else {
        None
    }
}

fn range_bounds(mention: &Mention<'_>, after: &str) -> Option<[(Operator, f64); 2]> {
    let range = ["介于", "处于", "在", "从"]
        .iter()
        .find_map(|s| after.strip_prefix(s))
        .unwrap_or(after);
    let (mut first, separator) = number(range)?;
    let first_token = &range[..range.len() - separator.len()];
    let first_unit = ["元", "股", "手", "倍", "%", "成", "角", "分"]
        .iter()
        .find(|s| separator.starts_with(**s))
        .copied()
        .unwrap_or("");
    let separator = &separator[first_unit.len()..];
    let next = ["到", "至", "~", "–", "—", "-", "和"]
        .iter()
        .find_map(|s| separator.strip_prefix(s))?;
    if separator.starts_with('和') && !next.contains("之间") {
        return None;
    }
    let (second, second_unit) = number(next)?;
    let second_token = &next[..next.len() - second_unit.len()];
    if first_unit.is_empty() && !first_token.contains(['亿', '万', '千', '百']) {
        if second_token.ends_with('亿') {
            first *= 100_000_000.0;
        } else if second_token.ends_with('万') {
            first *= 10_000.0;
        }
    }
    let first_unit = if first_unit.is_empty() {
        second_unit
    } else {
        first_unit
    };
    Some([
        threshold(mention, Operator::Gte, first, first_unit),
        threshold(mention, Operator::Lte, second, second_unit),
    ])
}

fn st_value(before: &str, after: &str) -> Option<f64> {
    if [
        "非",
        "非*",
        "排除",
        "剔除",
        "排除所有",
        "去掉",
        "去除",
        "过滤掉",
        "过滤",
        "避开",
        "不要",
        "不含",
        "不看",
        "不包含",
    ]
    .iter()
    .any(|s| before.ends_with(s))
        || ["除外", "排除", "以外", "不要"]
            .iter()
            .any(|s| after.starts_with(s))
    {
        Some(0.0)
    } else if ["只要", "只看", "仅看", "只选", "仅选"]
        .iter()
        .any(|s| before.ends_with(s))
    {
        Some(1.0)
    } else {
        None
    }
}

fn sort_direction(context: &str) -> Option<&'static str> {
    if [
        "高到低",
        "大到小",
        "降序",
        "倒序",
        "最高",
        "最大",
        "高的优先",
    ]
    .iter()
    .any(|s| context.contains(s))
    {
        Some("desc")
    } else if ["低到高", "小到大", "升序", "最低", "最小", "低的优先"]
        .iter()
        .any(|s| context.contains(s))
    {
        Some("asc")
    } else {
        None
    }
}

fn clause_boundary(c: char) -> bool {
    matches!(c, ',' | '，' | '。' | ';' | '、' | '!' | '?')
}

fn check_proposed_values(filter: &Filter, text: &str, mut values: Vec<f64>) -> Result<()> {
    // Zero and one are implicit in predicates such as 红盘, 破净 and 非 ST.
    values.extend([0.0, 1.0]);
    let mut next = 0;
    for (at, _) in text.char_indices() {
        if at < next {
            continue;
        }
        if let Some((value, unit)) = number(&text[at..]) {
            values.push(value.abs());
            if unit.starts_with('手') {
                values.push(value.abs() * 100.0);
            }
            if unit.starts_with('角') {
                values.push(value.abs() * 0.1);
            }
            if unit.starts_with('分') {
                values.push(value.abs() * 0.01);
            }
            if unit.starts_with('成') {
                values.push(value.abs() * 10.0);
            }
            next = text.len() - unit.len();
        }
    }
    fn check(filter: &Filter, values: &[f64]) -> Result<()> {
        match filter {
            Filter::Compare { metric, value, .. }
                if !values.iter().any(|v| same_value(*v, value.abs())) =>
            {
                Err(clarification(format!(
                    "无法从原文核验模型给出的“{} {}”。请写明该指标的阈值或排名。",
                    metric.label,
                    metric.format(*value)
                )))
            }
            Filter::Compare { .. } => Ok(()),
            Filter::All(items) | Filter::Any(items) => {
                items.iter().try_for_each(|item| check(item, values))
            }
        }
    }
    check(filter, &values)
}

pub(super) fn verify_scope(prompt: &str) -> Result<()> {
    validate_scope(&normalize(prompt))
}

pub(super) fn verify(prompt: &str, plan: &Plan) -> Result<()> {
    let text = normalize(prompt);
    let limit = requested_limit(&text)?;
    if limit != plan.limit {
        let message = match limit {
            Some(n) => format!(
                "模型计划未准确保留要求的 {n} 只。请重试，或写成“按某项指标从高到低取前 {n} 只”。"
            ),
            None => {
                "模型计划增加了未能核验的数量限制。请明确需要的数量，或要求返回全部符合条件的股票。"
                    .to_owned()
            }
        };
        return Err(clarification(message));
    }

    let fields = mentions(&text);
    let logical_text = text
        .replace("或等于", "")
        .replace("或以上", "")
        .replace("或以下", "");
    let or = logical_text.contains('或')
        || logical_text.contains("任一")
        || logical_text.contains("其一");
    let mut comparisons = 0;
    let mut verified_values = Vec::new();
    let mut last_sort = None;
    for (i, mention) in fields.iter().enumerate() {
        let prior = i.checked_sub(1).map_or(0, |p| fields[p].end);
        let next = fields.get(i + 1).map_or(text.len(), |m| m.start);
        let before = text[prior..mention.start]
            .rsplit(clause_boundary)
            .next()
            .unwrap_or("");
        let after = text[mention.end..next]
            .split(clause_boundary)
            .next()
            .unwrap_or("");
        let key = mention.metric.key;
        let label = mention.metric.label;
        let filter = plan.filter.as_ref();
        let sort_index = plan.sort.iter().position(|s| s.metric.key == key);
        if key == "is_st"
            && let Some(wanted) = st_value(before, after)
        {
            comparisons += 1;
            if !filter_has(filter, !or, &|m, op, value| {
                m.key == key && op.matches(wanted, value) && !op.matches(1.0 - wanted, value)
            }) {
                return Err(clarification(
                    "模型计划未保留指定的 ST 条件。请重试并注明“排除 ST”或“只看 ST”。",
                ));
            }
        }
        let comparison = direct_comparison(mention, after);
        if let Some((op, value)) = comparison {
            comparisons += 1;
            if !filter_has(filter, !or, &|m, cmp, threshold| {
                m.key == key && cmp == op && same_value(value, threshold)
            }) {
                return Err(clarification(format!(
                    "模型计划未准确保留“{label} {} {}”。请重试或逐项写明条件。",
                    op.sign(),
                    mention.metric.format(value)
                )));
            }
        }
        if let Some(bounds) = range_bounds(mention, after) {
            for (op, value) in bounds {
                comparisons += 1;
                verified_values.push(value.abs());
                if !filter_has(filter, !or, &|m, cmp, threshold| {
                    let bound = matches!(
                        (op, cmp),
                        (Operator::Gte, Operator::Gt | Operator::Gte)
                            | (Operator::Lte, Operator::Lt | Operator::Lte)
                    );
                    m.key == key && bound && same_value(value, threshold)
                }) {
                    return Err(clarification(format!(
                        "模型计划未完整保留“{label}”区间的两个边界。请重试并写明上下限。"
                    )));
                }
            }
        }
        let mut direction = sort_direction(after);
        if mention.word == "跌幅" || mention.word == "下跌金额" {
            direction = direction.map(|d| if d == "asc" { "desc" } else { "asc" });
        }
        let ranked = comparison.is_none()
            && ["按", "按照", "根据", "按其"]
                .iter()
                .any(|s| before.ends_with(s))
            || direction.is_some()
            || ["排名", "排序", "排前", "前"]
                .iter()
                .any(|s| after.starts_with(s));
        if ranked {
            let index = sort_index.ok_or_else(|| {
                clarification(format!(
                    "模型计划遗漏了按“{label}”排序的要求。请重试并指定排序方向。"
                ))
            })?;
            if last_sort.is_some_and(|last| index < last) {
                return Err(clarification(
                    "模型计划改变了排序指标的优先顺序。请重试或写明先按哪项、再按哪项排序。",
                ));
            }
            last_sort = Some(index);
            if matches!(
                (direction, &plan.sort[index].direction),
                (Some("asc"), Direction::Desc) | (Some("desc"), Direction::Asc)
            ) {
                return Err(clarification(format!(
                    "模型计划改变了“{label}”的排序方向。请重试并写明从高到低或从低到高。"
                )));
            }
        }
        if sort_index.is_none() && !filter_has(filter, false, &|m, _, _| m.key == key) {
            return Err(clarification(format!(
                "模型计划遗漏了“{label}”。请重试或逐项写明条件。"
            )));
        }
    }
    if or && comparisons > 1 && !plan.filter.as_ref().is_some_and(has_alternatives) {
        return Err(clarification(
            "模型计划未保留条件之间的“或”关系。请重试或明确哪些条件满足一项即可。",
        ));
    }
    if let Some(filter) = &plan.filter {
        check_proposed_values(filter, &text, verified_values)?;
    }
    Ok(())
}
