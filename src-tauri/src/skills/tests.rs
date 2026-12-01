use super::*;
use rusqlite::Connection;
use serde_json::json;
use std::collections::BTreeMap;
use std::io::{Cursor, Write};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

fn sample_breakout_bars(count: usize, breakout_last: bool) -> Vec<SkillBar> {
    let mut bars = Vec::with_capacity(count);
    for i in 0..count {
        let day = format!("2026-10-{:02}", i + 1);
        let is_last = i + 1 == count;
        let close = if is_last && breakout_last {
            25.0
        } else {
            18.0 + ((i % 5) as f64) * 0.2
        };
        let open = close - 0.3;
        let high = close + 0.4;
        let low = open - 0.3;
        let volume = if is_last && breakout_last {
            260_000.0
        } else {
            100_000.0
        };
        bars.push(SkillBar {
            date: day,
            open,
            high,
            low,
            close,
            volume,
            amount: close * volume,
            turnover_rate: if is_last && breakout_last { 4.8 } else { 2.5 },
            pct_chg: None,
        });
    }
    bars
}

fn builtin_breakout_pkg() -> RawSkillPackage {
    RawSkillPackage {
        skill_md: include_str!("../../skills/af-volume-breakout/SKILL.md").into(),
        rule_dsl_json: include_str!("../../skills/af-volume-breakout/rule.dsl.json").into(),
        params_schema_json: include_str!("../../skills/af-volume-breakout/params.schema.json")
            .into(),
        benchmark_json: None,
        file_entries: vec![],
    }
}

#[test]
fn gate1_rejects_script_files_and_path_traversal() {
    let mut pkg = builtin_breakout_pkg();
    pkg.file_entries = vec![
        ("SKILL.md".into(), pkg.skill_md.len()),
        ("evil.py".into(), 20),
    ];
    let err = SkillValidator::validate(&pkg, None).unwrap_err();
    assert!(err.to_string().contains("门禁 1"));

    // ZIP path traversal & disallowed extension checks
    let cursor = Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(cursor);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zip.start_file("../escape.txt", opts).unwrap();
    zip.write_all(b"hi").unwrap();
    let bad_bytes = zip.finish().unwrap().into_inner();
    let err_zip = import_skill_zip(&bad_bytes).unwrap_err();
    assert!(err_zip.to_string().contains("门禁 1"));
}

#[test]
fn gate2_rejects_write_or_shell_permissions() {
    let mut pkg = builtin_breakout_pkg();
    pkg.skill_md = pkg.skill_md.replace(
        "\"market:instruments\"",
        "\"trade:submit\"\n  - \"ledger:write\"",
    );
    let err = SkillValidator::validate(&pkg, None).unwrap_err();
    assert!(err.to_string().contains("门禁 2"));
}

#[test]
fn gate3_rejects_negative_offset_lookahead_and_undeclared_param() {
    let mut pkg = builtin_breakout_pkg();
    pkg.rule_dsl_json = pkg.rule_dsl_json.replace("\"offset\": 0", "\"offset\": -1");
    let err = SkillValidator::validate(&pkg, None).unwrap_err();
    assert!(err.to_string().contains("未来函数"));

    let mut pkg2 = builtin_breakout_pkg();
    pkg2.rule_dsl_json = pkg2
        .rule_dsl_json
        .replace("\"breakout_window\"", "\"nonexistent_param\"");
    let err2 = SkillValidator::validate(&pkg2, None).unwrap_err();
    assert!(err2.to_string().contains("未"));
}

#[test]
fn gate4_rejects_oversized_window_out_of_range_param_and_excess_depth() {
    let pkg = builtin_breakout_pkg();
    let mut overrides = BTreeMap::new();
    overrides.insert("breakout_window".into(), json!(999));
    let err = SkillValidator::validate(&pkg, Some(&overrides)).unwrap_err();
    assert!(err.to_string().contains("超过上限"));

    // Nest 10 levels deep (`not`) -> must exceed MAX_AST_DEPTH (8)
    let mut nested = json!({
        "op": "gt",
        "left": { "field": "close", "offset": 0 },
        "right": { "const": 10.0 }
    });
    for _ in 0..10 {
        nested = json!({ "not": nested });
    }
    let mut pkg_deep = builtin_breakout_pkg();
    pkg_deep.rule_dsl_json = json!({
        "dsl_version": "1.0",
        "timeframe": "1d",
        "universe_filters": {},
        "entry_rule": nested
    })
    .to_string();
    let err_deep = SkillValidator::validate(&pkg_deep, None).unwrap_err();
    assert!(err_deep.to_string().contains("门禁 4"));
}

#[test]
fn evaluator_handles_warmup_st_limit_up_and_division_by_zero() {
    let pkg = builtin_breakout_pkg();
    let validated = SkillValidator::validate(&pkg, None).unwrap();
    assert_eq!(validated.summary.warmup_bars, 21);

    let full_bars = sample_breakout_bars(25, true);
    let target_date = full_bars.last().unwrap().date.clone();

    let mut short_bars = full_bars[15..].to_vec();
    for b in &mut short_bars {
        // Make sure last bar matches target_date
        let _ = b;
    }

    let mut zero_vol_bars = sample_breakout_bars(25, false);
    zero_vol_bars.last_mut().unwrap().volume = 0.0;

    let mut limit_up_bars = sample_breakout_bars(25, false);
    {
        let n = limit_up_bars.len();
        let prev_close = limit_up_bars[n - 2].close;
        let up = (prev_close * 1.10 * 100.0).round() / 100.0;
        let last = &mut limit_up_bars[n - 1];
        last.open = up;
        last.high = up;
        last.low = up;
        last.close = up;
        last.volume = 300_000.0;
        last.turnover_rate = 5.0;
    }

    let universe = vec![
        IndicatorSeriesInput {
            meta: InstrumentMeta {
                symbol: "600519.SH".into(),
                name: "贵州茅台".into(),
                is_st: false,
                suspended: false,
                listed_days: Some(500),
            },
            bars: full_bars,
        },
        IndicatorSeriesInput {
            meta: InstrumentMeta {
                symbol: "000999.SZ".into(),
                name: "*ST风险样本".into(),
                is_st: true,
                suspended: false,
                listed_days: Some(500),
            },
            bars: sample_breakout_bars(25, true),
        },
        IndicatorSeriesInput {
            meta: InstrumentMeta {
                symbol: "300001.SZ".into(),
                name: "预热不足样本".into(),
                is_st: false,
                suspended: false,
                listed_days: Some(500),
            },
            bars: short_bars,
        },
        IndicatorSeriesInput {
            meta: InstrumentMeta {
                symbol: "600001.SH".into(),
                name: "一字涨停样本".into(),
                is_st: false,
                suspended: false,
                listed_days: Some(500),
            },
            bars: limit_up_bars,
        },
    ];

    let res = evaluate_dsl_on_day(&validated, &universe, &target_date);
    assert_eq!(res.hits.len(), 1);
    assert_eq!(res.hits[0].symbol, "600519.SH");
    assert!(res.hits[0].evidence.contains_key("vol_ratio_5d"));
    assert_eq!(res.skipped.len(), 3);
}

#[test]
fn gate5_zip_import_requires_local_trial_before_scheduling() {
    let wb = Connection::open_in_memory().unwrap();
    let mkt = Connection::open_in_memory().unwrap();
    crate::storage::WorkbenchDb::init_schema(&wb).unwrap();
    crate::storage::MarketDb::init_schema(&mkt).unwrap();
    crate::storage::seed_offline_market_data(&mkt).unwrap();

    let svc = SkillService::new(&wb);
    svc.seed_builtins().unwrap();

    // Export built-in and re-import as community zip
    let (_, bytes) = svc.export_zip_bytes("af/volume-breakout").unwrap();
    // Rewrite ID in zip to simulate third-party community import
    let mut pkg = import_skill_zip(&bytes).unwrap();
    pkg.skill_md = pkg
        .skill_md
        .replace("af/volume-breakout", "community/ext-breakout");
    let ext_bytes = export_skill_zip("ext-breakout", &pkg).unwrap();

    let imported = svc.import_zip_bytes(&ext_bytes).unwrap();
    assert_eq!(imported.record.status, "unverified");

    // Scheduling must fail while `unverified`
    let sched_err = svc
        .save_schedule("community/ext-breakout", true, "16:30")
        .unwrap_err();
    assert!(sched_err.to_string().contains("门禁 5"));

    // Run local trial -> transitions to `installed`, then scheduling succeeds
    let trial = svc
        .trial_and_install(&mkt, "community/ext-breakout", None, None)
        .unwrap();
    assert_eq!(trial.new_status, "installed");

    let sched = svc
        .save_schedule("community/ext-breakout", true, "16:30")
        .unwrap();
    assert!(sched.enabled);
}

#[test]
fn builtin_market_discipline_skills_validate_eval_and_recall_in_memory_rules() {
    let tmp = tempfile::tempdir().unwrap();
    let (wb, mkt) = crate::storage::init_databases(tmp.path()).unwrap();
    crate::storage::seed_offline_market_data(&mkt.conn).unwrap();

    let svc = SkillService::new(&wb.conn);
    svc.seed_builtins().unwrap();
    let list = svc.list_skills().unwrap();
    let disciplines: Vec<_> = list
        .iter()
        .filter(|s| s.category == "risk_discipline")
        .collect();
    assert_eq!(disciplines.len(), 4);

    for d in &disciplines {
        assert_eq!(d.status, "installed");
        let eval = svc.run_skill(&mkt.conn, &d.id, None, None, None).unwrap();
        assert!(eval.evaluated_count > 0);
    }

    let tools = crate::ai::tools::ToolRegistry::new(&wb.conn, &mkt.conn, tmp.path());
    let rules_res = tools
        .call_tool("memory.query_rules", &serde_json::json!({}))
        .unwrap();
    let arr = rules_res.data.as_array().unwrap();
    assert!(
        arr.iter()
            .any(|v| v["rule_code"] == "af/discipline-ma20-trend" && v["source"] == "skill")
    );
}
