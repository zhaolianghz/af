use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAX_SINGLE_FILE_BYTES: usize = 256 * 1024;
pub const MAX_PACKAGE_TOTAL_BYTES: usize = 1024 * 1024;
pub const MAX_AST_DEPTH: usize = 8;
pub const MAX_AST_NODES: usize = 64;
pub const MIN_WINDOW: i64 = 1;
pub const MAX_WINDOW: i64 = 500;

pub const ALLOWED_FILES: &[&str] = &[
    "SKILL.md",
    "rule.dsl.json",
    "params.schema.json",
    "benchmark.json",
];

pub const ALLOWED_PERMISSIONS: &[&str] = &[
    "market:bars_1d",
    "market:bars_intraday",
    "market:instruments",
    "mcp:announcements_readonly",
    "mcp:filings_readonly",
    "mcp:news_readonly",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawSkillPackage {
    pub skill_md: String,
    pub rule_dsl_json: String,
    pub params_schema_json: String,
    pub benchmark_json: Option<String>,
    /// File entries present in the source directory or ZIP (used by Gate 1).
    #[serde(default)]
    pub file_entries: Vec<(String, usize)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillFrontmatter {
    pub id: String,
    pub name: String,
    pub version: String,
    pub category: String,
    pub origin: String,
    pub markets: Vec<String>,
    pub offline_capable: bool,
    pub permissions: Vec<String>,
    #[serde(default)]
    pub default_schedule: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedSkillMd {
    pub frontmatter: SkillFrontmatter,
    pub body: String,
}

pub fn parse_skill_md(raw: &str) -> Result<ParsedSkillMd> {
    let normalized = raw.replace("\r\n", "\n");
    let rest = normalized
        .strip_prefix("---\n")
        .context("SKILL.md 必须以 YAML Frontmatter (`---`) 开头")?;
    let (yaml_part, body_part) = rest
        .split_once("\n---\n")
        .or_else(|| rest.split_once("\n---"))
        .context("SKILL.md 缺少结束分隔符 `---`")?;
    let frontmatter: SkillFrontmatter =
        serde_yaml::from_str(yaml_part).context("SKILL.md Frontmatter YAML 解析失败")?;
    Ok(ParsedSkillMd {
        frontmatter,
        body: body_part.trim().to_string(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamType {
    Integer,
    Number,
    Boolean,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParamSpec {
    pub label: String,
    #[serde(rename = "type")]
    pub param_type: ParamType,
    pub default: serde_json::Value,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub step: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParamsSchemaFile {
    pub schema_version: String,
    pub params: BTreeMap<String, ParamSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct UniverseFilters {
    pub exclude_st: bool,
    pub exclude_suspended: bool,
    pub exclude_limit_up_one_tick: bool,
    pub min_listed_days: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuoteField {
    Open,
    High,
    Low,
    Close,
    Volume,
    Amount,
    TurnoverRate,
    PctChg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndicatorKind {
    Sma,
    Ema,
    Hhv,
    Llv,
    Atr,
    Rsi,
    VolRatio,
    RetN,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MathOp {
    Add,
    Sub,
    Mul,
    Div,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CmpOp {
    Gt,
    Gte,
    Lt,
    Lte,
    Eq,
    CrossAbove,
    CrossBelow,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum IntOrParam {
    Int(i64),
    Param(ParamRef),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParamRef {
    pub param: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum Expr {
    Indicator {
        indicator: IndicatorKind,
        #[serde(default)]
        field: Option<QuoteField>,
        window: IntOrParam,
        #[serde(default)]
        exclude_current: bool,
        #[serde(default)]
        offset: i64,
    },
    Field {
        field: QuoteField,
        #[serde(default)]
        offset: i64,
    },
    Math {
        math: MathOp,
        args: [Box<Expr>; 2],
    },
    Param {
        param: String,
    },
    Const {
        #[serde(rename = "const")]
        value: f64,
    },
}

impl<'de> Deserialize<'de> for Expr {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct IndicatorDe {
            indicator: IndicatorKind,
            #[serde(default)]
            field: Option<QuoteField>,
            window: IntOrParam,
            #[serde(default)]
            exclude_current: bool,
            #[serde(default)]
            offset: i64,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct FieldDe {
            field: QuoteField,
            #[serde(default)]
            offset: i64,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct MathDe {
            math: MathOp,
            args: [Box<Expr>; 2],
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct ParamDe {
            param: String,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct ConstDe {
            #[serde(rename = "const")]
            value: f64,
        }

        let val = serde_json::Value::deserialize(deserializer)?;
        let obj = val
            .as_object()
            .ok_or_else(|| serde::de::Error::custom("表达式节点必须为 JSON 对象"))?;
        if obj.contains_key("indicator") {
            let d: IndicatorDe = serde_json::from_value(val).map_err(serde::de::Error::custom)?;
            Ok(Expr::Indicator {
                indicator: d.indicator,
                field: d.field,
                window: d.window,
                exclude_current: d.exclude_current,
                offset: d.offset,
            })
        } else if obj.contains_key("field") {
            let d: FieldDe = serde_json::from_value(val).map_err(serde::de::Error::custom)?;
            Ok(Expr::Field {
                field: d.field,
                offset: d.offset,
            })
        } else if obj.contains_key("math") {
            let d: MathDe = serde_json::from_value(val).map_err(serde::de::Error::custom)?;
            Ok(Expr::Math {
                math: d.math,
                args: d.args,
            })
        } else if obj.contains_key("param") {
            let d: ParamDe = serde_json::from_value(val).map_err(serde::de::Error::custom)?;
            Ok(Expr::Param { param: d.param })
        } else if obj.contains_key("const") {
            let d: ConstDe = serde_json::from_value(val).map_err(serde::de::Error::custom)?;
            Ok(Expr::Const { value: d.value })
        } else {
            Err(serde::de::Error::custom("未知或不允许的 DSL 表达式算子"))
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BetweenTag {
    Between,
}

#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum Condition {
    All {
        all: Vec<Condition>,
    },
    Any {
        any: Vec<Condition>,
    },
    Not {
        not: Box<Condition>,
    },
    Between {
        op: BetweenTag,
        left: Expr,
        right: [Expr; 2],
    },
    Compare {
        op: CmpOp,
        left: Expr,
        right: Expr,
    },
}

impl<'de> Deserialize<'de> for Condition {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct AllDe {
            all: Vec<Condition>,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct AnyDe {
            any: Vec<Condition>,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct NotDe {
            not: Box<Condition>,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct BetweenDe {
            op: BetweenTag,
            left: Expr,
            right: [Expr; 2],
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct CompareDe {
            op: CmpOp,
            left: Expr,
            right: Expr,
        }

        let val = serde_json::Value::deserialize(deserializer)?;
        let obj = val
            .as_object()
            .ok_or_else(|| serde::de::Error::custom("条件节点必须为 JSON 对象"))?;
        if obj.contains_key("all") {
            let d: AllDe = serde_json::from_value(val).map_err(serde::de::Error::custom)?;
            Ok(Condition::All { all: d.all })
        } else if obj.contains_key("any") {
            let d: AnyDe = serde_json::from_value(val).map_err(serde::de::Error::custom)?;
            Ok(Condition::Any { any: d.any })
        } else if obj.contains_key("not") {
            let d: NotDe = serde_json::from_value(val).map_err(serde::de::Error::custom)?;
            Ok(Condition::Not { not: d.not })
        } else if obj.get("op").and_then(|v| v.as_str()) == Some("between") {
            let d: BetweenDe = serde_json::from_value(val).map_err(serde::de::Error::custom)?;
            Ok(Condition::Between {
                op: d.op,
                left: d.left,
                right: d.right,
            })
        } else if obj.contains_key("op") {
            let d: CompareDe = serde_json::from_value(val).map_err(serde::de::Error::custom)?;
            Ok(Condition::Compare {
                op: d.op,
                left: d.left,
                right: d.right,
            })
        } else {
            Err(serde::de::Error::custom("未知或不允许的 DSL 条件节点"))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RankDirection {
    Desc,
    Asc,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RankBy {
    pub direction: RankDirection,
    pub expr: Expr,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DslRule {
    pub dsl_version: String,
    pub timeframe: String,
    #[serde(default)]
    pub universe_filters: UniverseFilters,
    pub entry_rule: Condition,
    #[serde(default)]
    pub rank_by: Option<RankBy>,
    #[serde(default)]
    pub evidence_fields: BTreeMap<String, Expr>,
}

pub fn validate_param_value(key: &str, spec: &ParamSpec, val: &serde_json::Value) -> Result<f64> {
    match spec.param_type {
        ParamType::Integer => {
            let n = val
                .as_i64()
                .ok_or_else(|| anyhow::anyhow!("参数 `{key}` 须为整数"))?;
            let f = n as f64;
            if let Some(min) = spec.min
                && f < min
            {
                bail!("参数 `{key}` = {n} 小于下限 {min}");
            }
            if let Some(max) = spec.max
                && f > max
            {
                bail!("参数 `{key}` = {n} 超过上限 {max}");
            }
            Ok(f)
        }
        ParamType::Number => {
            let f = val
                .as_f64()
                .filter(|v| v.is_finite())
                .ok_or_else(|| anyhow::anyhow!("参数 `{key}` 须为有限数值"))?;
            if let Some(min) = spec.min
                && f < min
            {
                bail!("参数 `{key}` = {f} 小于下限 {min}");
            }
            if let Some(max) = spec.max
                && f > max
            {
                bail!("参数 `{key}` = {f} 超过上限 {max}");
            }
            Ok(f)
        }
        ParamType::Boolean => {
            let b = val
                .as_bool()
                .ok_or_else(|| anyhow::anyhow!("参数 `{key}` 须为布尔值"))?;
            Ok(if b { 1.0 } else { 0.0 })
        }
    }
}
