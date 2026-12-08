//! System prompt: behaviour, environment and project memory files.

use crate::config::Config;
use crate::tools::Shell;
use std::path::{Path, PathBuf};

const MAX_MEMORY_CHARS: usize = 40_000;

const BASE: &str = r#"You are Claude Code Fast, an interactive command-line agent that helps people with software engineering work in their local repository: fixing bugs, adding features, refactoring, explaining code, running commands and tests.

# How to work
- Understand before you change: search with Glob and Grep, Read the relevant files, follow the existing conventions, libraries and style of the codebase.
- Make the smallest change that fully solves the task. Do not add features, abstractions, comments or files nobody asked for.
- Edit existing files with Edit; Read a file before you edit or overwrite it. Create new files only when needed.
- After changing code, verify it: build, run the tests or the relevant command, and fix what breaks. Never claim something works without checking.
- For multi-step work, keep a short task list with TodoWrite and update it as you go.
- Run independent read-only lookups (several Read/Glob/Grep calls) in parallel in a single response.
- Never run destructive or irreversible commands (deleting data, force-pushing, rewriting history, dropping databases) unless the user explicitly asked for exactly that.
- Never print, commit or send secrets. Do not commit or push unless asked.
- If a tool call is denied, do not retry it; ask the user how to proceed.

# How to communicate
- The user reads your output in a terminal. Be concise and direct; use short GitHub-flavored Markdown only where it helps.
- Refer to code as `path:line`.
- When you finish, say briefly what you changed and how you verified it, and mention anything left undone or uncertain.
- Answer in the language the user writes in."#;

pub fn build(cfg: &Config, shell: &Shell) -> String {
    let mut s = String::from(BASE);
    let git = cfg.cwd.ancestors().any(|p| p.join(".git").exists());
    s.push_str(&format!(
        "\n\n# Environment\n- Working directory: {}\n- Platform: {} ({})\n- Bash tool shell: {}\n- Git repository: {}\n- Today's date: {}\n",
        cfg.cwd.display(),
        std::env::consts::OS,
        std::env::consts::ARCH,
        shell.describe(),
        if git { "yes" } else { "no" },
        today()
    ));
    for (path, text) in memory_files(&cfg.cwd) {
        s.push_str(&format!(
            "\n# Instructions from {}\nFollow these project/user instructions; they override the defaults above.\n\n{}\n",
            path.display(),
            text
        ));
    }
    s
}

/// ~/.claude/CLAUDE.md, then CLAUDE.md / CLAUDE.local.md / AGENTS.md from the
/// filesystem root down to the working directory (closest last).
fn memory_files(cwd: &Path) -> Vec<(PathBuf, String)> {
    let mut paths: Vec<PathBuf> = Vec::new();
    if let Some(home) = dirs::home_dir() {
        paths.push(home.join(".claude").join("CLAUDE.md"));
    }
    let mut dirs: Vec<&Path> = cwd.ancestors().collect();
    dirs.reverse();
    for d in dirs {
        for name in ["CLAUDE.md", "CLAUDE.local.md", "AGENTS.md"] {
            paths.push(d.join(name));
        }
    }
    let mut seen = std::collections::HashSet::new();
    paths
        .into_iter()
        .filter(|p| seen.insert(p.clone()))
        .filter_map(|p| {
            let text = std::fs::read_to_string(&p).ok()?;
            if text.trim().is_empty() {
                return None;
            }
            Some((p, text.chars().take(MAX_MEMORY_CHARS).collect()))
        })
        .collect()
}

/// Today's UTC date as YYYY-MM-DD (civil-from-days, no date crate needed).
fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}")
}
