//! Glob and Grep, both .gitignore-aware via the `ignore` crate.

use super::{s, ToolCtx, ToolResult};
use globset::{GlobBuilder, GlobMatcher};
use ignore::{DirEntry, WalkBuilder};
use regex::RegexBuilder;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const MAX_GLOB_RESULTS: usize = 200;

fn walker(root: &Path) -> impl Iterator<Item = DirEntry> {
    WalkBuilder::new(root)
        .hidden(false)
        .filter_entry(|e| e.file_name() != ".git" && e.file_name() != "node_modules")
        .build()
        .flatten()
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
}

fn matcher(pattern: &str) -> Result<GlobMatcher, String> {
    GlobBuilder::new(pattern)
        .literal_separator(true)
        .build()
        .map(|g| g.compile_matcher())
        .map_err(|e| format!("bad glob pattern: {e}"))
}

/// Match a path relative to `root`; a pattern without `/` also matches bare file names.
fn glob_hit(m: &GlobMatcher, pattern: &str, root: &Path, path: &Path) -> bool {
    let rel = path.strip_prefix(root).unwrap_or(path);
    let rel = rel.to_string_lossy().replace('\\', "/");
    m.is_match(&rel)
        || (!pattern.contains('/')
            && path
                .file_name()
                .is_some_and(|n| m.is_match(n.to_string_lossy().as_ref())))
}

fn root_of(ctx: &ToolCtx, input: &Value) -> PathBuf {
    match s(input, "path") {
        "" => ctx.cwd.clone(),
        p => ctx.resolve(p),
    }
}

pub fn glob(ctx: &ToolCtx, input: &Value) -> ToolResult {
    let pattern = s(input, "pattern");
    let root = root_of(ctx, input);
    let m = matcher(pattern)?;
    let mut hits: Vec<(SystemTime, PathBuf)> = walker(&root)
        .filter(|e| glob_hit(&m, pattern, &root, e.path()))
        .map(|e| {
            let t = e
                .metadata()
                .ok()
                .and_then(|md| md.modified().ok())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            (t, e.into_path())
        })
        .collect();
    if hits.is_empty() {
        return Ok("No files found".into());
    }
    hits.sort_by_key(|h| std::cmp::Reverse(h.0));
    let total = hits.len();
    let mut out: Vec<String> = hits
        .into_iter()
        .take(MAX_GLOB_RESULTS)
        .map(|(_, p)| p.display().to_string())
        .collect();
    if total > MAX_GLOB_RESULTS {
        out.push(format!(
            "… {} more files (narrow the pattern)",
            total - MAX_GLOB_RESULTS
        ));
    }
    Ok(out.join("\n"))
}

pub fn grep(ctx: &ToolCtx, input: &Value) -> ToolResult {
    let re = RegexBuilder::new(s(input, "pattern"))
        .case_insensitive(input["case_insensitive"].as_bool().unwrap_or(false))
        .build()
        .map_err(|e| format!("bad regex: {e}"))?;
    let root = root_of(ctx, input);
    let file_glob = match s(input, "glob") {
        "" => None,
        g => Some((matcher(g)?, g.to_string())),
    };
    let mode = match s(input, "output_mode") {
        "" => "files_with_matches",
        m => m,
    };
    let context = input["context"].as_u64().unwrap_or(0) as usize;
    let limit = input["head_limit"].as_u64().unwrap_or(250).max(1) as usize;

    let mut out: Vec<String> = Vec::new();
    let mut truncated = false;
    for entry in walker(&root) {
        let path = entry.path();
        if let Some((m, g)) = &file_glob {
            if !glob_hit(m, g, &root, path) {
                continue;
            }
        }
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        if bytes.iter().take(8192).any(|b| *b == 0) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        let lines: Vec<&str> = text.lines().collect();
        let matched: Vec<usize> = (0..lines.len())
            .filter(|&i| re.is_match(lines[i]))
            .collect();
        if matched.is_empty() {
            continue;
        }
        let shown = path.display();
        match mode {
            "count" => out.push(format!("{shown}:{}", matched.len())),
            "content" => {
                let mut last: Option<usize> = None;
                for &i in &matched {
                    let start = i.saturating_sub(context);
                    let end = (i + context).min(lines.len() - 1);
                    if let Some(l) = last {
                        if start > l + 1 {
                            out.push("--".into());
                        }
                    }
                    let from = last.map_or(start, |l| start.max(l + 1));
                    #[allow(clippy::needless_range_loop)]
                    for j in from..=end {
                        let sep = if matched.binary_search(&j).is_ok() {
                            ':'
                        } else {
                            '-'
                        };
                        let line: String = lines[j].chars().take(500).collect();
                        out.push(format!("{shown}{sep}{}{sep}{line}", j + 1));
                    }
                    last = Some(end);
                }
            }
            _ => out.push(shown.to_string()),
        }
        if out.len() >= limit {
            truncated = true;
            break;
        }
    }
    if out.is_empty() {
        return Ok("No matches found".into());
    }
    out.truncate(limit);
    if truncated {
        out.push(format!(
            "… results limited to {limit} lines (raise head_limit or narrow the search)"
        ));
    }
    Ok(out.join("\n"))
}
