use super::archive::{export_skill_zip, import_skill_zip};
use super::ast::{RawSkillPackage, parse_skill_md};
use super::evaluator::{
    EvalResult, IndicatorSeriesInput, InstrumentMeta, SkillBar, evaluate_dsl_on_day,
};
use super::validator::{SkillValidator, ValidatedSkill, ValidationSummary};
use anyhow::{Context, Result, ensure};
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

struct BuiltinSpec {
    skill_md: &'static str,
    rule_dsl: &'static str,
    params_schema: &'static str,
}

const BUILTIN_SPECS: &[BuiltinSpec] = &[
    BuiltinSpec {
        skill_md: include_str!("../../skills/af-volume-breakout/SKILL.md"),
        rule_dsl: include_str!("../../skills/af-volume-breakout/rule.dsl.json"),
        params_schema: include_str!("../../skills/af-volume-breakout/params.schema.json"),
    },
    BuiltinSpec {
        skill_md: include_str!("../../skills/af-quiet-pullback/SKILL.md"),
        rule_dsl: include_str!("../../skills/af-quiet-pullback/rule.dsl.json"),
        params_schema: include_str!("../../skills/af-quiet-pullback/params.schema.json"),
    },
    BuiltinSpec {
        skill_md: include_str!("../../skills/af-ma-bullish-start/SKILL.md"),
        rule_dsl: include_str!("../../skills/af-ma-bullish-start/rule.dsl.json"),
        params_schema: include_str!("../../skills/af-ma-bullish-start/params.schema.json"),
    },
    BuiltinSpec {
        skill_md: include_str!("../../skills/af-high-retest/SKILL.md"),
        rule_dsl: include_str!("../../skills/af-high-retest/rule.dsl.json"),
        params_schema: include_str!("../../skills/af-high-retest/params.schema.json"),
    },
    BuiltinSpec {
        skill_md: include_str!("../../skills/af-first-yin-rebound/SKILL.md"),
        rule_dsl: include_str!("../../skills/af-first-yin-rebound/rule.dsl.json"),
        params_schema: include_str!("../../skills/af-first-yin-rebound/params.schema.json"),
    },
    BuiltinSpec {
        skill_md: include_str!("../../skills/af-earnings-surprise/SKILL.md"),
        rule_dsl: include_str!("../../skills/af-earnings-surprise/rule.dsl.json"),
        params_schema: include_str!("../../skills/af-earnings-surprise/params.schema.json"),
    },
    BuiltinSpec {
        skill_md: include_str!("../../skills/af-announcement-resonance/SKILL.md"),
        rule_dsl: include_str!("../../skills/af-announcement-resonance/rule.dsl.json"),
        params_schema: include_str!("../../skills/af-announcement-resonance/params.schema.json"),
    },
    BuiltinSpec {
        skill_md: include_str!("../../skills/af-ab-compare/SKILL.md"),
        rule_dsl: include_str!("../../skills/af-ab-compare/rule.dsl.json"),
        params_schema: include_str!("../../skills/af-ab-compare/params.schema.json"),
    },
    BuiltinSpec {
        skill_md: include_str!("../../skills/af-post-attribution/SKILL.md"),
        rule_dsl: include_str!("../../skills/af-post-attribution/rule.dsl.json"),
        params_schema: include_str!("../../skills/af-post-attribution/params.schema.json"),
    },
    BuiltinSpec {
        skill_md: include_str!("../../skills/af-discipline-ma20-trend/SKILL.md"),
        rule_dsl: include_str!("../../skills/af-discipline-ma20-trend/rule.dsl.json"),
        params_schema: include_str!("../../skills/af-discipline-ma20-trend/params.schema.json"),
    },
    BuiltinSpec {
        skill_md: include_str!("../../skills/af-discipline-chase-guard/SKILL.md"),
        rule_dsl: include_str!("../../skills/af-discipline-chase-guard/rule.dsl.json"),
        params_schema: include_str!("../../skills/af-discipline-chase-guard/params.schema.json"),
    },
    BuiltinSpec {
        skill_md: include_str!("../../skills/af-discipline-stop-loss-audit/SKILL.md"),
        rule_dsl: include_str!("../../skills/af-discipline-stop-loss-audit/rule.dsl.json"),
        params_schema: include_str!(
            "../../skills/af-discipline-stop-loss-audit/params.schema.json"
        ),
    },
    BuiltinSpec {
        skill_md: include_str!("../../skills/af-discipline-volume-confirm/SKILL.md"),
        rule_dsl: include_str!("../../skills/af-discipline-volume-confirm/rule.dsl.json"),
        params_schema: include_str!("../../skills/af-discipline-volume-confirm/params.schema.json"),
    },
    BuiltinSpec {
        skill_md: include_str!("../../skills/af-redline-balanced/SKILL.md"),
        rule_dsl: include_str!("../../skills/af-redline-balanced/rule.dsl.json"),
        params_schema: include_str!("../../skills/af-redline-balanced/params.schema.json"),
    },
    BuiltinSpec {
        skill_md: include_str!("../../skills/af-redline-conservative/SKILL.md"),
        rule_dsl: include_str!("../../skills/af-redline-conservative/rule.dsl.json"),
        params_schema: include_str!("../../skills/af-redline-conservative/params.schema.json"),
    },
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillScheduleRecord {
    pub id: i64,
    pub skill_id: String,
    pub enabled: bool,
    pub run_time: String,
    pub last_run_at: Option<String>,
    pub last_hit_count: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillRecord {
    pub id: String,
    pub name: String,
    pub version: String,
    pub category: String,
    pub origin: String,
    pub status: String, // "installed" | "unverified"
    pub markets: Vec<String>,
    pub offline_capable: bool,
    pub permissions: Vec<String>,
    pub default_schedule: Option<String>,
    pub summary_text: String,
    pub warmup_bars: usize,
    pub schedule: Option<SkillScheduleRecord>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillDetail {
    pub record: SkillRecord,
    pub skill_md: String,
    pub body_md: String,
    pub rule_dsl: Value,
    pub params_schema: Value,
    pub benchmark: Option<Value>,
    pub validation: ValidationSummary,
    pub versions: Vec<SkillVersionInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillVersionInfo {
    pub version: String,
    pub created_at: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrialInstallResult {
    pub skill_id: String,
    pub previous_status: String,
    pub new_status: String,
    pub eval: EvalResult,
}

pub struct SkillService<'a> {
    wb_conn: &'a Connection,
}

impl<'a> SkillService<'a> {
    pub fn new(wb_conn: &'a Connection) -> Self {
        Self { wb_conn }
    }

    pub fn seed_builtins(&self) -> Result<()> {
        for spec in BUILTIN_SPECS {
            let pkg = RawSkillPackage {
                skill_md: spec.skill_md.to_string(),
                rule_dsl_json: spec.rule_dsl.to_string(),
                params_schema_json: spec.params_schema.to_string(),
                benchmark_json: None,
                file_entries: vec![
                    ("SKILL.md".into(), spec.skill_md.len()),
                    ("rule.dsl.json".into(), spec.rule_dsl.len()),
                    ("params.schema.json".into(), spec.params_schema.len()),
                ],
            };
            let validated = SkillValidator::validate(&pkg, None)?;
            self.upsert_package(&pkg, &validated, "installed", "官方内置初始版本")?;
        }
        Ok(())
    }

    fn upsert_package(
        &self,
        pkg: &RawSkillPackage,
        validated: &ValidatedSkill,
        status: &str,
        note: &str,
    ) -> Result<()> {
        let fm = &validated.frontmatter;
        let now = Utc::now().to_rfc3339();
        let summary_text = validated
            .body
            .lines()
            .find(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
            .unwrap_or(&fm.name)
            .trim()
            .to_string();
        let markets_json = serde_json::to_string(&fm.markets)?;
        let perms_json = serde_json::to_string(&fm.permissions)?;

        let existing_version: Option<String> = self
            .wb_conn
            .query_row(
                "SELECT active_version FROM skills WHERE id = ?1",
                params![fm.id],
                |r| r.get(0),
            )
            .optional()?;

        if existing_version.as_deref() == Some(fm.version.as_str()) {
            return Ok(());
        }

        self.wb_conn.execute(
            "INSERT INTO skills (
                id, name, active_version, category, origin, status,
                markets_json, offline_capable, permissions_json, default_schedule,
                summary_text, warmup_bars, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                active_version = excluded.active_version,
                category = excluded.category,
                status = excluded.status,
                markets_json = excluded.markets_json,
                offline_capable = excluded.offline_capable,
                permissions_json = excluded.permissions_json,
                default_schedule = excluded.default_schedule,
                summary_text = excluded.summary_text,
                warmup_bars = excluded.warmup_bars,
                updated_at = excluded.updated_at",
            params![
                fm.id,
                fm.name,
                fm.version,
                fm.category,
                fm.origin,
                status,
                markets_json,
                i64::from(fm.offline_capable),
                perms_json,
                fm.default_schedule,
                summary_text,
                validated.summary.warmup_bars as i64,
                now
            ],
        )?;

        self.wb_conn.execute(
            "INSERT OR REPLACE INTO skill_versions (
                skill_id, version, skill_md, rule_dsl_json, params_schema_json,
                benchmark_json, validation_json, note, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                fm.id,
                fm.version,
                pkg.skill_md,
                pkg.rule_dsl_json,
                pkg.params_schema_json,
                pkg.benchmark_json,
                serde_json::to_string(&validated.summary)?,
                note,
                now
            ],
        )?;
        Ok(())
    }

    pub fn list_skills(&self) -> Result<Vec<SkillRecord>> {
        let schedules = self.load_schedules_map()?;
        let mut stmt = self.wb_conn.prepare(
            "SELECT id, name, active_version, category, origin, status,
                    markets_json, offline_capable, permissions_json, default_schedule,
                    summary_text, warmup_bars, updated_at
             FROM skills
             ORDER BY CASE origin WHEN 'builtin' THEN 0 WHEN 'user' THEN 1 ELSE 2 END, updated_at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            let id: String = r.get(0)?;
            let markets_raw: String = r.get(6)?;
            let perms_raw: String = r.get(8)?;
            Ok(SkillRecord {
                id: id.clone(),
                name: r.get(1)?,
                version: r.get(2)?,
                category: r.get(3)?,
                origin: r.get(4)?,
                status: r.get(5)?,
                markets: serde_json::from_str(&markets_raw).unwrap_or_default(),
                offline_capable: r.get::<_, i64>(7)? != 0,
                permissions: serde_json::from_str(&perms_raw).unwrap_or_default(),
                default_schedule: r.get(9)?,
                summary_text: r.get(10)?,
                warmup_bars: r.get::<_, i64>(11)? as usize,
                schedule: schedules.get(&id).cloned(),
                updated_at: r.get(12)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    fn load_schedules_map(&self) -> Result<BTreeMap<String, SkillScheduleRecord>> {
        let mut map = BTreeMap::new();
        let mut stmt = self.wb_conn.prepare(
            "SELECT id, skill_id, enabled, run_time, last_run_at, last_hit_count FROM skill_schedules",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(SkillScheduleRecord {
                id: r.get(0)?,
                skill_id: r.get(1)?,
                enabled: r.get::<_, i64>(2)? != 0,
                run_time: r.get(3)?,
                last_run_at: r.get(4)?,
                last_hit_count: r.get::<_, Option<i64>>(5)?.map(|n| n as usize),
            })
        })?;
        for row in rows {
            let rec = row?;
            map.insert(rec.skill_id.clone(), rec);
        }
        Ok(map)
    }

    fn load_raw_package(
        &self,
        skill_id: &str,
    ) -> Result<(SkillRecord, RawSkillPackage, ValidationSummary)> {
        let records = self.list_skills()?;
        let record = records
            .into_iter()
            .find(|s| s.id == skill_id)
            .with_context(|| format!("未找到 Skill `{skill_id}`"))?;
        let (skill_md, rule_dsl_json, params_schema_json, benchmark_json, validation_raw): (
            String,
            String,
            String,
            Option<String>,
            String,
        ) = self.wb_conn.query_row(
            "SELECT skill_md, rule_dsl_json, params_schema_json, benchmark_json, validation_json
             FROM skill_versions WHERE skill_id = ?1 AND version = ?2",
            params![skill_id, record.version],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
        let validation: ValidationSummary = serde_json::from_str(&validation_raw)?;
        let pkg = RawSkillPackage {
            file_entries: vec![
                ("SKILL.md".into(), skill_md.len()),
                ("rule.dsl.json".into(), rule_dsl_json.len()),
                ("params.schema.json".into(), params_schema_json.len()),
            ],
            skill_md,
            rule_dsl_json,
            params_schema_json,
            benchmark_json,
        };
        Ok((record, pkg, validation))
    }

    pub fn load_param_overrides_map(&self) -> Result<BTreeMap<String, BTreeMap<String, Value>>> {
        let raw: Option<String> = self
            .wb_conn
            .query_row(
                "SELECT value_json FROM app_settings WHERE key = 'skill_param_overrides'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        Ok(raw
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default())
    }

    pub fn save_skill_params(
        &self,
        skill_id: &str,
        overrides: &BTreeMap<String, Value>,
    ) -> Result<SkillDetail> {
        let (_, pkg, _) = self.load_raw_package(skill_id)?;
        let _ = SkillValidator::validate(&pkg, Some(overrides))?;
        let mut all_map = self.load_param_overrides_map()?;
        all_map.insert(skill_id.to_string(), overrides.clone());
        let now = Utc::now().to_rfc3339();
        self.wb_conn.execute(
            "INSERT INTO app_settings (key, value_json, updated_at)
             VALUES ('skill_param_overrides', ?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
            params![serde_json::to_string(&all_map)?, now],
        )?;
        self.get_skill(skill_id)
    }

    pub fn get_skill(&self, skill_id: &str) -> Result<SkillDetail> {
        let (record, pkg, validation) = self.load_raw_package(skill_id)?;
        let parsed = parse_skill_md(&pkg.skill_md)?;
        let mut stmt = self.wb_conn.prepare(
            "SELECT version, created_at, note FROM skill_versions WHERE skill_id = ?1 ORDER BY created_at DESC",
        )?;
        let versions = stmt
            .query_map(params![skill_id], |r| {
                Ok(SkillVersionInfo {
                    version: r.get(0)?,
                    created_at: r.get(1)?,
                    note: r.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut params_schema: Value = serde_json::from_str(&pkg.params_schema_json)?;
        if let Ok(all_ov) = self.load_param_overrides_map()
            && let Some(ov_map) = all_ov.get(skill_id)
            && let Some(params_obj) = params_schema
                .get_mut("params")
                .and_then(Value::as_object_mut)
        {
            for (k, v) in ov_map {
                if let Some(spec_obj) = params_obj.get_mut(k).and_then(Value::as_object_mut) {
                    spec_obj.insert("default".to_string(), v.clone());
                }
            }
        }
        Ok(SkillDetail {
            record,
            skill_md: pkg.skill_md,
            body_md: parsed.body,
            rule_dsl: serde_json::from_str(&pkg.rule_dsl_json)?,
            params_schema,
            benchmark: pkg
                .benchmark_json
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok()),
            validation,
            versions,
        })
    }

    pub fn get_validated_skill(
        &self,
        skill_id: &str,
        param_overrides: Option<&BTreeMap<String, Value>>,
    ) -> Result<(SkillRecord, ValidatedSkill)> {
        let (record, pkg, _) = self.load_raw_package(skill_id)?;
        let stored_overrides = if param_overrides.is_none() {
            self.load_param_overrides_map()
                .ok()
                .and_then(|mut m| m.remove(skill_id))
        } else {
            None
        };
        let effective = param_overrides.or(stored_overrides.as_ref());
        let validated = SkillValidator::validate(&pkg, effective)?;
        Ok((record, validated))
    }

    pub fn crystallize_skill(
        &self,
        slug: &str,
        name: &str,
        category: &str,
        logic_md: &str,
        rule_dsl_json: &str,
        params_schema_json: &str,
        benchmark_json: Option<&str>,
    ) -> Result<SkillDetail> {
        let clean_slug: String = slug
            .trim()
            .trim_start_matches("user/")
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        let clean_slug = clean_slug.trim_matches('-').to_string();
        ensure!(!clean_slug.is_empty(), "Skill 标识不能为空");
        let full_id = format!("user/{clean_slug}");

        // Bump patch version automatically if skill already exists
        let existing_ver: Option<String> = self
            .wb_conn
            .query_row(
                "SELECT active_version FROM skills WHERE id = ?1",
                params![full_id],
                |r| r.get(0),
            )
            .optional()?;
        let next_version = match existing_ver {
            Some(v) => bump_patch_version(&v),
            None => "1.0.0".to_string(),
        };

        let skill_md = format!(
            "---\nid: \"{full_id}\"\nname: \"{name}\"\nversion: \"{next_version}\"\ncategory: \"{category}\"\norigin: \"user\"\nmarkets: [\"CN_A\"]\noffline_capable: true\npermissions:\n  - \"market:bars_1d\"\n  - \"market:instruments\"\ndefault_schedule: \"16:30\"\n---\n\n# {name}\n\n## 核心逻辑\n{logic_md}\n"
        );

        let pkg = RawSkillPackage {
            file_entries: vec![
                ("SKILL.md".into(), skill_md.len()),
                ("rule.dsl.json".into(), rule_dsl_json.len()),
                ("params.schema.json".into(), params_schema_json.len()),
            ],
            skill_md,
            rule_dsl_json: rule_dsl_json.to_string(),
            params_schema_json: params_schema_json.to_string(),
            benchmark_json: benchmark_json.map(ToString::to_string),
        };
        let validated = SkillValidator::validate(&pkg, None)?;
        self.upsert_package(&pkg, &validated, "installed", "由选股 Harness 探索沉淀")?;
        self.get_skill(&full_id)
    }

    pub fn fork_skill(
        &self,
        source_id: &str,
        new_slug: &str,
        new_name: &str,
        param_overrides: Option<&BTreeMap<String, Value>>,
    ) -> Result<SkillDetail> {
        let (_, pkg, _) = self.load_raw_package(source_id)?;
        let validated = SkillValidator::validate(&pkg, param_overrides)?;
        let mut schema_val: Value = serde_json::from_str(&pkg.params_schema_json)?;
        if let Some(overrides) = param_overrides
            && let Some(params_obj) = schema_val["params"].as_object_mut()
        {
            for (k, v) in overrides {
                if let Some(spec) = params_obj.get_mut(k) {
                    spec["default"] = v.clone();
                }
            }
        }
        let body = format!(
            "{}\n\n> Fork 自 `{}` ({})",
            validated.body, source_id, validated.frontmatter.version
        );
        self.crystallize_skill(
            new_slug,
            new_name,
            &validated.frontmatter.category,
            &body,
            &pkg.rule_dsl_json,
            &serde_json::to_string_pretty(&schema_val)?,
            pkg.benchmark_json.as_deref(),
        )
    }

    pub fn import_zip_bytes(&self, zip_bytes: &[u8]) -> Result<SkillDetail> {
        let mut pkg = import_skill_zip(zip_bytes)?;
        let validated = SkillValidator::validate(&pkg, None)?;
        let id = validated.frontmatter.id.clone();
        // Force external imports into `community` / `unverified` until local trial succeeds (Gate 5)
        if validated.frontmatter.origin != "community" {
            let parsed = parse_skill_md(&pkg.skill_md)?;
            let mut fm = parsed.frontmatter;
            fm.origin = "community".into();
            let new_yaml = serde_yaml::to_string(&fm)?;
            pkg.skill_md = format!("---\n{}---\n\n{}\n", new_yaml, parsed.body);
        }
        let revalidated = SkillValidator::validate(&pkg, None)?;
        self.upsert_package(
            &pkg,
            &revalidated,
            "unverified",
            "外部导入待试跑验证（门禁 5 隔离中）",
        )?;
        self.get_skill(&id)
    }

    pub fn export_zip_bytes(&self, skill_id: &str) -> Result<(String, Vec<u8>)> {
        let (rec, pkg, _) = self.load_raw_package(skill_id)?;
        let bytes = export_skill_zip(&rec.id, &pkg)?;
        let slug = rec.id.split('/').next_back().unwrap_or("skill");
        Ok((format!("{slug}-{}.skill", rec.version), bytes))
    }

    pub fn save_schedule(
        &self,
        skill_id: &str,
        enabled: bool,
        run_time: &str,
    ) -> Result<SkillScheduleRecord> {
        let (rec, _, _) = self.load_raw_package(skill_id)?;
        ensure!(
            rec.status != "unverified",
            "门禁 5 拦截: 外部导入的 Skill `{skill_id}` 尚未在本地历史数据中试跑复现，禁止绑定定时调度"
        );
        let parts: Vec<&str> = run_time.trim().split(':').collect();
        ensure!(parts.len() == 2, "调度时间格式需为 HH:MM");
        let h: u32 = parts[0].parse().context("无效小时")?;
        let m: u32 = parts[1].parse().context("无效分钟")?;
        ensure!(h < 24 && m < 60, "调度时间须为有效 24 小时制");

        self.wb_conn.execute(
            "INSERT INTO skill_schedules (skill_id, enabled, run_time)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(skill_id) DO UPDATE SET
               enabled = excluded.enabled,
               run_time = excluded.run_time",
            params![skill_id, i64::from(enabled), format!("{h:02}:{m:02}")],
        )?;
        self.load_schedules_map()?
            .remove(skill_id)
            .context("读取调度状态失败")
    }

    pub fn run_skill(
        &self,
        market_conn: &Connection,
        skill_id: &str,
        param_overrides: Option<&BTreeMap<String, Value>>,
        target_date: Option<&str>,
        symbols: Option<&[String]>,
    ) -> Result<EvalResult> {
        let (_, validated) = self.get_validated_skill(skill_id, param_overrides)?;
        if let Some(syms) = symbols {
            crate::storage::hydrate_bars_from_tencent(
                market_conn,
                syms,
                validated.summary.warmup_bars.max(90),
            );
        } else {
            crate::storage::hydrate_active_pool(
                self.wb_conn,
                market_conn,
                validated.summary.warmup_bars.max(90),
            );
        }
        let (universe, latest_date) = load_market_universe(market_conn, symbols)?;
        let resolved_date = target_date
            .filter(|d| !d.trim().is_empty())
            .map(ToString::to_string)
            .unwrap_or(latest_date);
        ensure!(
            !resolved_date.is_empty(),
            "当前市场缓存中无可用历史日线日期"
        );
        let result = evaluate_dsl_on_day(&validated, &universe, &resolved_date);

        let _ = self.wb_conn.execute(
            "UPDATE skill_schedules SET last_run_at = ?1, last_hit_count = ?2 WHERE skill_id = ?3",
            params![Utc::now().to_rfc3339(), result.hits.len() as i64, skill_id],
        );
        Ok(result)
    }

    pub fn trial_and_install(
        &self,
        market_conn: &Connection,
        skill_id: &str,
        param_overrides: Option<&BTreeMap<String, Value>>,
        target_date: Option<&str>,
    ) -> Result<TrialInstallResult> {
        let (rec, _) = self.get_validated_skill(skill_id, param_overrides)?;
        let previous_status = rec.status.clone();
        let eval = self.run_skill(market_conn, skill_id, param_overrides, target_date, None)?;
        ensure!(
            eval.evaluated_count > 0,
            "试跑未能评估任何有效标的（全部被预热期或过滤条件跳过），暂不能认证启用"
        );
        self.wb_conn.execute(
            "UPDATE skills SET status = 'installed', updated_at = ?1 WHERE id = ?2",
            params![Utc::now().to_rfc3339(), skill_id],
        )?;
        let bench = json!({
            "trial_date": eval.target_date,
            "evaluated": eval.evaluated_count,
            "hits": eval.hits.len(),
            "top_symbols": eval.hits.iter().take(5).map(|h| h.symbol.clone()).collect::<Vec<_>>(),
            "verified_at": Utc::now().to_rfc3339()
        });
        let _ = self.wb_conn.execute(
            "UPDATE skill_versions SET benchmark_json = ?1 WHERE skill_id = ?2 AND version = ?3",
            params![bench.to_string(), skill_id, rec.version],
        );
        Ok(TrialInstallResult {
            skill_id: skill_id.to_string(),
            previous_status,
            new_status: "installed".into(),
            eval,
        })
    }
}

fn bump_patch_version(ver: &str) -> String {
    let mut parts: Vec<u64> = ver.split('.').filter_map(|p| p.parse().ok()).collect();
    if parts.len() == 3 {
        parts[2] += 1;
        format!("{}.{}.{}", parts[0], parts[1], parts[2])
    } else {
        "1.0.1".to_string()
    }
}

pub fn load_market_universe(
    market_conn: &Connection,
    filter_symbols: Option<&[String]>,
) -> Result<(Vec<InstrumentMetaAndBars>, String)> {
    load_universe_inner(market_conn, filter_symbols)
}

type InstrumentMetaAndBars = IndicatorSeriesInput;

fn load_universe_inner(
    market_conn: &Connection,
    filter_symbols: Option<&[String]>,
) -> Result<(Vec<IndicatorSeriesInput>, String)> {
    let mut meta_map: BTreeMap<String, InstrumentMeta> = BTreeMap::new();
    if let Ok(mut stmt) = market_conn
        .prepare("SELECT symbol, name, is_st, list_date FROM instruments ORDER BY symbol ASC")
    {
        let rows = stmt.query_map([], |r| {
            let symbol: String = r.get(0)?;
            let name: String = r.get(1)?;
            let is_st: i64 = r.get(2)?;
            Ok(InstrumentMeta {
                symbol,
                name,
                is_st: is_st != 0,
                suspended: false,
                listed_days: Some(365),
            })
        })?;
        for row in rows.flatten() {
            meta_map.insert(row.symbol.clone(), row);
        }
    }

    let mut bars_by_sym: BTreeMap<String, Vec<SkillBar>> = BTreeMap::new();
    let mut latest_date = String::new();
    let mut stmt = market_conn.prepare(
        "SELECT symbol, day, open, high, low, close, volume, turnover
         FROM bars_1d ORDER BY symbol ASC, day ASC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            SkillBar {
                date: r.get(1)?,
                open: r.get(2)?,
                high: r.get(3)?,
                low: r.get(4)?,
                close: r.get(5)?,
                volume: r.get(6)?,
                amount: 0.0,
                turnover_rate: r.get::<_, f64>(7).unwrap_or(0.0),
                pct_chg: None,
            },
        ))
    })?;
    for row in rows {
        let (sym, bar) = row?;
        if let Some(allowed) = filter_symbols
            && !allowed.is_empty()
            && !allowed.iter().any(|s| s == &sym)
        {
            continue;
        }
        bars_by_sym.entry(sym).or_default().push(bar);
    }

    // When scanning local DB without an explicit symbol list, exclude 1-2 day snapshot-only entries
    // (and synthetic fallback codes when real multi-day series exist) so Skills evaluate real K-line history cleanly.
    if filter_symbols.is_none_or(<[String]>::is_empty) {
        let has_real_multiday = bars_by_sym
            .iter()
            .any(|(sym, v)| v.len() >= 10 && !matches!(sym.as_str(), "600001.SH" | "830001.BJ"));
        if has_real_multiday {
            bars_by_sym
                .retain(|sym, v| v.len() > 2 && !matches!(sym.as_str(), "600001.SH" | "830001.BJ"));
        } else if bars_by_sym.values().any(|v| v.len() >= 10) {
            bars_by_sym.retain(|_, v| v.len() > 2);
        }
    }

    for bars in bars_by_sym.values() {
        if let Some(last) = bars.last()
            && last.date > latest_date
        {
            latest_date = last.date.clone();
        }
    }

    let mut universe = Vec::with_capacity(bars_by_sym.len());
    for (symbol, bars) in bars_by_sym {
        let meta = meta_map.remove(&symbol).unwrap_or_else(|| InstrumentMeta {
            symbol: symbol.clone(),
            name: symbol.clone(),
            is_st: false,
            suspended: false,
            listed_days: Some(365),
        });
        universe.push(IndicatorSeriesInput { meta, bars });
    }
    Ok((universe, latest_date))
}
