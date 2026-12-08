//! Client-side tools the model can call, their schemas and dispatch.

pub mod bash;
mod fs;
mod search;
mod todo;
mod web;

pub use bash::Shell;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub type ToolResult = Result<String, String>;

/// State shared by all tool calls in a session.
pub struct ToolCtx {
    pub cwd: PathBuf,
    pub shell: Shell,
    read_files: Mutex<HashSet<PathBuf>>,
    pub todos: Mutex<Vec<Value>>,
}

impl ToolCtx {
    pub fn new(cwd: PathBuf) -> Self {
        Self {
            cwd,
            shell: Shell::detect(),
            read_files: Mutex::new(HashSet::new()),
            todos: Mutex::new(Vec::new()),
        }
    }

    pub fn resolve(&self, p: &str) -> PathBuf {
        let path = Path::new(p);
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.cwd.join(path)
        }
    }

    fn key(p: &Path) -> PathBuf {
        std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
    }

    pub fn mark_read(&self, p: &Path) {
        self.read_files.lock().unwrap().insert(Self::key(p));
    }

    pub fn was_read(&self, p: &Path) -> bool {
        self.read_files.lock().unwrap().contains(&Self::key(p))
    }
}

/// String parameter helper.
pub fn s<'a>(input: &'a Value, key: &str) -> &'a str {
    input[key].as_str().unwrap_or("")
}

fn tool(name: &str, description: &str, schema: Value) -> Value {
    json!({
        "name": name,
        "description": description,
        "input_schema": schema,
        // Stream large inputs (file bodies) as they are generated; inputs are
        // validated client-side in `validate` before anything runs.
        "eager_input_streaming": true,
    })
}

/// Tool definitions in a fixed order, so the prompt-cache prefix stays stable.
pub fn definitions(shell: &Shell, web_search_tool: Option<&str>) -> Value {
    let mut defs = vec![
        tool("Read", "Read a text file. Returns lines numbered like `cat -n`. Reads up to 2000 lines by default; use offset (1-based line) and limit for large files. Always Read a file before editing or overwriting it.",
            json!({"type": "object", "properties": {
                "file_path": {"type": "string", "description": "Absolute path, or relative to the working directory"},
                "offset": {"type": "integer", "description": "First line to read (1-based)"},
                "limit": {"type": "integer", "description": "Number of lines to read"}},
              "required": ["file_path"]})),
        tool("Write", "Create a file or overwrite it with new content. Parent directories are created. An existing file must have been Read first. Prefer Edit for changes to existing files.",
            json!({"type": "object", "properties": {
                "file_path": {"type": "string"},
                "content": {"type": "string", "description": "The full file content"}},
              "required": ["file_path", "content"]})),
        tool("Edit", "Replace exact text in a file. old_string must match the file exactly (including indentation) and be unique unless replace_all is true. The file must have been Read first.",
            json!({"type": "object", "properties": {
                "file_path": {"type": "string"},
                "old_string": {"type": "string"},
                "new_string": {"type": "string"},
                "replace_all": {"type": "boolean", "description": "Replace every occurrence"}},
              "required": ["file_path", "old_string", "new_string"]})),
        tool("Glob", "Find files by glob pattern such as `**/*.rs` or `src/**/*.ts`. Respects .gitignore. Results are sorted by modification time, newest first.",
            json!({"type": "object", "properties": {
                "pattern": {"type": "string"},
                "path": {"type": "string", "description": "Directory to search (default: working directory)"}},
              "required": ["pattern"]})),
        tool("Grep", "Search file contents with a regular expression (Rust regex syntax). Respects .gitignore. output_mode: files_with_matches (default), content (matching lines with line numbers), or count.",
            json!({"type": "object", "properties": {
                "pattern": {"type": "string"},
                "path": {"type": "string", "description": "File or directory (default: working directory)"},
                "glob": {"type": "string", "description": "Only search files matching this glob, e.g. `*.rs`"},
                "output_mode": {"type": "string", "enum": ["files_with_matches", "content", "count"]},
                "case_insensitive": {"type": "boolean"},
                "context": {"type": "integer", "description": "Lines of context around each match (content mode)"},
                "head_limit": {"type": "integer", "description": "Maximum result lines (default 250)"}},
              "required": ["pattern"]})),
        tool("Bash", &format!("Run a shell command in the working directory using {}. Each call starts a fresh shell in the working directory. Default timeout 120000 ms, maximum 600000. Output is truncated at 30000 characters. Prefer Read/Glob/Grep/Edit over shell equivalents.", shell.describe()),
            json!({"type": "object", "properties": {
                "command": {"type": "string"},
                "timeout": {"type": "integer", "description": "Timeout in milliseconds"},
                "description": {"type": "string", "description": "Five to ten words on what the command does"}},
              "required": ["command"]})),
        tool("WebFetch", "Fetch a URL over HTTP(S) and return its content as text (HTML is converted to plain text). Up to 100000 characters.",
            json!({"type": "object", "properties": {"url": {"type": "string"}}, "required": ["url"]})),
        tool("TodoWrite", "Replace the session's task list. Use it for multi-step work: keep exactly one task in_progress and mark tasks completed as soon as they are done.",
            json!({"type": "object", "properties": {
                "todos": {"type": "array", "items": {"type": "object", "properties": {
                    "content": {"type": "string"},
                    "status": {"type": "string", "enum": ["pending", "in_progress", "completed"]}},
                  "required": ["content", "status"]}}},
              "required": ["todos"]})),
    ];
    if let Some(t) = web_search_tool {
        defs.push(json!({"type": t, "name": "web_search", "max_uses": 5}));
    }
    Value::Array(defs)
}

/// Tools that never change anything and can run concurrently.
pub fn parallel_safe(name: &str) -> bool {
    matches!(name, "Read" | "Glob" | "Grep")
}

/// Tools that ask the user before running (unless allowed).
pub fn needs_permission(name: &str) -> bool {
    matches!(name, "Write" | "Edit" | "Bash" | "WebFetch")
}

/// Check a parsed input against the tool's JSON schema (required keys and types).
pub fn validate(defs: &Value, name: &str, input: &Value) -> Result<(), String> {
    let def = defs
        .as_array()
        .and_then(|a| {
            a.iter()
                .find(|d| d["name"] == name && d.get("input_schema").is_some())
        })
        .ok_or_else(|| format!("Unknown tool: {name}"))?;
    let schema = &def["input_schema"];
    let obj = input
        .as_object()
        .ok_or("tool input must be a JSON object")?;
    for r in schema["required"].as_array().into_iter().flatten() {
        let k = r.as_str().unwrap_or("");
        if !obj.contains_key(k) {
            return Err(format!("missing required parameter `{k}`"));
        }
    }
    if let Some(props) = schema["properties"].as_object() {
        for (k, v) in obj {
            let Some(t) = props.get(k).and_then(|p| p["type"].as_str()) else {
                continue;
            };
            let ok = match t {
                "string" => v.is_string(),
                "integer" => v.is_i64() || v.is_u64(),
                "number" => v.is_number(),
                "boolean" => v.is_boolean(),
                "array" => v.is_array(),
                "object" => v.is_object(),
                _ => true,
            };
            if !ok {
                return Err(format!("parameter `{k}` must be of type {t}"));
            }
        }
    }
    Ok(())
}

/// One-line description of a call for the transcript.
pub fn summarize(name: &str, input: &Value) -> String {
    let short = |t: &str| {
        let one = t.lines().next().unwrap_or("");
        let cut: String = one.chars().take(90).collect();
        if cut.len() < t.len() {
            format!("{cut}…")
        } else {
            cut
        }
    };
    match name {
        "Read" | "Write" | "Edit" => s(input, "file_path").to_string(),
        "Bash" => short(s(input, "command")),
        "Glob" | "Grep" => short(s(input, "pattern")),
        "WebFetch" => s(input, "url").to_string(),
        "TodoWrite" => format!("{} tasks", input["todos"].as_array().map_or(0, |a| a.len())),
        _ => String::new(),
    }
}

/// What the user sees when asked for permission.
pub fn preview(name: &str, input: &Value) -> String {
    let clip = |t: &str, n: usize| t.lines().take(n).collect::<Vec<_>>().join("\n");
    match name {
        "Bash" => format!("$ {}", s(input, "command")),
        "Write" => format!(
            "{} ({} lines)\n{}",
            s(input, "file_path"),
            s(input, "content").lines().count(),
            clip(s(input, "content"), 12)
        ),
        "Edit" => {
            let minus: Vec<String> = s(input, "old_string")
                .lines()
                .take(12)
                .map(|l| format!("- {l}"))
                .collect();
            let plus: Vec<String> = s(input, "new_string")
                .lines()
                .take(12)
                .map(|l| format!("+ {l}"))
                .collect();
            format!(
                "{}\n{}\n{}",
                s(input, "file_path"),
                minus.join("\n"),
                plus.join("\n")
            )
        }
        "WebFetch" => s(input, "url").to_string(),
        _ => summarize(name, input),
    }
}

/// Run a tool. Blocking filesystem tools run on the blocking thread pool so
/// several of them can work at once.
pub async fn execute(ctx: Arc<ToolCtx>, name: String, input: Value) -> ToolResult {
    let blocking = |f: fn(&ToolCtx, &Value) -> ToolResult| {
        let ctx = ctx.clone();
        let input = input.clone();
        tokio::task::spawn_blocking(move || f(&ctx, &input))
    };
    let joined = match name.as_str() {
        "Read" => blocking(fs::read).await,
        "Write" => blocking(fs::write).await,
        "Edit" => blocking(fs::edit).await,
        "Glob" => blocking(search::glob).await,
        "Grep" => blocking(search::grep).await,
        "TodoWrite" => blocking(todo::write).await,
        "Bash" => return bash::run(&ctx, &input).await,
        "WebFetch" => return web::fetch(&input).await,
        _ => return Err(format!("Unknown tool: {name}")),
    };
    joined.unwrap_or_else(|e| Err(format!("tool crashed: {e}")))
}

/// Render the todo list for display.
pub fn format_todos(todos: &[Value]) -> String {
    todo::format(todos)
}
