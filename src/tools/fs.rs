//! Read, Write and Edit.

use super::{s, ToolCtx, ToolResult};
use serde_json::Value;
use std::fs;

const DEFAULT_LIMIT: usize = 2000;
const MAX_LINE_CHARS: usize = 2000;

pub fn read(ctx: &ToolCtx, input: &Value) -> ToolResult {
    let path = ctx.resolve(s(input, "file_path"));
    if path.is_dir() {
        return Err(format!(
            "{} is a directory; use Glob or Bash to list it",
            path.display()
        ));
    }
    let bytes = fs::read(&path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    if bytes.iter().take(8192).any(|b| *b == 0) {
        return Err(format!("{} looks like a binary file", path.display()));
    }
    let text = String::from_utf8_lossy(&bytes);
    let offset = input["offset"].as_u64().unwrap_or(1).max(1) as usize;
    let limit = input["limit"]
        .as_u64()
        .map_or(DEFAULT_LIMIT, |l| l.max(1) as usize);

    let mut out = String::new();
    let mut total = 0;
    for (i, line) in text.lines().enumerate() {
        total = i + 1;
        if total < offset || total >= offset + limit {
            continue;
        }
        let shown: String = line.chars().take(MAX_LINE_CHARS).collect();
        out.push_str(&format!("{total:>6}\t{shown}\n"));
    }
    ctx.mark_read(&path);

    if total == 0 {
        return Ok("<file is empty>".into());
    }
    if out.is_empty() {
        return Ok(format!(
            "<no lines in that range; the file has {total} lines>"
        ));
    }
    let last_shown = (offset + limit - 1).min(total);
    if last_shown < total {
        out.push_str(&format!(
            "… {} more lines; read further with offset={}\n",
            total - last_shown,
            last_shown + 1
        ));
    }
    Ok(out)
}

pub fn write(ctx: &ToolCtx, input: &Value) -> ToolResult {
    let path = ctx.resolve(s(input, "file_path"));
    let content = s(input, "content");
    let existed = path.exists();
    if existed && !ctx.was_read(&path) {
        return Err("This file already exists and has not been Read in this session. Read it first, then overwrite it (or use Edit).".into());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Cannot create {}: {e}", parent.display()))?;
    }
    fs::write(&path, content).map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
    ctx.mark_read(&path);
    Ok(format!(
        "{} {} ({} lines)",
        if existed { "Overwrote" } else { "Created" },
        path.display(),
        content.lines().count()
    ))
}

pub fn edit(ctx: &ToolCtx, input: &Value) -> ToolResult {
    let path = ctx.resolve(s(input, "file_path"));
    let (old, new) = (s(input, "old_string"), s(input, "new_string"));
    let all = input["replace_all"].as_bool().unwrap_or(false);
    if old.is_empty() {
        return Err("old_string must not be empty; use Write to create a file".into());
    }
    if old == new {
        return Err("old_string and new_string are identical; nothing to change".into());
    }
    if !ctx.was_read(&path) {
        return Err("Read the file in this session before editing it.".into());
    }
    let text =
        fs::read_to_string(&path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;

    // Files with Windows line endings: match the model's \n text against \r\n.
    let crlf = text.contains("\r\n") && !old.contains('\r');
    let (old, new) = if crlf {
        (old.replace('\n', "\r\n"), new.replace('\n', "\r\n"))
    } else {
        (old.to_string(), new.to_string())
    };

    let count = text.matches(old.as_str()).count();
    if count == 0 {
        return Err("old_string was not found in the file. Re-read the file and copy the text exactly, including whitespace.".into());
    }
    if count > 1 && !all {
        return Err(format!(
            "old_string occurs {count} times. Include more surrounding lines to make it unique, or set replace_all to true."
        ));
    }
    let updated = if all {
        text.replace(&old, &new)
    } else {
        text.replacen(&old, &new, 1)
    };
    fs::write(&path, updated).map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
    let n = if all { count } else { 1 };
    Ok(format!(
        "Edited {} ({n} replacement{})",
        path.display(),
        if n == 1 { "" } else { "s" }
    ))
}
