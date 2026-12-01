use anyhow::{Context, Result, bail, ensure};
use std::{
    io::{Read, Seek, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

pub const NAME: &str = "Qwen3-4B-Instruct-2507";

fn resources() -> Option<PathBuf> {
    let dir = if let Some(dir) = std::env::var_os("AF_PICK_LOCAL_MODEL_DIR") {
        PathBuf::from(dir)
    } else {
        std::env::current_exe()
            .ok()?
            .parent()?
            .parent()?
            .join("Resources/AIModel")
    };
    (dir.join("qwen.gguf").is_file() && dir.join("runtime/llama-completion").is_file())
        .then_some(dir)
}

pub fn available() -> bool {
    resources().is_some()
}

// A local inference owns its child and never opens a listening port. The private
// temporary file keeps the user's text out of process arguments and shell history.
struct Inference(Child);
impl Drop for Inference {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

pub fn complete(
    instructions: &str,
    request: &str,
    check: &dyn Fn() -> Result<()>,
) -> Result<String> {
    let dir = resources().context("此桌面包缺少本地模型，请在连接设置选择模型服务")?;
    let input = tempfile::tempfile()?;
    let mut prompt = &input;
    // Escape ChatML role delimiters inside the user message.
    write!(
        prompt,
        "<|im_start|>system\n{instructions}<|im_end|>\n<|im_start|>user\n{}<|im_end|>\n<|im_start|>assistant\n",
        request.replace("<|", "＜|")
    )?;
    prompt.rewind()?;
    let mut output = tempfile::tempfile()?;
    check()?;
    let mut task = Inference(
        Command::new(dir.join("runtime/llama-completion"))
            .arg("-m")
            .arg(dir.join("qwen.gguf"))
            .args([
                "--offline",
                "--no-conversation",
                "--no-display-prompt",
                "--no-warmup",
                "--no-escape",
                "--color",
                "off",
                "--temp",
                "0",
                "--seed",
                "42",
                "-n",
                "1536",
                "-c",
                "8192",
                "--grammar",
                include_str!("plan.gbnf"),
                "-f",
                "/dev/stdin",
            ])
            .stdin(Stdio::from(input))
            .stdout(Stdio::from(output.try_clone()?))
            .stderr(Stdio::null())
            .spawn()
            .context("无法启动内置千问模型")?,
    );
    let start = Instant::now();
    loop {
        if let Some(status) = task.0.try_wait()? {
            ensure!(status.success(), "本地模型推理未完成，请重试或更换模型服务");
            break;
        }
        check()?;
        if start.elapsed() > Duration::from_secs(120) {
            bail!("本地模型解析超时，请简化条件或更换模型服务");
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    ensure!(
        output.metadata()?.len() <= 96 * 1024,
        "模型输出超出可解析大小"
    );
    output.rewind()?;
    let mut answer = String::new();
    output.read_to_string(&mut answer)?;
    let answer = answer.trim();
    Ok(answer
        .strip_suffix("[end of text]")
        .unwrap_or(answer)
        .trim()
        .to_string())
}
