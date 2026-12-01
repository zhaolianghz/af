//! Newline-delimited MCP over a user-configured child process.

use anyhow::{Context, Result, anyhow, ensure};
use serde_json::Value;
use std::{env, ffi::OsString, io::ErrorKind, path::PathBuf, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    time::timeout,
};

use super::{
    Budget, MAX_BYTES,
    protocol::{Frame, Protocol},
};

const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const EXIT_GRACE: Duration = Duration::from_millis(200);

pub(super) struct Endpoint {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    partial_line: Vec<u8>,
    complete_write: bool,
    late_probe: bool,
}

fn executable_path() -> OsString {
    // Finder and LaunchAgents usually provide only Apple's system directories.
    let inherited = env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin:/usr/sbin:/sbin".into());
    let mut paths: Vec<_> = env::split_paths(&inherited).collect();
    let local_bin = env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/bin"));
    for dir in [PathBuf::from("/opt/homebrew/bin"), "/usr/local/bin".into()]
        .into_iter()
        .chain(local_bin)
    {
        if !paths.contains(&dir) {
            paths.push(dir);
        }
    }
    env::join_paths(paths).unwrap_or(inherited)
}

impl Endpoint {
    pub(super) fn new(config: &Value) -> Result<(Self, Protocol)> {
        let program = config["command"]
            .as_str()
            .filter(|v| !v.trim().is_empty())
            .context("stdio MCP 需要可执行命令")?;
        let mut command = Command::new(program);
        command.env_clear();
        for name in [
            "HOME", "USER", "LOGNAME", "LANG", "LC_ALL", "LC_CTYPE", "TMPDIR", "TZ", "SHELL",
        ] {
            if let Some(value) = env::var_os(name) {
                command.env(name, value);
            }
        }
        command.env("PATH", executable_path());
        let mut secrets = super::redact::Credentials::default();
        secrets.parameter(program, false);
        let mut next_is_secret = false;
        if let Some(args) = config.get("args") {
            for arg in args.as_array().context("MCP args 需要数组")? {
                let arg = arg.as_str().context("MCP 命令参数需要字符串")?;
                command.arg(arg);
                if !matches!(arg, "" | "-y" | "--yes" | "--stdio" | "-m") {
                    if let Some((name, value)) = arg.split_once('=') {
                        secrets.parameter(arg, false);
                        secrets.parameter(value, super::redact::credential_name(name));
                        next_is_secret = false;
                    } else {
                        secrets.parameter(arg, next_is_secret);
                        next_is_secret =
                            arg.starts_with('-') && super::redact::credential_name(arg);
                    }
                } else {
                    next_is_secret = false;
                }
            }
        }
        if let Some(vars) = config.get("env") {
            for (key, value) in vars.as_object().context("MCP env 需要对象")? {
                ensure!(
                    !key.is_empty() && !key.contains(['=', '\0']),
                    "MCP 环境变量名称无效"
                );
                let value = value.as_str().context("MCP 环境变量需要字符串")?;
                command.env(key, value);
                secrets.parameter(value, super::redact::credential_name(key));
            }
        }
        if let Some(cwd) = config.get("cwd") {
            let cwd = cwd.as_str().context("MCP 工作目录需要字符串")?;
            command.current_dir(cwd);
            secrets.parameter(cwd, false);
        }
        // Make a separate group so package runners (npx/uvx) and their server can stop together.
        let mut child = command
            .process_group(0)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| match e.kind() {
                ErrorKind::NotFound => {
                    anyhow!("找不到本地 MCP 可执行程序或工作目录，请检查已导入的配置")
                }
                ErrorKind::PermissionDenied => anyhow!("没有权限启动本地 MCP 程序"),
                _ => anyhow!("无法启动本地 MCP 程序"),
            })?;
        let input = child.stdin.take().context("无法打开 MCP 标准输入")?;
        let output = child.stdout.take().context("无法打开 MCP 标准输出")?;
        Ok((
            Self {
                child,
                input: Some(input),
                output: BufReader::new(output),
                partial_line: Vec::new(),
                complete_write: true,
                late_probe: false,
            },
            Protocol::new(secrets),
        ))
    }

    pub(super) async fn send(&mut self, msg: &Value) -> Result<()> {
        ensure!(self.complete_write, "MCP 子进程连接已中断");
        let input = self.input.as_mut().context("MCP 子进程连接已关闭")?;
        let mut line = serde_json::to_vec(msg)?;
        ensure!(line.len() < MAX_BYTES, "MCP 请求大小超过上限");
        line.push(b'\n');
        // A cancellation during write_all must never append a notification to a partial JSON frame.
        self.complete_write = false;
        input
            .write_all(&line)
            .await
            .context("无法写入 MCP 子进程")?;
        input.flush().await.context("无法提交 MCP 子进程请求")?;
        self.complete_write = true;
        Ok(())
    }

    async fn read_frame(&mut self, budget: &mut Budget) -> Result<Value> {
        loop {
            let bytes = self
                .output
                .fill_buf()
                .await
                .context("无法读取 MCP 子进程响应")?;
            ensure!(!bytes.is_empty(), "MCP 子进程在返回结果前已关闭连接");
            let newline = bytes.iter().position(|b| *b == b'\n');
            let n = newline.map_or(bytes.len(), |i| i + 1);
            budget.bytes_left = budget
                .bytes_left
                .checked_sub(n)
                .context("MCP 响应大小超过上限")?;
            self.partial_line.extend_from_slice(&bytes[..n]);
            self.output.consume(n);
            if newline.is_some() {
                let frame = serde_json::from_slice(&self.partial_line)
                    .map_err(|_| anyhow!("MCP 子进程返回了无效的 JSON 消息"));
                self.partial_line.clear();
                return frame;
            }
        }
    }

    async fn receive(
        &mut self,
        id: u64,
        probe: bool,
        budget: &mut Budget,
        protocol: &Protocol,
    ) -> Result<Value> {
        loop {
            let frame = self.read_frame(budget).await?;
            if self.late_probe && frame["id"].as_u64() == Some(0) && frame.get("method").is_none() {
                self.late_probe = false;
                continue;
            }
            // Legacy stdio servers use implementation-specific pre-initialization errors.
            if probe
                && frame["jsonrpc"] == "2.0"
                && (frame["id"].is_null() || frame["id"].as_u64() == Some(id))
                && frame["error"]["code"]
                    .as_i64()
                    .is_some_and(|c| !matches!(c, -32022..=-32020))
            {
                return Ok(Value::Null);
            }
            match protocol.frame(frame, id)? {
                Frame::Result(value) => return Ok(value),
                Frame::Reply(reply) => {
                    ensure!(!protocol.is_modern(), "现代 MCP 子进程不能发起独立请求");
                    self.send(&reply).await?;
                }
                Frame::Notification => {}
            }
            tokio::task::yield_now().await;
        }
    }

    pub(super) async fn exchange(
        &mut self,
        msg: &Value,
        budget: &mut Budget,
        protocol: &Protocol,
    ) -> Result<Value> {
        self.send(msg).await?;
        let Some(id) = msg["id"].as_u64() else {
            return Ok(Value::Null);
        };
        if id == 0 && msg["method"] == "server/discover" {
            return match timeout(PROBE_TIMEOUT, self.receive(id, true, budget, protocol)).await {
                Ok(result) => result,
                Err(_) => {
                    // Some legacy stdio servers wait silently for initialize.
                    self.late_probe = true;
                    Ok(Value::Null)
                }
            };
        }
        self.receive(id, false, budget, protocol).await
    }

    async fn group_exited(&mut self, group: libc::pid_t, grace: Duration) -> bool {
        let wait = async {
            self.child.wait().await?;
            // A package runner may exit before the server it spawned has handled EOF.
            while unsafe { libc::killpg(group, 0) } == 0 {
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
            Ok::<_, std::io::Error>(())
        };
        matches!(timeout(grace, wait).await, Ok(Ok(())))
    }

    pub(super) async fn close(&mut self) {
        self.input.take();
        let Some(pid) = self.child.id() else { return };
        let group = pid as libc::pid_t; // process_group(0) makes the child's PID its PGID.
        if self.group_exited(group, EXIT_GRACE).await {
            return;
        }
        unsafe {
            libc::killpg(group, libc::SIGTERM);
        }
        if !self.group_exited(group, EXIT_GRACE).await {
            unsafe {
                libc::killpg(group, libc::SIGKILL);
            }
            let _ = self.group_exited(group, super::CLEANUP_TIMEOUT).await;
        }
    }
}
