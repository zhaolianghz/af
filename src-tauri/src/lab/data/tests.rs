use super::*;
use crate::model::{Config, Series, assess};
use chrono::Days;
use std::{
    sync::{Arc, Barrier},
    thread,
    time::Duration,
};

fn setup() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("PRAGMA foreign_keys=ON").unwrap();
    init(&db).unwrap();
    db
}

fn cmd(db: &mut Connection, op: &str, a: Value) -> Result<Value> {
    call(db, Path::new("."), op, &a)
}

fn import_args(text: &str) -> Value {
    json!({"name":"导入测试","filename":"测试.csv","csv":text,"price_unit":"yuan","volume_unit":"shares","adjust":"none","calendar":"sample"})
}

fn ctx(db: &Connection, first: &str, last: &str, coverage: &str) -> Value {
    let project = project(db, active_id(db).unwrap()).unwrap();
    json!({"dataset":project["dataset"],"pool":project["pool"],"strategy":project["strategy"],"start":first,"end":last,"coverage":coverage})
}

#[test]
fn first_launch_and_recent_twenty_days_have_stable_explainable_differences() {
    let mut db = setup();
    let state = state(&db).unwrap();
    let set = &state["datasets"][0];
    let days = set["days"].as_array().unwrap();
    assert_eq!(days.len(), 90);
    assert_eq!(set["symbols"].as_array().unwrap().len(), 3);
    assert_eq!(set["names"].as_object().unwrap().len(), 3);
    let ctx = ctx(&db, days[70].as_str().unwrap(), "2026-11-20", "partial");
    let r = json!({"n":20,"m":5,"k":2.0});
    let a = replay(&db, &ctx, &r, &|| Ok(())).unwrap();
    let b = replay(&db, &ctx, &json!({"n":20,"m":5,"k":1.5}), &|| Ok(())).unwrap();
    let timeline = a["days"].as_array().unwrap();
    assert_eq!(timeline.len(), 20);
    assert_eq!(
        a["coverage"],
        json!({"total":60,"valid":60,"suspended":0,"short":0,"gap":0})
    );
    assert_eq!(timeline[19]["hits"], 1);
    assert_eq!(timeline[19]["rows"][0]["status"], "hit");
    assert_eq!(timeline[18]["hits"], 0);
    assert_eq!(timeline[18]["rows"][0]["status"], "miss");
    let mut additions = 0;
    for (old, new) in timeline.iter().zip(b["days"].as_array().unwrap()) {
        for (before, after) in old["rows"]
            .as_array()
            .unwrap()
            .iter()
            .zip(new["rows"].as_array().unwrap())
        {
            assert_eq!(before["previous_high"], after["previous_high"]);
            assert_eq!(before["volume_ratio"], after["volume_ratio"]);
            if before["status"] == "hit" {
                assert_eq!(after["status"], "hit");
            } else if after["status"] == "hit" {
                additions += 1;
            }
        }
    }
    assert!(additions >= 2);
    assert!(b["days"][19]["hits"].as_u64().unwrap() > 1);
    let reset = cmd(&mut db, "data.sample.reset", json!({})).unwrap();
    assert_eq!(reset["version"], 2);
    assert_eq!(state["datasets"][0]["digest"], reset["digest"]);
    assert_eq!(replay(&db, &ctx, &r, &|| Ok(())).unwrap(), a);
    assert!(
        replay(&db, &ctx, &r, &|| bail!("已取消"))
            .unwrap_err()
            .to_string()
            .contains("取消")
    );
}

#[test]
fn simultaneous_initialization_creates_one_complete_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("db");
    let barrier = Arc::new(Barrier::new(6));
    let threads: Vec<_> = (0..6)
        .map(|_| {
            let p = p.clone();
            let b = barrier.clone();
            thread::spawn(move || {
                let db = Connection::open(p).unwrap();
                db.busy_timeout(Duration::from_secs(8)).unwrap();
                b.wait();
                init(&db).unwrap();
                let s = state(&db).unwrap();
                assert_eq!(s["active"]["id"], 1);
                assert_eq!(s["datasets"].as_array().unwrap().len(), 1);
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    let db = Connection::open(p).unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM data_bars", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        270
    );
    assert_eq!(versions(&db, POOLS).unwrap().len(), 1);
}

#[test]
fn csv_mapping_units_quotes_duplicates_raw_evidence_and_quality() {
    let mut db = setup();
    let csv = "\u{feff}代码,交易所,交易日,最高价（分）,收盘价（分）,成交量（手）,开盘价（分）,最低价（分）,证券名称,状态\r\n600001,SH,2026-11-20,1100,1050,2,1000,980,\"样本,一\",正常\r\n600001,SH,2026-11-20,1100,1050,2,1000,980,\"样本,一\",正常\r\n";
    let mut a = import_args(csv);
    a["price_unit"] = json!("fen");
    a["volume_unit"] = json!("lots");
    let inspect = cmd(&mut db, "data.import.inspect", a.clone()).unwrap();
    assert_eq!(inspect["mapping"]["volume"], "成交量（手）");
    assert_eq!(inspect["preview"][0][8], "样本,一");
    a["mapping"] = inspect["mapping"].clone();
    let preview = cmd(&mut db, "data.import.preview", a.clone()).unwrap();
    assert_eq!(preview["errors"], json!([]));
    assert_eq!(preview["stats"]["rows"], 2);
    assert_eq!(preview["stats"]["duplicates"], 1);
    assert_eq!(preview["preview"][0]["line"], 2);
    assert_eq!(preview["preview"][0]["close"], 10.5);
    assert_eq!(preview["preview"][0]["volume"], 200.0);
    let set = cmd(&mut db, "data.import.confirm", a.clone()).unwrap();
    assert_eq!(set["source"], "import");
    assert_eq!(set["ohlc"], true);
    assert_eq!(set["names"]["600001.SH"], "样本,一");
    assert_eq!(set["symbols"], json!(["600001.SH"]));
    assert_eq!(set["digest"].as_str().unwrap().len(), 64);
    let raw = cmd(
        &mut db,
        "data.bars",
        json!({"dataset":set["id"],"symbol":"600001.SH"}),
    )
    .unwrap();
    assert_eq!(raw["rows"][0]["line"], 2);
    assert_eq!(raw["rows"][0]["raw"]["收盘价（分）"], "1050");
    assert_eq!(raw["rows"][0]["close"], 10.5);
    let before = state(&db).unwrap();
    let mut conflict = a.clone();
    conflict["csv"] = json!(format!(
        "{csv}600001,SH,2026-11-20,1100,1060,2,1000,980,\"样本,一\",正常\r\n"
    ));
    let p = cmd(&mut db, "data.import.preview", conflict.clone()).unwrap();
    assert_eq!(p["errors"][0]["line"], 4);
    assert!(
        p["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("第 2 行")
    );
    assert!(
        p["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("收盘价")
    );
    assert!(cmd(&mut db, "data.import.confirm", conflict).is_err());
    a["price_unit"] = json!("yuan");
    a["volume_unit"] = json!("shares");
    let p = cmd(&mut db, "data.import.preview", a).unwrap();
    assert!(
        p["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["field"] == "volume_unit")
    );
    let broken = import_args(
        "symbol,date,close,high,volume\n600001.SZ,2026-02-30,12,11,-2\n000002.SZ,2026-11-18,NaN,Infinity,4\n",
    );
    let p = cmd(&mut db, "data.import.preview", broken.clone()).unwrap();
    let fields: Vec<_> = p["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["field"].as_str().unwrap())
        .collect();
    for key in ["symbol", "date", "close", "volume", "high"] {
        assert!(fields.contains(&key), "{p}");
    }
    assert!(cmd(&mut db, "data.import.confirm", broken).is_err());
    let missing = cmd(
        &mut db,
        "data.import.preview",
        import_args("symbol,date,price,volume\n600001.SH,2026-11-20,2,3\n"),
    )
    .unwrap();
    assert!(
        missing["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["field"] == "high" && e["line"] == 1)
    );
    assert_eq!(state(&db).unwrap(), before);
}

#[test]
fn import_confirms_calendar_and_is_atomic_across_dataset_pool_and_selection() {
    let mut db = setup();
    let mut a = import_args(
        "ticker,d,h,c,v\n600001.SH,2026-11-19,10,9,100\n600001.SH,2026-11-20,12,11,200\n",
    );
    a["mapping"] = json!({"symbol":"ticker","date":"d","high":"h","close":"c","volume":"v"});
    a["calendar"] = Value::Null;
    assert_eq!(
        cmd(&mut db, "data.import.preview", a.clone()).unwrap()["ok"],
        false
    );
    a["calendar"] = json!("explicit");
    a["calendar_days"] = json!(["2026-11-19"]);
    let p = cmd(&mut db, "data.import.preview", a.clone()).unwrap();
    assert!(
        p["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["field"] == "date" && e["line"] == 3)
    );
    a["calendar_days"] = json!(["2026-11-18", "2026-11-19", "2026-11-20"]);
    let before = state(&db).unwrap();
    db.execute_batch("CREATE TRIGGER broken_pool BEFORE INSERT ON data_pools BEGIN SELECT RAISE(ABORT,'磁盘写入中断'); END").unwrap();
    assert!(cmd(&mut db, "data.import.confirm", a.clone()).is_err());
    assert_eq!(state(&db).unwrap(), before);
    assert_eq!(
        db.query_row("SELECT count(*) FROM data_bars", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        270
    );
    db.execute_batch("DROP TRIGGER broken_pool").unwrap();
    let set = cmd(&mut db, "data.import.confirm", a).unwrap();
    assert_eq!(set["coverage"]["gap"], 1);
    assert_eq!(set["ohlc"], false);
    let after = state(&db).unwrap();
    assert_eq!(after["active"]["dataset"], set["id"]);
    assert_eq!(after["active"]["pool"], set["default_pool"]);
    let sample = cmd(&mut db, "data.sample.csv", json!({})).unwrap();
    let p = cmd(
        &mut db,
        "data.import.preview",
        import_args(sample["csv"].as_str().unwrap()),
    )
    .unwrap();
    assert_eq!(p["ok"], true);
    assert_eq!(p["stats"]["unique"], 270);
    assert_eq!(p["preview"].as_array().unwrap().len(), 20);
}

#[test]
fn ordered_pool_versions_preserve_history_and_only_matching_trials_publish() {
    let mut db = setup();
    let original = ctx(&db, "2026-11-20", "2026-11-20", "strict");
    let before = describe(&db, &original).unwrap();
    let pool=cmd(&mut db,"data.pool.save",json!({"base":original["pool"],"name":"研究组","symbols":["830001.bj","SH600001","830001.BJ"]})).unwrap();
    assert_eq!(pool["version"], 2);
    assert_eq!(pool["symbols"], json!(["830001.BJ", "600001.SH"]));
    let copy = cmd(
        &mut db,
        "data.pool.copy",
        json!({"id":pool["id"],"name":"副本"}),
    )
    .unwrap();
    assert_eq!(copy["version"], 1);
    assert_ne!(copy["family"], pool["family"]);
    assert_eq!(copy["symbols"], pool["symbols"]);
    cmd(
        &mut db,
        "data.project.update",
        json!({"pool":pool["id"],"run":31}),
    )
    .unwrap();
    let saved = cmd(&mut db, "data.project.create", json!({"name":"独立研究"})).unwrap();
    assert_eq!(saved["pool"], pool["id"]);
    assert_eq!(saved["run"], Value::Null);
    let previous = cmd(&mut db, "data.project.select", json!({"id":1})).unwrap();
    assert_eq!(previous["run"], 31);
    assert_eq!(previous["symbol"], "830001.BJ");
    assert_eq!(describe(&db, &original).unwrap(), before);
    for bad in [
        json!({"n":0,"m":5,"k":2}),
        json!({"n":1.1,"m":5,"k":2}),
        json!({"n":2,"m":121,"k":2}),
        json!({"n":2,"m":5,"k":0.01}),
    ] {
        assert!(
            cmd(
                &mut db,
                "data.strategy.save",
                json!({"name":"参数测试","rules":bad})
            )
            .is_err()
        );
    }
    let draft = cmd(
        &mut db,
        "data.strategy.save",
        json!({"name":"较低门槛","base":1,"rules":{"n":20,"m":5,"k":1.5}}),
    )
    .unwrap();
    let sid = id(&draft).unwrap();
    assert!(cmd(&mut db, "data.strategy.publish", json!({"id":sid})).is_err());
    mark_trial(&db, sid, &json!({"n":20,"m":5,"k":2})).unwrap();
    assert!(cmd(&mut db, "data.strategy.publish", json!({"id":sid})).is_err());
    mark_trial(&db, sid, &draft["rules"]).unwrap();
    assert_eq!(
        cmd(&mut db, "data.strategy.publish", json!({"id":sid})).unwrap()["published"],
        true
    );
    assert_eq!(rules(&db, 1).unwrap()["k"], 2.0);
}

#[test]
fn target_and_historical_gaps_known_suspension_and_short_windows_remain_distinct() {
    let mut db = setup();
    let mut csv = String::from("symbol,date,high,close,volume,status\n");
    let symbols = [
        "600001.SH",
        "600002.SH",
        "600003.SH",
        "600004.SH",
        "600005.SH",
    ];
    for (s, symbol) in symbols.iter().enumerate() {
        for day in 18..=20 {
            if (s == 2 && day == 20) || (s == 4 && day == 19) {
                continue;
            }
            let values = if (s == 1 && day == 20) || (s == 3 && day == 19) {
                ",,,suspended"
            } else {
                "10,9,100,ok"
            };
            csv.push_str(&format!("{symbol},2026-11-{day},{values}\n"));
        }
    }
    let set = cmd(&mut db, "data.import.confirm", import_args(&csv)).unwrap();
    let r = json!({"n":1,"m":1,"k":2});
    let mut c = ctx(&db, "2026-11-20", "2026-11-20", "strict");
    let coverage = check(&db, &c, &r).unwrap();
    assert_eq!(coverage["waiting"], true);
    assert_eq!(coverage["partial"], true);
    assert_eq!(
        coverage["coverage"],
        json!({"total":5,"valid":1,"suspended":1,"gap":2,"short":1})
    );
    assert!(replay(&db, &c, &r, &|| Ok(())).is_err());
    c["coverage"] = json!("partial");
    let timeline = replay(&db, &c, &r, &|| Ok(())).unwrap();
    let rows = timeline["days"][0]["rows"].as_array().unwrap();
    assert_eq!(
        rows.iter()
            .map(|v| v["status"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["miss", "suspended", "gap", "short", "gap"]
    );
    assert_eq!(rows[4]["missing_dates"], json!(["2026-11-19"]));
    assert_eq!(rows[3]["missing_days"], 1);
    for row in &rows[1..] {
        assert!(row.get("previous_high").is_none());
    }
    let raw = cmd(
        &mut db,
        "data.bars",
        json!({"dataset":set["id"],"symbol":symbols[2],"limit":1}),
    )
    .unwrap();
    assert_eq!(raw["rows"][0]["status"], "gap");
    assert_eq!(raw["rows"][0]["close"], Value::Null);
    let short = replay(
        &db,
        &ctx(&db, "2026-11-18", "2026-11-18", "partial"),
        &json!({"n":20,"m":5,"k":2}),
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(short["days"][0]["rows"][0]["missing_days"], 20);
    let scope = cmd(
        &mut db,
        "data.pool.save",
        json!({"name":"确定覆盖","symbols":&symbols[..2]}),
    )
    .unwrap();
    c["pool"] = scope["id"].clone();
    c["coverage"] = json!("strict");
    let ok = check(&db, &c, &r).unwrap();
    assert_eq!(ok["waiting"], false);
    assert_eq!(ok["partial"], false);
    assert_eq!(ok["coverage"]["suspended"], 1);
}

#[test]
fn exact_boundaries_prewarm_and_future_independence_match_live_math() {
    let mut db = setup();
    let mut csv = String::from("symbol,date,high,close,volume\n");
    let start = Date::from_ymd_opt(2026, 10, 1).unwrap();
    let days: Vec<_> = (0..22)
        .map(|i| start.checked_add_days(Days::new(i)).unwrap())
        .collect();
    let symbols: Vec<_> = (0..5).map(|i| format!("60000{i}.SH")).collect();
    let mut series = Series::new();
    for (i, symbol) in symbols.iter().enumerate() {
        for (j, day) in days.iter().enumerate() {
            let (close, volume) = if j < 20 {
                (9.0, if i == 4 { 0.0 } else { 100.0 })
            } else {
                [
                    (10.0, 199.0),
                    (10.0, 200.0),
                    (10.5, 199.0),
                    (10.5, 200.0),
                    (10.5, 200.0),
                ][i]
            };
            let b = Bar {
                high: if j < 20 { 10.0 } else { 12.0 },
                close,
                volume,
            };
            series.entry(symbol.clone()).or_default().insert(*day, b);
            csv.push_str(&format!(
                "{symbol},{day},{},{},{}\n",
                b.high, b.close, b.volume
            ));
        }
    }
    let a = import_args(&csv);
    let old = cmd(&mut db, "data.import.confirm", a.clone()).unwrap();
    let date = days[20].to_string();
    let c = ctx(&db, &date, &date, "strict");
    let result = replay(&db, &c, &json!(BreakoutRules::default()), &|| Ok(())).unwrap();
    let day_result = &result["days"][0];
    assert_eq!(day_result["hits"], 1);
    let picks = assess(
        &Config {
            symbols,
            ..Config::default()
        },
        &days[..21],
        &series,
        &BTreeSet::new(),
    )
    .unwrap();
    for (p, row) in picks.iter().zip(day_result["rows"].as_array().unwrap()) {
        assert_eq!(p.symbol, row["symbol"]);
        assert_eq!(p.qualifies(), row["status"] == "hit");
        assert_eq!(json!(p.previous_high), row["previous_high"]);
        assert_eq!(json!(p.average_volume), row["average_volume"]);
    }
    assert_eq!(day_result["rows"][3]["price_start"], days[0].to_string());
    assert_eq!(day_result["rows"][3]["volume_start"], days[15].to_string());
    assert_eq!(day_result["rows"][4]["volume_ratio"], Value::Null);
    let last = days[21].to_string();
    let future: Vec<_> = csv
        .lines()
        .map(|line| {
            let fields: Vec<_> = line.split(',').collect();
            if fields[1] == last {
                format!("{},{last},9999,3333,12345678", fields[0])
            } else {
                line.to_owned()
            }
        })
        .collect();
    let mut corrected = import_args(&future.join("\n"));
    corrected["base"] = old["id"].clone();
    let new = cmd(&mut db, "data.import.confirm", corrected).unwrap();
    assert_eq!(new["version"], 2);
    assert_ne!(new["digest"], old["digest"]);
    let new_ctx = ctx(&db, &date, &date, "strict");
    assert_eq!(
        replay(&db, &new_ctx, &json!(BreakoutRules::default()), &|| Ok(())).unwrap()["days"],
        result["days"]
    );
    let prices = cmd(
        &mut db,
        "data.bars",
        json!({"dataset":new["id"],"symbol":"600000.SH","end":date,"limit":5}),
    )
    .unwrap();
    assert_eq!(prices["rows"].as_array().unwrap().len(), 5);
    assert_eq!(prices["rows"][4]["date"], date);
}

#[test]
fn multiline_csv_reports_physical_source_lines_and_malformed_rows_in_preview() {
    let mut db = setup();
    let text = "symbol,date,high,close,volume,name\r\n\r\n600001.SH,2026-11-19,10,9,100,\"样本\r\n甲\"\r\n600001.SH,2026-11-20,10,9,100\r\n600001.SH,2026-11-19,10,9,101,\"样本\r\n甲\"\r\n";
    let data = import_args(text);
    let inspect = cmd(&mut db, "data.import.inspect", data.clone()).unwrap();
    assert_eq!(inspect["preview"][0][5], "样本\r\n甲");
    assert_eq!(inspect["preview"][1].as_array().unwrap().len(), 5);
    let preview = cmd(&mut db, "data.import.preview", data).unwrap();
    assert_eq!(preview["preview"][0]["line"], 3);
    assert_eq!(preview["errors"][0]["field"], "csv");
    assert_eq!(preview["errors"][0]["line"], 5);
    assert_eq!(preview["errors"][1]["line"], 6);
    assert!(
        preview["errors"][1]["message"]
            .as_str()
            .unwrap()
            .contains("第 3 行")
    );
}

#[test]
fn in_flight_import_can_pin_the_destination_project() {
    let mut db = setup();
    let other = cmd(&mut db, "data.project.create", json!({"name":"另一个项目"})).unwrap();
    let mut a = import_args("symbol,date,high,close,volume\n600001.SH,2026-11-20,10,9,100\n");
    a["project"] = json!(1);
    let imported = cmd(&mut db, "data.import.confirm", a).unwrap();
    let state = state(&db).unwrap();
    assert_eq!(state["active"], other);
    assert_eq!(state["projects"][0]["dataset"], imported["id"]);
    assert_eq!(state["projects"][0]["pool"], imported["default_pool"]);
    assert!(project_id(&db, Some(9999)).is_err());
}

#[test]
fn fixed_patterns_pin_the_signal_before_observing_later_closes() {
    use crate::lab::pattern::Pattern;
    let mut db = setup();
    let sample = state(&db).unwrap();
    let days = sample["datasets"][0]["days"].as_array().unwrap();
    let day = |i: usize| days[i].as_str().unwrap();
    // A rising series, one quiet down day and a confirmed recovery.
    // A second symbol is identical except for yesterday's volume at the boundary.
    let mut csv = String::from("symbol,date,high,close,volume,status\n");
    for (symbol, quiet_volume) in [("600001.SH", 50), ("600002.SH", 100)] {
        for i in 0..31 {
            let (close, vol) = match i {
                24 => (29, quiet_volume),
                25 => (36, 200),
                30 => (29, 100),
                _ => (10 + i, 100),
            };
            if i == 26 {
                csv.push_str(&format!("{symbol},{},,,,停牌\n", day(i)));
            } else {
                csv.push_str(&format!(
                    "{symbol},{},{},{close},{vol},正常\n",
                    day(i),
                    close + 1
                ));
            }
        }
    }
    cmd(&mut db, "data.import.confirm", import_args(&csv)).unwrap();
    let run = |pattern, first, last| {
        run_pattern(
            &db,
            &ctx(&db, day(first), day(last), "partial"),
            pattern,
            false,
            &|| Ok(()),
        )
        .unwrap()
    };
    let early = run(Pattern::QuietPullback, 25, 25);
    let late = run(Pattern::QuietPullback, 25, 30);
    let a = &early["days"][0]["rows"][0];
    let b = &late["days"][0]["rows"][0];
    assert_eq!(a["status"], "hit");
    assert_eq!(early["days"][0]["rows"][1]["status"], "miss");
    assert_eq!(a["checks"], b["checks"]);
    assert_eq!(a["reference"], 29.);
    assert_eq!(a["t5"]["status"], "pending");
    assert_eq!(b["t1"]["status"], "suspended");
    assert_eq!(b["t5"]["above_reference"], false);
    assert_eq!(b["t5"]["change"].as_f64().unwrap(), 29. / 36. - 1.);
    assert_eq!(late["days"][1]["suspended"], 2);
    assert_eq!(run(Pattern::QuietPullback, 24, 24)["coverage"]["short"], 2);
    let breakout = run(Pattern::VolumeBreakout, 25, 30);
    assert_eq!(breakout["days"][0]["hits"], 2);
    assert_eq!(
        breakout["days"][0]["rows"][1]["checks"][1]["threshold"],
        200.
    );
    assert_eq!(breakout["days"][0]["rows"][0]["reference"], 34.);
}
