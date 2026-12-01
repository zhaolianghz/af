use anyhow::{Context, Result, ensure};
#[cfg(target_os = "macos")]
use plist::{Dictionary, Value};
#[cfg(target_os = "macos")]
use std::{env, fs, path::PathBuf, process::Command};
#[cfg(target_os = "macos")]
const LABEL: &str = "local.af-selector.screening";
#[cfg(target_os = "macos")]
fn plist_path() -> Result<PathBuf> {
    Ok(
        PathBuf::from(env::var_os("HOME").context("无法定位主目录")?)
            .join(format!("Library/LaunchAgents/{LABEL}.plist")),
    )
}
#[cfg(target_os = "macos")]
fn domain() -> Result<String> {
    let id = Command::new("/usr/bin/id").arg("-u").output()?;
    ensure!(id.status.success(), "无法读取当前用户 ID");
    Ok(format!("gui/{}", String::from_utf8(id.stdout)?.trim()))
}
pub fn enabled() -> bool {
    #[cfg(target_os = "macos")]
    {
        plist_path().is_ok_and(|p| p.is_file())
            && domain().is_ok_and(|d| {
                Command::new("/bin/launchctl")
                    .args(["print", &format!("{d}/{LABEL}")])
                    .output()
                    .is_ok_and(|o| o.status.success())
            })
    }
    #[cfg(not(target_os = "macos"))]
    false
}
#[cfg(not(target_os = "macos"))]
pub fn change(_on: bool) -> Result<()> {
    let _ = Context::<(), anyhow::Error>::context;
    anyhow::bail!("LaunchAgent 后台定时守护目前仅支持 macOS 平台")
}
#[cfg(target_os = "macos")]
pub fn change(on: bool) -> Result<()> {
    let path = plist_path()?;
    let d = domain()?;
    if enabled() {
        if on {
            return Ok(());
        }
        let out = Command::new("/bin/launchctl")
            .args(["bootout", &format!("{d}/{LABEL}")])
            .output()?;
        ensure!(
            out.status.success(),
            "停用后台任务失败：{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    if !on {
        if path.exists() {
            fs::remove_file(path)?;
        }
        return Ok(());
    }
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent)?;
    let exe = env::current_exe()?.canonicalize()?;
    let mut dict = Dictionary::new();
    dict.insert("Label".into(), LABEL.into());
    dict.insert(
        "ProgramArguments".into(),
        Value::Array(vec![
            exe.to_string_lossy().to_string().into(),
            "--tick".into(),
        ]),
    );
    dict.insert("StartInterval".into(), 300i64.into());
    dict.insert("RunAtLoad".into(), true.into());
    dict.insert("ProcessType".into(), "Background".into());
    if let Some(dir) = env::var_os("AF_DESKTOP_HOME") {
        let mut e = Dictionary::new();
        e.insert(
            "AF_DESKTOP_HOME".into(),
            dir.to_string_lossy().to_string().into(),
        );
        dict.insert("EnvironmentVariables".into(), Value::Dictionary(e));
    }
    let tmp = tempfile::NamedTempFile::new_in(parent)?;
    Value::Dictionary(dict).to_writer_xml(tmp.as_file())?;
    tmp.persist(&path)?;
    let out = Command::new("/bin/launchctl")
        .args(["bootstrap", &d])
        .arg(&path)
        .output()?;
    ensure!(
        out.status.success(),
        "注册后台任务失败：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(())
}
