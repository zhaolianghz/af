use crate::{model::*, store::Store};
use chrono::{DateTime, Utc};
use std::{fs, os::unix::fs::PermissionsExt, path::Path};
use tempfile::tempdir;

mod mcp;
mod workbench_tests;

// Implements the same stdin/stdout contract as a user-installed source.
// The fixture deliberately excludes the National Day holiday.
const ADAPTER: &str = r#"#!/usr/bin/env python3
import datetime as dt, json, pathlib, sys
p = pathlib.Path(__file__).parent
r = json.load(sys.stdin)
with (p / 'calls').open('a') as f: f.write(json.dumps(r)+'\n')
def days(start, end):
    day = dt.date.fromisoformat(start)
    while day.isoformat() <= end:
        if day.weekday() < 5 and not ('2026-10-01' <= day.isoformat() <= '2026-10-07'): yield day.isoformat()
        day += dt.timedelta(days=1)
if r['op'] == 'calendar':
    print(json.dumps({'as_of': r['as_of'], 'days': list(days('2026-08-01', r['as_of']))}))
else:
    bars = []
    for day in days(r['start'], r['end']):
        for sym in r['symbols']:
            if (p/'missing').exists() and day == r['end'] and sym == r['symbols'][-1]: continue
            hit = day == '2026-11-20' and sym == '600519.SH'
            bars.append(dict(date=day,symbol=sym,close=13 if hit else 9,high=14 if hit else 10,volume=200 if hit else 100))
    print(json.dumps({'through':r['end'], 'adjust':r['adjust'], 'bars':bars}))
"#;
fn setup(dir: &Path) -> Store {
    let script = dir.join("fixture adapter");
    fs::write(&script, ADAPTER).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    let s = Store::open(dir).unwrap();
    s.save(
        Config {
            kind: Kind::Cli,
            address: script.to_str().unwrap().into(),
            ..Config::default()
        },
        "",
    )
    .unwrap();
    s
}
fn at(value: &str) -> DateTime<Utc> {
    value.parse().unwrap()
}

#[test]
fn saturday_recovery_is_atomic_and_reproducible() {
    let d = tempdir().unwrap();
    let mut s = setup(d.path());
    let now = at("2026-11-21T03:00:00Z");
    fs::write(d.path().join("missing"), "").unwrap();
    assert!(s.tick(now).unwrap_err().to_string().contains("2026-11-20"));
    assert_eq!(s.view().unwrap()["runs"].as_array().unwrap().len(), 0);
    fs::remove_file(d.path().join("missing")).unwrap();
    s.tick(now).unwrap();
    drop(s);
    let mut reopened = Store::open(d.path()).unwrap();
    let calls = fs::read_to_string(d.path().join("calls")).unwrap();
    reopened.tick(now).unwrap();
    assert_eq!(fs::read_to_string(d.path().join("calls")).unwrap(), calls);
    let view = reopened.view().unwrap();
    let rows = view["runs"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    let run = &rows[0];
    assert_eq!(run["day"], "2026-11-20");
    assert_eq!(run["picks"].as_array().unwrap().len(), 1);
    let harness_id = run["harness_run"].as_i64().unwrap();
    let task = crate::lab::call(
        d.path(),
        &serde_json::json!({"op":"engine.get","id":harness_id}),
    )
    .unwrap();
    assert_eq!(task["origin"], "online");
    assert_eq!(task["status"], "success");
    let artifact = crate::lab::call(
        d.path(),
        &serde_json::json!({"op":"engine.artifact","id":harness_id,"node":"replay"}),
    )
    .unwrap();
    assert_eq!(artifact["days"][0]["hits"], 1);
    let review_id = run["id"].as_i64().unwrap();
    let snapshot = reopened.review(review_id).unwrap();
    assert_eq!(snapshot["metrics"].as_array().unwrap().len(), 2);
    assert_eq!(
        snapshot["prices"]["600519.SH"].as_array().unwrap().len(),
        21
    );
    assert_eq!(snapshot["days"][20], "2026-11-20");
    // A crash between finishing the Harness task and committing the online report
    // must not create a second successful task on the next tick.
    let db = rusqlite::Connection::open(d.path().join("screening.sqlite")).unwrap();
    db.execute("DELETE FROM reviews WHERE run_id=?", [review_id])
        .unwrap();
    db.execute("DELETE FROM runs WHERE id=?", [review_id])
        .unwrap();
    reopened.tick(now).unwrap();
    assert_eq!(
        reopened.view().unwrap()["runs"][0]["harness_run"],
        harness_id
    );
    let p = &run["picks"][0];
    assert_eq!(p["symbol"], "600519.SH");
    assert_eq!(p["previous_high"], 10.0);
    assert_eq!(p["close"], 13.0);
    assert_eq!(p["volume"], 200.0);
    assert_eq!(p["average_volume"], 100.0);
    reopened.tick(at("2026-11-23T09:00:00Z")).unwrap();
    let calls = fs::read_to_string(d.path().join("calls")).unwrap();
    let last: serde_json::Value = serde_json::from_str(calls.lines().last().unwrap()).unwrap();
    assert_eq!(reopened.review(review_id).unwrap(), snapshot);
    assert_eq!(last["start"], "2026-11-23");
    assert_eq!(last["end"], "2026-11-23");
    assert_eq!(
        reopened.view().unwrap()["runs"][0]["picks"],
        serde_json::json!([])
    );
}
#[test]
fn cutoff_and_exchange_holiday_use_the_calendar() {
    let d = tempdir().unwrap();
    let mut s = setup(d.path());
    s.tick(at("2026-11-20T08:29:59Z")).unwrap();
    assert_eq!(s.view().unwrap()["runs"][0]["day"], "2026-11-19");
    s.tick(at("2026-11-20T08:30:00Z")).unwrap();
    assert_eq!(s.view().unwrap()["runs"][0]["day"], "2026-11-20");
    let d = tempdir().unwrap();
    let mut s = setup(d.path());
    s.tick(at("2026-10-03T02:00:00Z")).unwrap();
    assert_eq!(s.view().unwrap()["runs"][0]["day"], "2026-09-30");
}
#[test]
fn independent_workers_cannot_overlap() {
    let d = tempdir().unwrap();
    let mut s = setup(d.path());
    let lock = std::fs::File::options()
        .write(true)
        .open(d.path().join("worker.lock"))
        .unwrap();
    lock.lock().unwrap();
    assert!(
        s.tick(at("2026-11-21T03:00:00Z"))
            .unwrap_err()
            .to_string()
            .contains("正在执行")
    );
    assert!(!d.path().join("calls").exists());
}

#[test]
fn adjusted_history_refetched_and_pool_changes_keep_old_runs() {
    let d = tempdir().unwrap();
    let mut s = setup(d.path());
    let mut cfg = s.config().unwrap().unwrap();
    cfg.adjust = "forward".into();
    s.save(cfg.clone(), "").unwrap();
    s.tick(at("2026-11-21T03:00:00Z")).unwrap();
    s.tick(at("2026-11-23T09:00:00Z")).unwrap();
    let calls = fs::read_to_string(d.path().join("calls")).unwrap();
    let last: serde_json::Value = serde_json::from_str(calls.lines().last().unwrap()).unwrap();
    assert!(last["start"].as_str().unwrap() < "2026-11-01");
    cfg.symbols.truncate(1);
    s.save(cfg, "").unwrap();
    s.tick(at("2026-11-23T09:00:00Z")).unwrap();
    assert_eq!(s.view().unwrap()["runs"].as_array().unwrap().len(), 3);
}

#[test]
fn older_reports_retain_original_metrics_without_inventing_a_price_history() {
    let dir = tempdir().unwrap();
    let mut store = setup(dir.path());
    store.tick(at("2026-11-21T03:00:00Z")).unwrap();
    let run = &store.view().unwrap()["runs"][0];
    let id = run["id"].as_i64().unwrap();
    let db = rusqlite::Connection::open(dir.path().join("screening.sqlite")).unwrap();
    db.execute("DELETE FROM reviews WHERE run_id=?1", [id])
        .unwrap();
    let review = store.review(id).unwrap();
    assert_eq!(review["metrics"], run["picks"]);
    assert_eq!(review["legacy"], true);
    assert_eq!(review["days"], serde_json::json!([]));
}
