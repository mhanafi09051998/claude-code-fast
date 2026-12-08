//! Shell command execution with timeout.

use super::{s, ToolCtx, ToolResult};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

const MAX_OUTPUT_CHARS: usize = 30_000;

#[derive(Clone, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum Shell {
    Bash(PathBuf),
    PowerShell,
    Sh,
}

impl Shell {
    /// Git Bash on Windows when installed (POSIX syntax), else PowerShell;
    /// bash or sh elsewhere. `CCF_SHELL` overrides with a bash-compatible path.
    pub fn detect() -> Shell {
        if let Ok(p) = std::env::var("CCF_SHELL") {
            if !p.is_empty() {
                return Shell::Bash(PathBuf::from(p));
            }
        }
        if cfg!(windows) {
            let candidates = [
                r"C:\Program Files\Git\bin\bash.exe",
                r"C:\Program Files (x86)\Git\bin\bash.exe",
            ];
            for c in candidates {
                if Path::new(c).exists() {
                    return Shell::Bash(PathBuf::from(c));
                }
            }
            return Shell::PowerShell;
        }
        if Path::new("/bin/bash").exists() || Path::new("/usr/bin/bash").exists() {
            Shell::Bash(PathBuf::from("bash"))
        } else {
            Shell::Sh
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Shell::Bash(p) if cfg!(windows) => format!(
                "Git Bash ({}) - use POSIX syntax and forward slashes",
                p.display()
            ),
            Shell::Bash(_) => "bash".into(),
            Shell::PowerShell => "Windows PowerShell - use PowerShell syntax".into(),
            Shell::Sh => "POSIX sh".into(),
        }
    }

    fn command(&self, script: &str) -> Command {
        match self {
            Shell::Bash(p) => {
                let mut c = Command::new(p);
                c.arg("-c").arg(script);
                c
            }
            Shell::PowerShell => {
                let mut c = Command::new("powershell");
                c.args(["-NoProfile", "-NonInteractive", "-Command", script]);
                c
            }
            Shell::Sh => {
                let mut c = Command::new("sh");
                c.arg("-c").arg(script);
                c
            }
        }
    }
}

pub async fn run(ctx: &ToolCtx, input: &Value) -> ToolResult {
    let script = s(input, "command");
    if script.trim().is_empty() {
        return Err("command is empty".into());
    }
    let timeout_ms = input["timeout"]
        .as_u64()
        .unwrap_or(120_000)
        .clamp(1_000, 600_000);
    let mut cmd = ctx.shell.command(script);
    cmd.current_dir(&ctx.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = cmd
        .spawn()
        .map_err(|e| format!("could not start the shell: {e}"))?;

    let out =
        match tokio::time::timeout(Duration::from_millis(timeout_ms), child.wait_with_output())
            .await
        {
            Err(_) => {
                return Err(format!(
                    "Command timed out after {timeout_ms} ms and was killed"
                ))
            }
            Ok(Err(e)) => return Err(format!("command failed: {e}")),
            Ok(Ok(out)) => out,
        };

    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr);
    if !stderr.trim().is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&stderr);
    }
    let text = truncate_middle(text.trim_end(), MAX_OUTPUT_CHARS);
    if out.status.success() {
        Ok(if text.is_empty() {
            "(no output)".into()
        } else {
            text
        })
    } else {
        let code = out.status.code().map_or("signal".into(), |c| c.to_string());
        Err(format!("Exit code {code}\n{text}"))
    }
}

/// Keep the start and end of long output, where errors and summaries usually are.
fn truncate_middle(t: &str, max: usize) -> String {
    let n = t.chars().count();
    if n <= max {
        return t.to_string();
    }
    let half = max / 2;
    let head: String = t.chars().take(half).collect();
    let tail: String = t.chars().skip(n - half).collect();
    format!("{head}\n\n… [{} characters omitted] …\n\n{tail}", n - max)
}
