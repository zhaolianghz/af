use super::ast::*;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GateResult {
    pub gate: String,
    pub passed: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidationSummary {
    pub passed: bool,
    pub warmup_bars: usize,
    pub max_depth: usize,
    pub node_count: usize,
    pub gates: Vec<GateResult>,
}

#[derive(Debug, Clone)]
pub struct ValidatedSkill {
    pub frontmatter: SkillFrontmatter,
    pub body: String,
    pub rule: DslRule,
    pub schema: ParamsSchemaFile,
    pub resolved_params: BTreeMap<String, f64>,
    pub benchmark: Option<serde_json::Value>,
    pub summary: ValidationSummary,
}

pub struct SkillValidator;

impl SkillValidator {
    /// Runs all 5 mandatory static read-only sandbox gates specified in
    /// `docs/plans/2026-11-25-stock-selection-skill-spec.md`.
    pub fn validate(
        pkg: &RawSkillPackage,
        param_overrides: Option<&BTreeMap<String, serde_json::Value>>,
    ) -> Result<ValidatedSkill> {
        let mut gates = Vec::with_capacity(5);

        // --- Gate 1: Package structure, zero script execution & size guard ---
        let mut total_bytes = pkg.skill_md.len()
            + pkg.rule_dsl_json.len()
            + pkg.params_schema_json.len()
            + pkg.benchmark_json.as_ref().map_or(0, String::len);
        for (name, len) in &pkg.file_entries {
            ensure!(
                !name.contains("..") && !name.starts_with('/') && !name.contains('\\'),
                "门禁 1 拦截: 非法路径 `{name}`"
            );
            let lower = name.to_ascii_lowercase();
            ensure!(
                !lower.ends_with(".py")
                    && !lower.ends_with(".sh")
                    && !lower.ends_with(".js")
                    && !lower.ends_with(".ts")
                    && !lower.ends_with(".wasm")
                    && !lower.ends_with(".exe")
                    && !lower.ends_with(".dylib")
                    && !lower.ends_with(".so"),
                "门禁 1 拦截: 禁止包含任何可执行或脚本文件 `{name}`"
            );
            ensure!(
                ALLOWED_FILES.contains(&name.as_str()),
                "门禁 1 拦截: 存在白名单之外的文件 `{name}`"
            );
            ensure!(
                *len <= MAX_SINGLE_FILE_BYTES,
                "门禁 4 拦截: 单文件 `{name}` 体积超过 256 KB 上限"
            );
        }
        ensure!(
            pkg.skill_md.len() <= MAX_SINGLE_FILE_BYTES
                && pkg.rule_dsl_json.len() <= MAX_SINGLE_FILE_BYTES
                && pkg.params_schema_json.len() <= MAX_SINGLE_FILE_BYTES
                && pkg
                    .benchmark_json
                    .as_ref()
                    .is_none_or(|b| b.len() <= MAX_SINGLE_FILE_BYTES),
            "门禁 4 拦截: 存在超过 256 KB 的单文件"
        );
        if !pkg.file_entries.is_empty() {
            total_bytes = pkg.file_entries.iter().map(|(_, s)| *s).sum();
        }
        ensure!(
            total_bytes <= MAX_PACKAGE_TOTAL_BYTES,
            "门禁 4 拦截: Skill 总包解压体积超过 1 MB 上限"
        );
        gates.push(GateResult {
            gate: "门禁 1 · 包结构与零脚本执行".into(),
            passed: true,
            detail: format!("仅包含白名单纯文本规范文件（总计 {} B）", total_bytes),
        });

        // Parse SKILL.md & schemas
        let parsed_md = parse_skill_md(&pkg.skill_md)?;
        let fm = &parsed_md.frontmatter;
        ensure!(
            fm.id.contains('/') && !fm.id.contains("..") && fm.id.len() <= 80,
            "SKILL.md `id` 必须遵循 `<namespace>/<slug>` 格式"
        );
        ensure!(
            matches!(
                fm.category.as_str(),
                "trend_breakout"
                    | "pullback"
                    | "event_driven"
                    | "fundamental"
                    | "review_tool"
                    | "risk_discipline"
                    | "risk_redline"
            ),
            "不支持的 Skill 分类 `{}`",
            fm.category
        );
        ensure!(
            matches!(fm.origin.as_str(), "builtin" | "user" | "community"),
            "不支持的来源标识 `{}`",
            fm.origin
        );

        // --- Gate 2: Read-only permissions whitelist ---
        let allowed_set: HashSet<&str> = ALLOWED_PERMISSIONS.iter().copied().collect();
        for perm in &fm.permissions {
            let trimmed = perm.trim();
            if trimmed.starts_with("trade:")
                || trimmed == "ledger:write"
                || trimmed == "memory:write"
                || trimmed == "network:raw"
                || trimmed.starts_with("shell:")
                || trimmed.starts_with("fs:")
                || !allowed_set.contains(trimmed)
            {
                bail!("门禁 2 拦截: 拒绝未授权或写操作权限 `{trimmed}`");
            }
        }
        gates.push(GateResult {
            gate: "门禁 2 · 只读权限白名单".into(),
            passed: true,
            detail: format!("全部 {} 项权限均为只读白名单权限", fm.permissions.len()),
        });

        let schema: ParamsSchemaFile =
            serde_json::from_str(&pkg.params_schema_json).context("params.schema.json 解析失败")?;
        ensure!(schema.schema_version == "1.0", "仅支持 schema_version 1.0");

        let mut resolved_params = BTreeMap::new();
        for (key, spec) in &schema.params {
            let val = param_overrides
                .and_then(|m| m.get(key))
                .unwrap_or(&spec.default);
            let numeric = validate_param_value(key, spec, val)?;
            resolved_params.insert(key.clone(), numeric);
        }
        if let Some(overrides) = param_overrides {
            for k in overrides.keys() {
                ensure!(schema.params.contains_key(k), "未声明的参数覆写 `{k}`");
            }
        }

        let rule: DslRule =
            serde_json::from_str(&pkg.rule_dsl_json).context("rule.dsl.json 解析失败")?;
        ensure!(rule.dsl_version == "1.0", "仅支持 dsl_version 1.0");
        ensure!(
            matches!(rule.timeframe.as_str(), "1d" | "60m" | "15m"),
            "仅支持 1d / 60m / 15m 周期"
        );

        // --- Gate 3 & 4: Lookahead Guard, Warmup calculation, AST Depth & Node Guard ---
        let (warmup_bars, max_depth, node_count) = {
            let mut tracker = AstTracker::new(&schema, &resolved_params);
            tracker.visit_condition(&rule.entry_rule, 1)?;
            if let Some(rank) = &rule.rank_by {
                tracker.visit_expr(&rank.expr, 1)?;
            }
            for expr in rule.evidence_fields.values() {
                tracker.visit_expr(expr, 1)?;
            }
            if let Some(min_days) = rule.universe_filters.min_listed_days {
                let _ = min_days;
            }
            (
                tracker.warmup_bars.max(1),
                tracker.max_depth,
                tracker.node_count,
            )
        };

        gates.push(GateResult {
            gate: "门禁 3 · 防未来函数与预热期校验".into(),
            passed: true,
            detail: format!("全部 offset >= 0，最小预热 K 线数 = {} 根", warmup_bars),
        });
        gates.push(GateResult {
            gate: "门禁 4 · 计算资源与 DoS 防护".into(),
            passed: true,
            detail: format!(
                "AST 深度 {}/{}，节点数 {}/{}，窗口均在 [1, 500] 区间",
                max_depth, MAX_AST_DEPTH, node_count, MAX_AST_NODES
            ),
        });

        let benchmark = pkg
            .benchmark_json
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(serde_json::from_str)
            .transpose()
            .context("benchmark.json 解析失败")?;

        let gate5_detail = if fm.origin == "community" {
            "外部导入 Skill 需先经过本地真实历史数据沙箱试跑复现后才可激活与定时调度".into()
        } else {
            "内置或本地已验证策略，支持确定性运行与调度".into()
        };
        gates.push(GateResult {
            gate: "门禁 5 · 导入隔离与本地试跑复现".into(),
            passed: true,
            detail: gate5_detail,
        });

        Ok(ValidatedSkill {
            frontmatter: parsed_md.frontmatter,
            body: parsed_md.body,
            rule,
            schema,
            resolved_params,
            benchmark,
            summary: ValidationSummary {
                passed: true,
                warmup_bars,
                max_depth,
                node_count,
                gates,
            },
        })
    }
}

struct AstTracker<'a> {
    schema: &'a ParamsSchemaFile,
    resolved_params: &'a BTreeMap<String, f64>,
    max_depth: usize,
    node_count: usize,
    warmup_bars: usize,
}

impl<'a> AstTracker<'a> {
    fn new(schema: &'a ParamsSchemaFile, resolved_params: &'a BTreeMap<String, f64>) -> Self {
        Self {
            schema,
            resolved_params,
            max_depth: 0,
            node_count: 0,
            warmup_bars: 1,
        }
    }

    fn count_node(&mut self, depth: usize) -> Result<()> {
        self.node_count += 1;
        if depth > self.max_depth {
            self.max_depth = depth;
        }
        ensure!(
            depth <= MAX_AST_DEPTH,
            "门禁 4 拦截: AST 嵌套深度 {} 超过最大限制 {}",
            depth,
            MAX_AST_DEPTH
        );
        ensure!(
            self.node_count <= MAX_AST_NODES,
            "门禁 4 拦截: AST 节点数 {} 超过最大限制 {}",
            self.node_count,
            MAX_AST_NODES
        );
        Ok(())
    }

    fn visit_condition(&mut self, cond: &Condition, depth: usize) -> Result<()> {
        self.count_node(depth)?;
        match cond {
            Condition::All { all } => {
                ensure!(!all.is_empty(), "`all` 条件列表不能为空");
                for child in all {
                    self.visit_condition(child, depth + 1)?;
                }
            }
            Condition::Any { any } => {
                ensure!(!any.is_empty(), "`any` 条件列表不能为空");
                for child in any {
                    self.visit_condition(child, depth + 1)?;
                }
            }
            Condition::Not { not } => {
                self.visit_condition(not, depth + 1)?;
            }
            Condition::Between { left, right, .. } => {
                self.visit_expr(left, depth + 1)?;
                self.visit_expr(&right[0], depth + 1)?;
                self.visit_expr(&right[1], depth + 1)?;
            }
            Condition::Compare { op, left, right } => {
                let extra = usize::from(matches!(op, CmpOp::CrossAbove | CmpOp::CrossBelow));
                let saved = self.warmup_bars;
                self.warmup_bars = 1;
                self.visit_expr(left, depth + 1)?;
                self.visit_expr(right, depth + 1)?;
                self.warmup_bars = saved.max(self.warmup_bars + extra);
            }
        }
        Ok(())
    }

    fn visit_expr(&mut self, expr: &Expr, depth: usize) -> Result<()> {
        self.count_node(depth)?;
        match expr {
            Expr::Field { offset, .. } => {
                ensure!(
                    *offset >= 0,
                    "门禁 3 拦截: 检测到未来函数风险，offset ({offset}) 严格禁止为负数"
                );
                let needed = (*offset as usize) + 1;
                self.warmup_bars = self.warmup_bars.max(needed);
            }
            Expr::Indicator {
                indicator,
                window,
                exclude_current,
                offset,
                ..
            } => {
                ensure!(
                    *offset >= 0,
                    "门禁 3 拦截: 检测到未来函数风险，指标 offset ({offset}) 严格禁止为负数"
                );
                let w = match window {
                    IntOrParam::Int(v) => *v,
                    IntOrParam::Param(p) => {
                        let spec = self.schema.params.get(&p.param).with_context(|| {
                            format!("门禁 3 拦截: 引用了未在 schema 中声明的参数 `{}`", p.param)
                        })?;
                        ensure!(
                            spec.param_type == ParamType::Integer,
                            "窗口参数 `{}` 必须为整数类型",
                            p.param
                        );
                        self.resolved_params
                            .get(&p.param)
                            .copied()
                            .unwrap_or(0.0)
                            .round() as i64
                    }
                };
                ensure!(
                    (MIN_WINDOW..=MAX_WINDOW).contains(&w),
                    "门禁 4 拦截: 指标窗口长度 {w} 必须落在 [1, 500] 区间"
                );
                let w_usize = w as usize;
                let off_usize = *offset as usize;
                let extra_diff = match indicator {
                    IndicatorKind::RetN | IndicatorKind::Atr | IndicatorKind::Rsi => 1,
                    _ => 0,
                };
                let needed = off_usize + w_usize + usize::from(*exclude_current) + extra_diff;
                self.warmup_bars = self.warmup_bars.max(needed);
            }
            Expr::Math { args, .. } => {
                self.visit_expr(&args[0], depth + 1)?;
                self.visit_expr(&args[1], depth + 1)?;
            }
            Expr::Param { param } => {
                ensure!(
                    self.schema.params.contains_key(param),
                    "门禁 3 拦截: 引用了未声明的参数 `{param}`"
                );
            }
            Expr::Const { value } => {
                ensure!(value.is_finite(), "门禁 4 拦截: 常量值必须为有限实数");
            }
        }
        Ok(())
    }
}
