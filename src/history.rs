//! Conversation-history helpers: tool results, repairs and fallback cleanup.

use serde_json::{json, Value};
use std::collections::HashSet;

pub fn tool_result(id: &str, text: &str, is_error: bool) -> Value {
    let text = if text.is_empty() { "(empty)" } else { text };
    json!({"type": "tool_result", "tool_use_id": id, "content": text, "is_error": is_error})
}

/// After an interrupted turn the history may end with tool calls that have no
/// results; answer them so the next request is valid.
pub fn repair_history(messages: &mut Vec<Value>) {
    let Some(last) = messages.last() else { return };
    if last["role"] != "assistant" {
        return;
    }
    let pending: Vec<Value> = last["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| b["type"] == "tool_use")
        .map(|b| {
            tool_result(
                b["id"].as_str().unwrap_or(""),
                "Interrupted by the user before this tool ran.",
                true,
            )
        })
        .collect();
    if !pending.is_empty() {
        messages.push(json!({"role": "user", "content": pending}));
    }
}

/// After a mid-output server-side fallback, blocks before the last `fallback`
/// block are echoed back only if they are text or paired server-tool blocks.
pub fn clean_after_fallback(content: Vec<Value>) -> Vec<Value> {
    let Some(boundary) = content.iter().rposition(|b| b["type"] == "fallback") else {
        return content;
    };
    let before = &content[..boundary];
    let answered: HashSet<&str> = before
        .iter()
        .filter_map(|b| b["tool_use_id"].as_str())
        .collect();
    let kept_ids: HashSet<String> = before
        .iter()
        .filter(|b| b["type"] == "server_tool_use")
        .filter_map(|b| b["id"].as_str())
        .filter(|id| answered.contains(id))
        .map(String::from)
        .collect();
    content
        .iter()
        .enumerate()
        .filter(|(i, b)| {
            *i >= boundary
                || b["type"] == "text"
                || (b["type"] == "server_tool_use"
                    && kept_ids.contains(b["id"].as_str().unwrap_or("")))
                || b["tool_use_id"]
                    .as_str()
                    .is_some_and(|id| kept_ids.contains(id))
        })
        .map(|(_, b)| b.clone())
        .collect()
}
