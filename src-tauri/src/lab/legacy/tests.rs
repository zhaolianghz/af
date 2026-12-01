use super::*;
use crate::storage::WorkbenchDb;

fn load_old_profile(dir: &Path) -> Connection {
    let db = crate::lab::open(dir).unwrap();
    db.execute_batch(include_str!("test_schema.sql")).unwrap();
    db.pragma_update(None, "user_version", 3).unwrap();
    db
}

#[test]
fn transcripts_import_once_in_message_order_and_preserve_tool_metadata() {
    let folder = tempfile::tempdir().unwrap();
    let dir = folder.path();
    let wb = WorkbenchDb::open(dir).unwrap();
    let source = load_old_profile(dir);
    source
        .execute_batch(
            "INSERT INTO lab_conversations VALUES
        (8,2,'之前的研究','2025-08-21'),(9,3,'空白会话','2025-08-01');
        INSERT INTO lab_messages VALUES
        (10,8,'user','原问题','{}','2025-08-19'),
        (12,8,'tool','原始证据','{\"evidence\":{\"node\":\"report\",\"run\":13}}','2025-08-21'),
        (11,8,'assistant','原计划','{\"plan\":{\"nodes\":[]}}','2025-08-20');",
        )
        .unwrap();
    import_conversations(dir, &wb.conn).unwrap();
    import_conversations(dir, &wb.conn).unwrap();
    let mut stmt = wb.conn.prepare("SELECT role,content,artifact_json,created_at FROM harness_steps WHERE thread_id='legacy_chat_8' ORDER BY rowid").unwrap();
    let messages = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[0].0, "user");
    assert_eq!(messages[1].1, "原计划");
    assert_eq!(messages[2].3, "2025-08-21");
    assert_eq!(
        decode(messages[2].2.clone()).unwrap()[0]["payload"]["evidence"],
        json!({"node":"report","run":13})
    );
    let count: i64 = wb
        .conn
        .query_row(
            "SELECT COUNT(*) FROM harness_threads WHERE id LIKE 'legacy_chat_%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 2);
    wb.conn
        .execute("DELETE FROM harness_threads WHERE id='legacy_chat_8'", [])
        .unwrap();
    import_conversations(dir, &wb.conn).unwrap();
    assert!(
        !wb.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM harness_threads WHERE id='legacy_chat_8')",
                [],
                |r| r.get::<_, bool>(0)
            )
            .unwrap()
    );
}

#[test]
fn failed_transcript_import_rolls_back_and_can_be_retried() {
    let folder = tempfile::tempdir().unwrap();
    let dir = folder.path();
    let wb = WorkbenchDb::open(dir).unwrap();
    let source = load_old_profile(dir);
    source
        .execute_batch(
            "INSERT INTO lab_conversations VALUES(1,1,'研究','2025-01-01');
        INSERT INTO lab_messages VALUES(1,1,'assistant','invalid meta','{','2025-01-01');",
        )
        .unwrap();
    assert!(import_conversations(dir, &wb.conn).is_err());
    assert!(!imported(&wb.conn).unwrap());
    source
        .execute("UPDATE lab_messages SET metadata='{}' WHERE id=1", [])
        .unwrap();
    import_conversations(dir, &wb.conn).unwrap();
    assert!(imported(&wb.conn).unwrap());
}

#[test]
fn existing_published_dag_runs_frozen_branches_and_recovers_evidence() {
    let folder = tempfile::tempdir().unwrap();
    let dir = folder.path();
    let db = load_old_profile(dir);
    let snapshot: String = db
        .query_row("SELECT snapshot FROM data_sets WHERE id=1", [], |r| {
            r.get(0)
        })
        .unwrap();
    let dataset = decode(snapshot).unwrap();
    let days = dataset["days"].as_array().unwrap();
    let ctx = json!({"dataset":1,"pool":1,"strategy":1,"coverage":"partial","start":days[days.len()-20],"end":days.last()});
    let plan = json!({"context":ctx,"nodes":[
        {"id":"prices","tool":"load"},
        {"id":"strict","tool":"check","inputs":{"data":"prices"},"params":{"rules":{"n":20,"m":5,"k":2.0}}},
        {"id":"relaxed","tool":"check","inputs":{"data":"prices"},"params":{"rules":{"n":20,"m":5,"k":1.5}}},
        {"id":"a","tool":"replay","inputs":{"window":"strict"}},
        {"id":"b","tool":"replay","inputs":{"window":"relaxed"}},
        {"id":"pair","tool":"compare","inputs":{"a":"a","b":"b"}},
        {"id":"memo","tool":"report","inputs":{"result":"pair"}}
    ]});
    db.execute("INSERT INTO lab_runs(id,plan,origin,project,attempt,source,status,created_at,dataset,pool,strategy,first_day,last_day)
        VALUES(77,?,'editor',1,1,'sample','success','2025-02-01',1,1,1,?,?)",params![plan.to_string(),ctx["start"].as_str(),ctx["end"].as_str()]).unwrap();
    db.execute(
        "INSERT INTO lab_flow_drafts VALUES(2,1,'比较回放','{\"nodes\":[]}','{}','2025-02-02')",
        [],
    )
    .unwrap();
    db.execute(
        "INSERT INTO lab_flow_versions VALUES(3,2,1,'比较回放',1,?,'{}',77,'2025-02-01')",
        [plan.to_string()],
    )
    .unwrap();
    let catalog = query(dir, Request::Catalog).unwrap();
    assert_eq!(catalog["versions"][0]["trial"], 77);
    assert_eq!(catalog["drafts"][0]["name"], "比较回放");
    assert_eq!(catalog["history"]["runs"][0]["id"], 77);
    assert_eq!(
        query(dir, Request::Version { id: 3 }).unwrap()["plan"],
        plan
    );
    let run = query(dir, Request::RunVersion { id: 3 }).unwrap();
    assert_eq!(run["status"], "success", "{}", run["error"]);
    assert_eq!(run["workflow_version"], 3);
    assert_eq!(run["steps"].as_array().unwrap().len(), 7);
    let id = run["id"].as_i64().unwrap();
    for (node, k) in [("a", 2.0), ("b", 1.5)] {
        let output = query(
            dir,
            Request::Artifact {
                id,
                node: node.into(),
            },
        )
        .unwrap();
        assert_eq!(output["rules"]["k"], k);
        assert_eq!(output["context"], ctx);
    }
    let pair = query(
        dir,
        Request::Artifact {
            id,
            node: "pair".into(),
        },
    )
    .unwrap();
    assert_eq!(pair["comparable"], true);
    let memo = query(
        dir,
        Request::Artifact {
            id,
            node: "memo".into(),
        },
    )
    .unwrap();
    assert!(Path::new(memo["files"]["md"].as_str().unwrap()).exists());
    let mut invalid = plan;
    invalid["nodes"][2]["tool"] = json!("unknown");
    db.execute(
        "UPDATE lab_flow_versions SET plan=? WHERE id=3",
        [invalid.to_string()],
    )
    .unwrap();
    assert!(query(dir, Request::RunVersion { id: 3 }).is_err());
    assert_eq!(
        query(dir, Request::Runs { before: None }).unwrap()["runs"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn fresh_profile_archive_is_empty_and_does_not_create_a_research_db() {
    let folder = tempfile::tempdir().unwrap();
    let list = query(folder.path(), Request::Catalog).unwrap();
    assert!(list["versions"].as_array().unwrap().is_empty());
    assert!(!folder.path().join("research.sqlite").exists());
}
