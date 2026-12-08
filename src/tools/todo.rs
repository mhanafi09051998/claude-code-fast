//! TodoWrite: the model's visible task list.

use super::{ToolCtx, ToolResult};
use serde_json::Value;

pub fn write(ctx: &ToolCtx, input: &Value) -> ToolResult {
    let todos = input["todos"].as_array().ok_or("todos must be an array")?;
    for (i, t) in todos.iter().enumerate() {
        if t["content"].as_str().is_none_or(|c| c.trim().is_empty()) {
            return Err(format!("todo {} has no content", i + 1));
        }
        if !matches!(
            t["status"].as_str(),
            Some("pending" | "in_progress" | "completed")
        ) {
            return Err(format!("todo {} has an invalid status", i + 1));
        }
    }
    *ctx.todos.lock().unwrap() = todos.clone();
    Ok(format!("Task list updated.\n{}", format(todos)))
}

pub fn format(todos: &[Value]) -> String {
    if todos.is_empty() {
        return "(no tasks)".into();
    }
    todos
        .iter()
        .map(|t| {
            let mark = match t["status"].as_str() {
                Some("completed") => "[x]",
                Some("in_progress") => "[>]",
                _ => "[ ]",
            };
            format!("{mark} {}", t["content"].as_str().unwrap_or(""))
        })
        .collect::<Vec<_>>()
        .join("\n")
}
