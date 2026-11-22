use std::fs;
use std::path::Path;
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, Instant};

use super::super::{call, open};
use super::{artifacts, graph, jobs};
use serde_json::{Value, json};
use tempfile::TempDir;

struct Lab {
    folder: TempDir,
    context: Value,
}

impl Lab {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let state = call(folder.path(), &json!({"op":"data.state"})).unwrap();
        let p = &state["active"];
        let d = state["datasets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| p["dataset"] == d["id"])
            .unwrap();
        let days = d["days"].as_array().unwrap();
        let context = json!({"dataset":p["dataset"],"pool":p["pool"],"strategy":p["strategy"],
            "start":days[days.len()-20],"end":days.last(),"coverage":"partial"});
        Self { folder, context }
    }
    fn call(&self, op: &str, mut a: Value) -> Value {
        a["op"] = json!(op);
        call(self.folder.path(), &a).unwrap_or_else(|e| panic!("{op} failed: {e:#}"))
    }
    fn plan(&self, kind: &str) -> Value {
        self.call(
            "engine.template",
            json!({"kind":kind,"context":self.context}),
        )
    }
    fn wait(&self, id: i64) -> Value {
        let t = Instant::now();
        loop {
            let r = self.call("engine.get", json!({"id":id}));
            if !matches!(r["status"].as_str(), Some("queued" | "running")) {
                return r;
            }
            assert!(
                t.elapsed() < Duration::from_secs(15),
                "job did not finish: {r}"
            );
            thread::sleep(Duration::from_millis(4));
        }
    }
    fn start(&self, p: &Value) -> i64 {
        self.call("engine.run", json!({"plan":p}))["id"]
            .as_i64()
            .unwrap()
    }
    fn artifact(&self, id: i64, node: &str) -> Value {
        self.call("engine.artifact", json!({"id":id,"node":node}))
    }
    fn publish(&self, p: &Value) -> Value {
        let id = self.start(p);
        assert_eq!(self.wait(id)["status"], "success");
        let draft = self.call(
            "flow.draft.save",
            json!({"project":1,"name":"盘后研究","plan":p,"layout":{"x":100}}),
        );
        self.call("flow.publish", json!({"id":draft["id"],"trial":id}))
    }
}

fn append(p: &mut Value, id: &str, tool: &str, from: &str, params: Value) {
    p["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":id,"tool":tool,"inputs":{"result":from},"params":params}));
}

#[test]
fn typed_dag_localizes_cycles_ports_versions_and_preserves_invalid_drafts() {
    let lab = Lab::new();
    let mut p = lab.plan("compare");
    p["nodes"][0]["inputs"]["x"] = json!("compare");
    p["nodes"][5]["inputs"]["a"] = json!("check");
    p["nodes"][1]["version"] = json!(2);
    let result = lab.call("engine.validate", json!({"plan":p}));
    let errors = result["errors"].as_array().unwrap();
    assert_eq!(result["valid"], false);
    assert!(
        errors
            .iter()
            .any(|e| e["node"] == "load" && e["message"].as_str().unwrap().contains("环"))
    );
    assert!(
        errors
            .iter()
            .any(|e| e["node"] == "compare" && e["port"] == "a")
    );
    assert!(
        errors
            .iter()
            .any(|e| e["node"] == "check" && e["message"].as_str().unwrap().contains("版本"))
    );
    let draft = lab.call("flow.draft.save", json!({"name":"可恢复草稿","plan":p}));
    assert_eq!(
        lab.call("flow.draft.get", json!({"id":draft["id"]}))["plan"],
        p
    );
    assert!(call(lab.folder.path(), &json!({"op":"engine.run","plan":p})).is_err());
    assert!(
        call(
            lab.folder.path(),
            &json!({"op":"flow.publish","id":draft["id"],"trial":999})
        )
        .is_err()
    );
    let mut fixed = lab.plan("compare");
    fixed["nodes"].as_array_mut().unwrap().reverse();
    let id = lab.start(&fixed);
    assert_eq!(lab.wait(id)["status"], "success");
    let diff = lab.artifact(id, "compare");
    assert!(diff["totals"]["added"].as_u64().unwrap() > 0);
    assert_eq!(diff["totals"]["removed"], 0);
    for day in diff["days"].as_array().unwrap() {
        for r in day["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["change"] == "added")
        {
            assert_eq!(r["a"]["status"], "miss");
            assert_eq!(r["b"]["status"], "hit");
            assert!(r["b"]["volume_ratio"].as_f64().unwrap() >= 1.5);
        }
    }
}

#[test]
fn frozen_published_plan_from_both_entries_retains_evidence_and_exports() {
    let lab = Lab::new();
    let mut p = lab.plan("compare");
    p["nodes"][1]["params"]["rules"] = json!({"n":20,"m":5,"k":2.0});
    append(&mut p, "evidence", "explain", "compare", json!({}));
    append(&mut p, "report", "report", "compare", json!({}));
    let v = lab.publish(&p);
    let mut browser_graph = v["plan"].clone();
    browser_graph["nodes"][1]["params"]["rules"]["k"] = json!(2);
    let db = open(lab.folder.path()).unwrap();
    assert!(super::same_plan(&db, &v["plan"], &browser_graph));
    let roundtrip = lab.call(
        "engine.run",
        json!({"plan":browser_graph,"origin":"workflow","workflow_version":v["id"]}),
    )["id"]
        .as_i64()
        .unwrap();
    assert_eq!(lab.wait(roundtrip)["workflow_version"], v["id"]);
    let old_trial = v["trial"].as_i64().unwrap();
    let draft = &v["draft"];
    let mut edited = p.clone();
    edited["nodes"][3]["params"]["rules"]["k"] = json!(4.5);
    lab.call(
        "flow.draft.save",
        json!({"id":draft,"project":1,"name":"盘后研究","plan":edited,"layout":{"x":1}}),
    );
    assert!(
        call(
            lab.folder.path(),
            &json!({"op":"flow.publish","id":draft,"trial":old_trial})
        )
        .is_err()
    );
    assert_eq!(
        lab.call("flow.lookup", json!({"name":"盘后研究","project":1}))["plan"],
        v["plan"]
    );
    let session = lab.call("chat.create", json!({"name":"测试会话","project":1}));
    let chat = lab.call(
        "flow.run",
        json!({"name":"盘后研究","project":1,"origin":"chat","session":session["id"]}),
    )["id"]
        .as_i64()
        .unwrap();
    let editor = lab.call("flow.run", json!({"version":v["id"],"origin":"workflow"}))["id"]
        .as_i64()
        .unwrap();
    let cr = lab.wait(chat);
    let er = lab.wait(editor);
    assert_eq!(cr["status"], "success");
    assert_eq!(er["status"], "success");
    assert_eq!(cr["origin"], "chat");
    assert_eq!(er["origin"], "workflow");
    assert_eq!(cr["plan"], er["plan"]);
    assert_eq!(cr["workflow_version"], v["id"]);
    for node in ["replay", "replay_b", "compare"] {
        assert_eq!(lab.artifact(chat, node), lab.artifact(editor, node));
    }
    let e = lab.artifact(chat, "evidence");
    let example = &e["rows"][0];
    let refrow = &example["evidence"];
    assert_eq!(refrow["date"], lab.context["end"]);
    assert_eq!(refrow["run"], chat);
    assert!(refrow["previous_date"].as_str() < refrow["date"].as_str());
    assert!(refrow["previous_high_date"].as_str() >= refrow["price_start"].as_str());
    assert_eq!(
        example["b"]["conditions"][0]["actual"],
        refrow["record"]["close"]
    );
    assert_eq!(example["a"]["rules"]["k"], 2.0);
    assert_eq!(example["b"]["rules"]["k"], 1.5);
    let stable = lab.artifact(old_trial, "replay_b");
    for ext in ["csv", "md"] {
        let result = lab.call(
            "engine.export",
            json!({"id":old_trial,"node":"report","format":ext}),
        );
        let path = Path::new(result["path"].as_str().unwrap());
        let first = fs::read_to_string(path).unwrap();
        assert!(first.contains("合成示例"));
        assert!(first.contains(lab.context["end"].as_str().unwrap()));
        if ext == "csv" {
            assert!(first.contains("valid,hits"));
            assert!(first.contains("yuan,shares"));
        } else {
            assert!(first.contains("共同有效"));
        }
        lab.call(
            "engine.export",
            json!({"id":old_trial,"node":"report","format":ext}),
        );
        assert_eq!(first, fs::read_to_string(path).unwrap());
    }
    assert_eq!(lab.artifact(old_trial, "replay_b"), stable);
    let archived=lab.call("engine.list",json!({"status":"success","source":"sample","date":lab.context["end"],"strategy":lab.context["strategy"]}));
    assert!(
        archived["runs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["id"] == editor)
    );
}

#[test]
fn filesystem_failure_then_retry_reuses_inputs_and_publishes_complete_files_once() {
    let lab = Lab::new();
    let mut p = lab.plan("screen");
    append(&mut p, "report", "report", "replay", json!({}));
    let obstruction = lab.folder.path().join("reports");
    fs::write(&obstruction, "占用报告位置").unwrap();
    let id = lab.start(&p);
    let failed = lab.wait(id);
    assert_eq!(failed["status"], "failed");
    assert_eq!(failed["steps"][3]["status"], "failed");
    assert!(
        call(
            lab.folder.path(),
            &json!({"op":"engine.export","id":id,"format":"csv"})
        )
        .is_err()
    );
    assert!(!artifacts::report_root(lab.folder.path(), id, false).exists());
    fs::remove_file(obstruction).unwrap();
    let next = lab.call("engine.retry", json!({"id":id}))["id"]
        .as_i64()
        .unwrap();
    let done = lab.wait(next);
    assert_eq!(done["status"], "success");
    assert_eq!(done["parent"], id);
    assert_eq!(done["attempt"], 2);
    assert_eq!(done["steps"][2]["reused_from"], id);
    assert_eq!(lab.call("engine.retry", json!({"id":id}))["id"], next);
    assert_eq!(lab.artifact(id, "replay"), lab.artifact(next, "replay"));
    let files = lab.artifact(next, "report");
    assert!(Path::new(files["files"]["md"].as_str().unwrap()).is_file());
    assert!(Path::new(files["files"]["csv"].as_str().unwrap()).is_file());
    assert_eq!(
        fs::read_dir(artifacts::report_root(lab.folder.path(), next, false))
            .unwrap()
            .count(),
        2
    );
    assert_eq!(lab.call("engine.get", json!({"id":id}))["status"], "failed");
}

#[test]
fn strict_wait_is_not_zero_and_partial_contains_unevaluable_evidence() {
    let lab = Lab::new();
    let mut p = lab.plan("screen");
    let old = lab.call("data.state", json!({}));
    let symbol = old["pools"][0]["symbols"][0].as_str().unwrap();
    let pool = lab.call(
        "data.pool.save",
        json!({"name":"含缺口","symbols":[symbol,"000999.SZ"]}),
    );
    p["context"]["pool"] = pool["id"].clone();
    p["context"]["coverage"] = json!("strict");
    let wait = lab.wait(lab.start(&p));
    assert_eq!(wait["status"], "waiting");
    assert_eq!(wait["steps"][2]["status"], "skipped");
    assert!(wait["error"].as_str().unwrap().contains("000999.SZ"));
    p["context"]["coverage"] = json!("partial");
    append(
        &mut p,
        "explain",
        "explain",
        "replay",
        json!({"symbol":"000999.SZ"}),
    );
    let id = lab.start(&p);
    assert_eq!(lab.wait(id)["status"], "partial");
    let e = lab.artifact(id, "explain");
    assert_eq!(e["rows"][0]["status"], "gap");
    assert_eq!(e["rows"][0]["conditions"], json!([]));
    let d = &lab.artifact(id, "replay")["days"][0];
    assert_eq!(d["valid"], 1);
    assert_eq!(d["gap"], 1);
}

#[test]
fn cancellation_and_ownerless_recovery_preserve_attempts_without_publishing() {
    let lab = Lab::new();
    let mut p = lab.plan("screen");
    for i in 0..55 {
        p["nodes"].as_array_mut().unwrap().push(
            json!({"id":format!("r{i}"),"tool":"replay","inputs":{"window":"check"},"params":{}}),
        );
    }
    let id = lab.start(&p);
    lab.call("engine.cancel", json!({"id":id}));
    let cancelled = lab.wait(id);
    assert_eq!(cancelled["status"], "cancelled");
    assert!(
        cancelled["steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["status"] == "skipped")
    );
    assert!(
        call(
            lab.folder.path(),
            &json!({"op":"engine.export","id":id,"format":"md"})
        )
        .is_err()
    );
    // Reproduce exactly the persisted state left by a process exiting after the final directory
    // rename and before its completion transaction commits. No worker holds this attempt's lock.
    let mut db = open(lab.folder.path()).unwrap();
    db.execute(
        "UPDATE lab_runs SET status='running',cancel=0,finished_at=NULL WHERE id=?",
        [id],
    )
    .unwrap();
    db.execute(
        "UPDATE lab_steps SET status='running' WHERE run=? AND node='check'",
        [id],
    )
    .unwrap();
    let abandoned = artifacts::report_root(lab.folder.path(), id, false);
    fs::create_dir_all(&abandoned).unwrap();
    fs::write(abandoned.join("uncommitted.md"), "未发布").unwrap();
    jobs::recover(&mut db, lab.folder.path()).unwrap();
    assert!(!abandoned.exists());
    let r = lab.call("engine.get", json!({"id":id}));
    assert_eq!(r["status"], "interrupted");
    assert_eq!(r["steps"][1]["status"], "interrupted");
    let again = lab.call("engine.retry", json!({"id":id}))["id"]
        .as_i64()
        .unwrap();
    assert_eq!(lab.wait(again)["status"], "success");
}

#[test]
fn two_independent_connections_share_one_friday_run_after_saturday_wake() {
    let lab = Lab::new();
    let mut p = lab.plan("screen");
    append(&mut p, "report", "report", "replay", json!({}));
    let v = lab.publish(&p);
    let sched = lab.call(
        "schedule.save",
        json!({"name":"收盘复核","workflow_version":v["id"]}),
    );
    let sid = sched["id"].as_i64().unwrap();
    let before = lab.call(
        "schedule.preview",
        json!({"id":sid,"at":"2026-11-20T16:29"}),
    );
    assert_eq!(before["next"], "2026-11-20");
    assert_eq!(before["due"], "2026-11-19");
    let gate = Arc::new(Barrier::new(3));
    let mut joins = Vec::new();
    for origin in ["manual", "schedule"] {
        let gate = gate.clone();
        let path = lab.folder.path().to_owned();
        joins.push(thread::spawn(move || {
            gate.wait();
            call(
                &path,
                &json!({"op":"schedule.tick","id":sid,"at":"2026-11-21T01:00:00Z","origin":origin}),
            )
            .unwrap()
        }));
    }
    gate.wait();
    let outputs: Vec<_> = joins.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(outputs[0]["id"], outputs[1]["id"]);
    assert_eq!(outputs[0]["due"], "2026-11-20");
    assert_eq!(
        outputs.iter().filter(|o| o["deduplicated"] == true).count(),
        1
    );
    let id = outputs[0]["id"].as_i64().unwrap();
    let r = lab.wait(id);
    assert_eq!(r["status"], "success");
    assert_eq!(r["context"]["start"], "2026-11-20");
    assert_eq!(r["context"]["end"], "2026-11-20");
    assert_eq!(r["context"]["coverage"], "strict");
    assert_eq!(r["workflow_version"], v["id"]);
    let again = lab.call("schedule.tick", json!({"id":sid,"at":"2026-11-21T15:00"}));
    assert_eq!(again["id"], id);
    let db = open(lab.folder.path()).unwrap();
    let n: i64 = db
        .query_row(
            "SELECT count(*) FROM lab_runs WHERE business_key IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 1);
    assert_eq!(
        fs::read_dir(artifacts::report_root(lab.folder.path(), id, false))
            .unwrap()
            .count(),
        2
    );
}

#[test]
fn archived_mismatches_list_inputs_and_produce_an_aligned_rerun_plan() {
    let lab = Lab::new();
    let a = lab.plan("screen");
    let mut b = a.clone();
    b["nodes"][1]["params"]["rules"] = json!({"n":20,"m":5,"k":1.5});
    b["context"]["start"] = b["context"]["end"].clone();
    let ia = lab.start(&a);
    let ib = lab.start(&b);
    lab.wait(ia);
    lab.wait(ib);
    let diff = lab.call("engine.compare", json!({"a_run":ia,"b_run":ib}));
    assert_eq!(diff["comparable"], false);
    assert!(
        diff["differences"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "start")
    );
    let aligned = lab.call("engine.align", json!({"a_run":ia,"b_run":ib}));
    assert_eq!(aligned["context"], a["context"]);
    assert_eq!(aligned["nodes"][3]["params"]["rules"]["k"], 1.5);
    let id = lab.start(&aligned);
    assert_eq!(lab.wait(id)["status"], "success");
    assert!(
        lab.artifact(id, "compare")["totals"]["added"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert!(graph::valid_rules(&aligned["nodes"][1]["params"]["rules"]));
}

#[test]
fn valid_empty_hit_set_retains_denominator_and_concurrent_exports_are_identical() {
    let lab = Lab::new();
    let mut p = lab.plan("explain");
    p["context"]["start"] = p["context"]["end"].clone();
    p["nodes"][1]["params"] = json!({"rules":{"n":20,"m":5,"k":20}});
    p["nodes"][3]["params"] = json!({"symbol":null,"date":null});
    append(&mut p, "report", "report", "replay", json!({}));
    let id = lab.start(&p);
    let r = lab.wait(id);
    assert_eq!(r["status"], "success");
    let day = &lab.artifact(id, "replay")["days"][0];
    assert_eq!(day["hits"], 0);
    assert!(day["valid"].as_i64().unwrap() > 0);
    let evidence = lab.artifact(id, "explain");
    assert_eq!(evidence["rows"], json!([]));
    assert_eq!(evidence["hits"], 0);
    assert_eq!(evidence["valid"], day["valid"]);
    let initial = fs::read(lab.artifact(id, "report")["files"]["csv"].as_str().unwrap()).unwrap();
    let gate = Arc::new(Barrier::new(5));
    let mut exports = Vec::new();
    for _ in 0..4 {
        let gate = gate.clone();
        let dir = lab.folder.path().to_owned();
        exports.push(thread::spawn(move || {
            gate.wait();
            let f = call(
                &dir,
                &json!({"op":"engine.export","id":id,"node":"report","format":"csv"}),
            )
            .unwrap();
            fs::read(f["path"].as_str().unwrap()).unwrap()
        }));
    }
    gate.wait();
    for h in exports {
        assert_eq!(h.join().unwrap(), initial);
    }
    assert_eq!(
        fs::read_dir(artifacts::report_root(lab.folder.path(), id, false))
            .unwrap()
            .count(),
        2
    );
}

#[test]
fn later_tool_failure_keeps_traces_and_withholds_both_report_links() {
    let lab = Lab::new();
    let mut p = lab.plan("screen");
    append(&mut p, "report", "report", "replay", json!({}));
    append(
        &mut p,
        "unknown",
        "explain",
        "replay",
        json!({"symbol":"000999.SZ"}),
    );
    let id = lab.start(&p);
    let failed = lab.wait(id);
    assert_eq!(failed["status"], "failed");
    assert_eq!(failed["steps"][3]["status"], "success");
    assert_eq!(failed["steps"][3]["output_summary"]["files"], json!({}));
    assert_eq!(failed["steps"][4]["status"], "failed");
    assert!(failed["error"].as_str().unwrap().contains("000999.SZ"));
    assert_eq!(lab.artifact(id, "report")["files"], json!({}));
    for staging in [true, false] {
        assert!(!artifacts::report_root(lab.folder.path(), id, staging).exists());
    }
    let previous = lab.artifact(id, "replay");
    let child = lab.call("engine.retry", json!({"id":id}))["id"]
        .as_i64()
        .unwrap();
    assert_eq!(lab.wait(child)["status"], "failed");
    assert_eq!(lab.artifact(child, "replay"), previous);
}

#[test]
fn project_scoped_trials_versions_names_schedules_and_archives() {
    let lab = Lab::new();
    let p = lab.plan("screen");
    let a = lab.publish(&p);
    let second = lab.call("data.project.create", json!({"name":"第二个项目"}));
    let project = second["id"].as_i64().unwrap();
    let b = lab.call("flow.draft.save", json!({"name":"盘后研究","plan":p}));
    assert_eq!(b["project"], project);
    assert!(
        call(
            lab.folder.path(),
            &json!({"op":"flow.publish","id":b["id"],"trial":a["trial"]})
        )
        .is_err()
    );
    assert!(
        call(
            lab.folder.path(),
            &json!({"op":"flow.lookup","name":"盘后研究"})
        )
        .is_err()
    );
    assert!(
        call(
            lab.folder.path(),
            &json!({"op":"flow.run","version":a["id"],"project":project})
        )
        .is_err()
    );
    assert!(call(lab.folder.path(),&json!({"op":"schedule.save","name":"调度","workflow_version":a["id"],"project":project})).is_err());
    let id = lab.start(&p);
    let r = lab.wait(id);
    assert_eq!(r["project"], project);
    let vb = lab.call("flow.publish", json!({"id":b["id"],"trial":id}));
    assert_eq!(
        lab.call("flow.lookup", json!({"name":"盘后研究"}))["id"],
        vb["id"]
    );
    assert_eq!(
        lab.call("flow.lookup", json!({"name":"盘后研究","project":1}))["id"],
        a["id"]
    );
    let s = lab.call(
        "schedule.save",
        json!({"name":"调度","workflow_version":vb["id"],"project":project}),
    );
    assert!(
        call(
            lab.folder.path(),
            &json!({"op":"schedule.tick","id":s["id"],"project":1,"at":"2026-11-21T10:00"})
        )
        .is_err()
    );
    let session = lab.call(
        "chat.create",
        json!({"name":"第二项目会话","project":project}),
    );
    assert!(
        call(
            lab.folder.path(),
            &json!({"op":"engine.run","plan":p,"project":1,"session":session["id"]})
        )
        .is_err()
    );
    let recent = lab.call("engine.list", json!({}));
    let rows = recent["runs"].as_array().unwrap();
    assert!(rows.iter().all(|r| r["project"] == project));
    assert!(rows.iter().any(|r| r["id"] == id));
}

#[test]
fn changing_a_schedule_to_a_new_data_revision_links_the_new_formal_attempt() {
    let lab = Lab::new();
    let p = lab.plan("screen");
    let first = lab.publish(&p);
    let schedule = lab.call(
        "schedule.save",
        json!({"name":"版本核对","workflow_version":first["id"]}),
    );
    let tick = |at: &str| {
        lab.call("schedule.tick", json!({"id":schedule["id"],"at":at}))["id"]
            .as_i64()
            .unwrap()
    };
    let old = tick("2026-11-21T10:00");
    assert_eq!(lab.wait(old)["status"], "success");
    let old_artifact = lab.artifact(old, "replay");
    let data = lab.call("data.sample.reset", json!({}));
    let mut revised = p.clone();
    revised["context"]["dataset"] = data["id"].clone();
    let trial = lab.start(&revised);
    assert_eq!(lab.wait(trial)["status"], "success");
    let draft = lab.call(
        "flow.draft.save",
        json!({"id":first["draft"],"name":"盘后研究","plan":revised}),
    );
    let second = lab.call("flow.publish", json!({"id":draft["id"],"trial":trial}));
    assert_eq!(second["version"], 2);
    lab.call(
        "schedule.save",
        json!({"id":schedule["id"],"name":"版本核对","workflow_version":second["id"]}),
    );
    let new = tick("2026-11-21T11:00");
    assert_ne!(new, old);
    let r = lab.wait(new);
    assert_eq!(r["status"], "success");
    assert_eq!(r["parent"], old);
    assert_eq!(r["context"]["dataset"], data["id"]);
    assert_eq!(r["context"]["start"], "2026-11-20");
    assert_eq!(lab.artifact(old, "replay"), old_artifact);
    assert_eq!(tick("2026-11-21T11:01"), new);
}

#[test]
fn concurrent_chat_submissions_and_retries_commit_their_transcripts_atomically() {
    let lab = Lab::new();
    let session = lab.call("chat.create", json!({"project":1,"name":"并发会话"}))["id"]
        .as_i64()
        .unwrap();
    let mut plan = lab.plan("screen");
    append(&mut plan, "report", "report", "replay", json!({}));
    let message = lab.call("chat.attach", json!({"id":session,"plan":plan}))["id"]
        .as_i64()
        .unwrap();
    let submit = json!({"op":"chat.execute","id":session,"message":message});
    let db = open(lab.folder.path()).unwrap();
    let reject_message = || {
        db.execute_batch(
            "CREATE TRIGGER reject_tool_message BEFORE INSERT ON lab_messages
        WHEN NEW.role='tool' BEGIN SELECT RAISE(ABORT,'transcript write fault'); END;",
        )
        .unwrap()
    };
    let restore_message = || {
        db.execute_batch("DROP TRIGGER reject_tool_message")
            .unwrap()
    };
    let count_runs = || {
        db.query_row(
            "SELECT count(*) FROM lab_runs WHERE session=?",
            [session],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
    };
    let count_tools = || {
        db.query_row(
            "SELECT count(*) FROM lab_messages WHERE session=? AND role='tool'",
            [session],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
    };
    reject_message();
    assert!(call(lab.folder.path(), &submit).is_err());
    assert_eq!((count_runs(), count_tools()), (0, 0));
    restore_message();
    let race = |request: Value| {
        let barrier = Arc::new(Barrier::new(4));
        thread::scope(|scope| {
            (0..4)
                .map(|_| {
                    let barrier = barrier.clone();
                    let req = &request;
                    let dir = lab.folder.path();
                    scope.spawn(move || {
                        barrier.wait();
                        call(dir, req).unwrap()["id"].as_i64().unwrap()
                    })
                })
                .collect::<Vec<_>>()
                .into_iter()
                .map(|worker| worker.join().unwrap())
                .collect::<Vec<_>>()
        })
    };
    let obstruction = lab.folder.path().join("reports");
    fs::write(&obstruction, "受控写入故障").unwrap();
    let attempts = race(submit.clone());
    let first = attempts[0];
    assert!(attempts.iter().all(|id| *id == first));
    assert_eq!(lab.wait(first)["status"], "failed");
    assert_eq!((count_runs(), count_tools()), (1, 1));
    fs::remove_file(obstruction).unwrap();
    let retry = json!({"op":"chat.retry","id":session,"run":first});
    reject_message();
    assert!(call(lab.folder.path(), &retry).is_err());
    assert_eq!((count_runs(), count_tools()), (1, 1));
    restore_message();
    let retries = race(retry);
    let second = retries[0];
    assert!(retries.iter().all(|id| *id == second));
    assert_ne!(first, second);
    assert_eq!(lab.wait(second)["status"], "success");
    assert_eq!((count_runs(), count_tools()), (2, 2));
    let transcript = lab.call("chat.get", json!({"id":session}));
    let tools: Vec<_> = transcript["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool")
        .collect();
    assert_eq!(tools[0]["run"], first);
    assert_eq!(tools[0]["source_message"], message);
    assert_eq!(tools[1]["run"], second);
    assert_eq!(tools[1]["source_message"], message);
    assert_eq!(tools[1]["retry_of"], first);
    assert_eq!(call(lab.folder.path(), &submit).unwrap()["id"], second);
    let third = lab.call(
        "chat.execute",
        json!({"id":session,"message":message,"rerun":true}),
    )["id"]
        .as_i64()
        .unwrap();
    assert_ne!(third, second);
    assert_eq!(lab.wait(third)["status"], "success");
    assert_eq!((count_runs(), count_tools()), (3, 3));
}

#[test]
fn comparison_step_persists_the_shared_denominator_for_zero_changes() {
    let lab = Lab::new();
    let mut p = lab.plan("compare");
    p["nodes"][3]["params"] = json!({});
    let shared = |plan: &Value| {
        let id = lab.start(plan);
        let trace = lab.wait(id);
        let summary = &trace["steps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["tool"] == "compare")
            .unwrap()["output_summary"];
        let artifact = lab.artifact(id, "compare");
        let valid: u64 = artifact["days"]
            .as_array()
            .unwrap()
            .iter()
            .map(|day| day["shared_valid"].as_u64().unwrap())
            .sum();
        assert_eq!(summary["shared_valid"], valid);
        assert_eq!(summary["totals"]["added"], 0);
        assert_eq!(summary["totals"]["removed"], 0);
        valid
    };
    assert!(shared(&p) > 0);
    let absent = lab.call(
        "data.pool.save",
        json!({"name":"未知覆盖","symbols":["000999.SZ"]}),
    );
    p["context"]["pool"] = absent["id"].clone();
    assert_eq!(shared(&p), 0);
}

#[test]
fn named_screen_plan_and_chat_share_membership_evidence_and_returns() {
    let l = Lab::new();
    let p = l.context.clone();
    let pool = l.call(
        "data.pool.save",
        json!({"name":"分期名单","symbols":["600001.SH","000001.SZ"],
        "membership":{"600001.SH":[[p["end"],null]],"000001.SZ":[[p["start"],p["end"]]]}}),
    );
    l.call("data.project.update", json!({"id":1,"pool":pool["id"]}));
    let session = l.call("chat.create", json!({"project":1}));
    for (title, tool) in [
        ("缩量回踩", "quiet-pullback"),
        ("放量突破", "volume-breakout"),
    ] {
        let args =
            json!({"project":1,"skill":format!("af-{tool}"),"start":p["start"],"end":p["end"]});
        let plan = l.call("skill.plan", args.clone());
        let proposal=l.call("chat.ask",json!({"id":session["id"],"context":plan["context"],"text":format!("{title}选股最近20日")}));
        assert_eq!(proposal["plan"], plan);
        let run = l.call("skill.run", args);
        let id = run["id"].as_i64().unwrap();
        l.wait(id);
        let result = l.artifact(id, tool);
        assert_eq!(result["coverage"]["total"], 20);
        assert_eq!(result["days"][19]["rows"][0]["symbol"], "600001.SH");
        assert_eq!(
            result["performance"][1]["t5"]["observed"],
            result["follow_up"]["t5"]["observed"]
        );
        let ask=l.call("chat.ask",json!({"id":session["id"],"context":plan["context"],"text":"解释600001.SH的判定","reference_run":id}));
        assert_eq!(ask["plan"]["nodes"][1]["tool"], tool);
        let explain_id = l.start(&ask["plan"]);
        assert_eq!(l.wait(explain_id)["status"], "success");
        assert_eq!(
            l.artifact(explain_id, "explain")["rows"][0]["conditions"],
            result["days"][19]["rows"][0]["checks"]
        );
    }
}
