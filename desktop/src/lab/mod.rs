//! Local research workspace. All lab commands use immutable local inputs.
mod chat;
mod data;
mod engine;

pub(crate) use data::mcp_study::capture_mcp_study;

use anyhow::{Context, Result, bail};
use rusqlite::Connection;
use serde_json::Value;
use std::{
    fs::{self, File},
    path::Path,
    time::Duration,
};

pub fn open(dir: &Path) -> Result<Connection> {
    fs::create_dir_all(dir)?;
    let db = Connection::open(dir.join("research.sqlite"))?;
    db.busy_timeout(Duration::from_secs(8))?;
    db.execute_batch("PRAGMA foreign_keys=ON;")?;
    let version = || db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0));
    if version()? < 2 {
        let guard = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join("research-init.lock"))?;
        guard.lock()?;
        if version()? == 0 {
            db.execute_batch("PRAGMA journal_mode=WAL;")?;
            data::init(&db)?;
            engine::init(&db)?;
            chat::init(&db)?;
            db.execute_batch("PRAGMA user_version=1;")?;
        }
        if version()? == 1 {
            db.execute_batch("CREATE TABLE IF NOT EXISTS lab_desk_focus(project INTEGER PRIMARY KEY, view TEXT NOT NULL);
                              PRAGMA user_version=2;")?;
        }
        guard.unlock()?;
    }
    Ok(db)
}

pub fn call(dir: &Path, args: &Value) -> Result<Value> {
    let op = args
        .get("op")
        .and_then(Value::as_str)
        .context("缺少工作台操作")?;
    let mut db = open(dir)?;
    match op.split('.').next() {
        Some("data") => data::call(&mut db, dir, op, args),
        Some("file") => file_command(&mut db, dir, op, args),
        Some("chat") => chat::call(&mut db, dir, op, args),
        Some("desk") => {
            use rusqlite::{OptionalExtension, params};
            let project = args["project"].as_i64().context("缺少研究项目")?;
            match op {
                "desk.restore" => {
                    let raw: Option<String> = db
                        .query_row(
                            "SELECT view FROM lab_desk_focus WHERE project=?1",
                            [project],
                            |r| r.get(0),
                        )
                        .optional()?;
                    Ok(raw
                        .map(|v| serde_json::from_str(&v))
                        .transpose()?
                        .unwrap_or(Value::Null))
                }
                "desk.remember" => {
                    db.execute("INSERT INTO lab_desk_focus(project,view) VALUES(?1,?2) ON CONFLICT(project) DO UPDATE SET view=excluded.view",params![project,args["view"].to_string()])?;
                    Ok(Value::Null)
                }
                _ => bail!("未知工作台视图操作 {op}"),
            }
        }
        Some("engine" | "flow" | "schedule") => engine::call(&mut db, dir, op, args),
        _ => bail!("未知离线操作 {op}"),
    }
}

pub fn command(dir: &Path, args: &Value) -> Result<Value> {
    let result = call(dir, args)?;
    if matches!(
        args["op"].as_str(),
        Some(
            "engine.run"
                | "engine.retry"
                | "flow.run"
                | "schedule.tick"
                | "chat.execute"
                | "chat.retry"
        )
    ) && let Some(id) = result["id"].as_i64()
    {
        loop {
            let run = call(dir, &serde_json::json!({"op":"engine.get","id":id}))?;
            if !matches!(run["status"].as_str(), Some("queued" | "running")) {
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    }
    Ok(result)
}

fn file_command(db: &mut Connection, dir: &Path, op: &str, a: &Value) -> Result<Value> {
    use anyhow::ensure;
    use std::{io::Write, process::Command};
    match op {
        "file.pick_csv" => {
            let out = Command::new("/usr/bin/osascript")
                .args([
                    "-e",
                    r#"POSIX path of (choose file with prompt "选择 UTF-8 日线 CSV 文件")"#,
                ])
                .output()?;
            if !out.status.success() {
                if String::from_utf8_lossy(&out.stderr).contains("-128") {
                    return Ok(Value::Null);
                }
                bail!("无法打开文件选择器，也可直接粘贴 CSV");
            }
            let path = String::from_utf8(out.stdout)?;
            let selected = Path::new(path.trim_end());
            ensure!(
                selected.metadata()?.len() <= 32 * 1024 * 1024,
                "请选择 32 MiB 以内的 CSV 文件"
            );
            Ok(
                serde_json::json!({"filename":selected.file_name().and_then(|n|n.to_str()).unwrap_or("日线.csv"),"csv":fs::read_to_string(selected).context("文件须为 UTF-8 文本")?}),
            )
        }
        "file.sample" => {
            let sample = data::call(db, dir, "data.sample.csv", &Value::Null)?;
            let folder = dir.join("exports");
            fs::create_dir_all(&folder)?;
            let path = folder.join("AF-日线导入样例.csv");
            let mut tmp = tempfile::NamedTempFile::new_in(&folder)?;
            tmp.write_all(sample["csv"].as_str().context("缺少样例日线")?.as_bytes())?;
            tmp.persist(&path)?;
            Ok(serde_json::json!({"path":path}))
        }
        "file.reveal" => {
            let path = Path::new(a["path"].as_str().context("缺少文件路径")?).canonicalize()?;
            ensure!(
                path.starts_with(dir.canonicalize()?) && path.is_file(),
                "只能展示工作区自己的文件"
            );
            ensure!(
                Command::new("/usr/bin/open")
                    .arg("-R")
                    .arg(path)
                    .status()?
                    .success(),
                "Finder 未能显示文件"
            );
            Ok(Value::Null)
        }
        _ => bail!("未知文件操作"),
    }
}
