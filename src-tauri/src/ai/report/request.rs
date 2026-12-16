use crate::storage::resolve_instrument_symbol;
use anyhow::{Context, Result, ensure};
use regex::Regex;
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Debug, Serialize)]
pub(super) struct Request {
    pub symbol: String,
    pub name: String,
    pub financial: bool,
    pub dca: bool,
    pub periods: usize,
    pub years: u32,
    pub monthly: bool,
    pub amount: u32,
    pub ai: bool,
}

fn topics(prompt: &str) -> (bool, bool) {
    let both = prompt.contains("/report") || prompt.contains("个股研究报告");
    let finance = [
        "财报",
        "财务分析",
        "财务数据",
        "财务指标",
        "财务报告",
        "主要财务",
    ]
    .iter()
    .any(|s| prompt.contains(s));
    (finance || both, prompt.contains("定投") || both)
}

pub(crate) fn matches(prompt: &str) -> bool {
    let (finance, dca) = topics(prompt);
    (finance || dca)
        && ![
            "筛选",
            "选股",
            "全市场",
            "全A股",
            "/screen",
            "/ab",
            "什么是",
            "是什么意思",
            "怎么计算",
        ]
        .iter()
        .any(|s| prompt.contains(s))
}

fn number(s: &str, pattern: &str, default: u32, max: u32, label: &str) -> Result<u32> {
    let re = Regex::new(pattern)?;
    let mut values = BTreeSet::new();
    for cap in re.captures_iter(s) {
        let raw = &cap[1];
        let value = match raw {
            "十" => 10,
            "十一" => 11,
            "十二" => 12,
            "两" => 2,
            _ => "零一二三四五六七八九"
                .chars()
                .position(|c| raw == c.to_string())
                .map(|n| n as u32)
                .or_else(|| raw.parse().ok())
                .unwrap_or(0),
        };
        ensure!(
            (1..=max).contains(&value),
            "{label}请填写 1 至 {max} 的整数"
        );
        values.insert(value);
    }
    ensure!(values.len() <= 1, "请指定一个{label}");
    Ok(values.first().copied().unwrap_or(default))
}

impl Request {
    pub fn parse(conn: &Connection, prompt: &str) -> Result<Self> {
        let (financial, dca) = topics(prompt);
        let normalized =
            Regex::new(r"([0-9]{1,3}),([0-9]{3})\s*元")?.replace_all(prompt, "${1}${2}元");
        let normalized = Regex::new(r"(定投|入金|投入|每周|每月)\s*([0-9]{1,5})([，。、,]|$)")?
            .replace_all(&normalized, "${1}${2}元${3}");
        let mut ids = BTreeSet::new();
        let mut parameters = normalized.to_string();
        let tokens = Regex::new(r"(?i)[0-9]+(?:\.(?:SH|SZ|BJ)|\s*元)?")?;
        for token in tokens.find_iter(&normalized) {
            let raw = token.as_str();
            if !raw.ends_with('元') && raw.split('.').next().is_some_and(|code| code.len() == 6) {
                ids.insert(resolve_instrument_symbol(conn, raw)?);
                parameters.replace_range(token.range(), &"#".repeat(raw.len()));
            }
        }
        let s = parameters.replace([' ', '\t', '\n'], "");
        let periods = number(
            &s,
            r"([0-9一二两三四五六七八九十]+)(?:期|个季度)",
            4,
            12,
            "财报期数",
        )?;
        let years = if dca {
            number(&s, r"([-0-9.一二两三四五六七八九十]+)年", 3, 10, "回测年数")?
        } else {
            ensure!(
                !Regex::new(r"[0-9]{4}年")?.is_match(&s),
                "财报目前按最近披露的期数查询，请指定 1 至 12 期。"
            );
            3
        };
        let amount = number(
            &s,
            r"([-+0-9.一二两三四五六七八九十百千万]+)元",
            1000,
            1_000_000,
            "每期入金（元）",
        )?;
        let monthly = s.contains("每月") || s.contains("月定投") || s.contains("按月");
        if dca {
            ensure!(
                ![
                    "每天",
                    "每日",
                    "按日",
                    "每季",
                    "每两周",
                    "每双周",
                    "隔周",
                    "双周",
                    "个月",
                    "半年",
                    "每周二",
                    "每周三",
                    "每周四",
                    "每周五"
                ]
                .iter()
                .any(|w| s.contains(w))
                    && !(monthly && (s.contains("每周") || s.contains("周定投")))
                    && !Regex::new(r"每[2-9]周|每[2-9]月|[0-9]{4}[-/][0-9]|每月[0-9]+[日号]")?
                        .is_match(&s),
                "请选择每周或每月首个交易日定投，回测区间支持最近 1 至 10 个整年。"
            );
        }

        let mut stmt = conn.prepare(
            "SELECT symbol FROM instruments WHERE length(name)>=2 AND name!=symbol AND instr(?1, name)>0"
        )?;
        for row in stmt.query_map([&s], |r| r.get::<_, String>(0))? {
            ids.insert(row?);
        }
        ensure!(ids.len() <= 1, "请一次研究一只股票，并核对简称和代码。");
        let (symbol, name) = if let Some(symbol) = ids.pop_first() {
            let name = conn
                .query_row(
                    "SELECT name FROM instruments WHERE symbol=?1 AND name!=symbol",
                    [&symbol],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or_default();
            (symbol, name)
        } else {
            // Limit the public lookup to a short name candidate.
            let re = Regex::new(
                r"^(?:请)?(?:帮我)?(?:分析|查看|研究|生成|查询|对比|给我)?([\p{Han}A-Za-z*]{2,8}?)(?:的|最近|近[一二三四五六七八九十0-9]|过去|财报|财务|定投|每周|每月)",
            )?;
            let name = re.captures(&s).map(|c| c[1].to_owned()).context(
                "请指定一只 A 股，例如「601012 最近四期财报，近三年每周定投 1000 元」。",
            )?;
            let symbol = super::finance::find_symbol(&name)?;
            (symbol, name)
        };
        let (code, market) = symbol.split_once('.').context("股票代码缺少市场")?;
        crate::source::stock_symbol(code, market)?;
        Ok(Self {
            symbol,
            name,
            financial,
            dca,
            periods: periods as usize,
            years,
            monthly,
            amount,
            ai: Regex::new(r"(?i)(?:附|用|加上|开启|需要|请|并|^|，)AI解读")?.is_match(&s),
        })
    }
}
