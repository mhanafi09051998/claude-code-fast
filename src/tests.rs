//! Unit tests for the parts that do not need the network.

use crate::history::{clean_after_fallback, repair_history};
use crate::stream::from_events;
use crate::tools::{self, ToolCtx};
use serde_json::{json, Value};
use std::sync::Arc;

fn temp_dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("ccf-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

async fn call(ctx: &Arc<ToolCtx>, name: &str, input: Value) -> tools::ToolResult {
    tools::execute(ctx.clone(), name.to_string(), input).await
}

#[tokio::test]
async fn write_read_edit_roundtrip() {
    let dir = temp_dir("fs");
    let ctx = Arc::new(ToolCtx::new(dir.clone()));
    call(
        &ctx,
        "Write",
        json!({"file_path": "a/b.txt", "content": "one\ntwo\ntwo\n"}),
    )
    .await
    .unwrap();

    let read = call(&ctx, "Read", json!({"file_path": "a/b.txt"}))
        .await
        .unwrap();
    assert!(read.contains("     1\tone"));

    let dup = call(
        &ctx,
        "Edit",
        json!({"file_path": "a/b.txt", "old_string": "two", "new_string": "2"}),
    )
    .await;
    assert!(dup.unwrap_err().contains("occurs 2 times"));

    call(&ctx, "Edit", json!({"file_path": "a/b.txt", "old_string": "two", "new_string": "2", "replace_all": true})).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("a/b.txt")).unwrap(),
        "one\n2\n2\n"
    );
}

#[tokio::test]
async fn edit_requires_read_and_handles_crlf() {
    let dir = temp_dir("crlf");
    std::fs::write(dir.join("w.txt"), "alpha\r\nbeta\r\n").unwrap();
    let ctx = Arc::new(ToolCtx::new(dir.clone()));
    let input =
        json!({"file_path": "w.txt", "old_string": "alpha\nbeta", "new_string": "gamma\ndelta"});
    assert!(call(&ctx, "Edit", input.clone()).await.is_err());
    call(&ctx, "Read", json!({"file_path": "w.txt"}))
        .await
        .unwrap();
    call(&ctx, "Edit", input).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("w.txt")).unwrap(),
        "gamma\r\ndelta\r\n"
    );
}

#[tokio::test]
async fn glob_and_grep() {
    let dir = temp_dir("search");
    std::fs::create_dir_all(dir.join("src/inner")).unwrap();
    std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(
        dir.join("src/inner/lib.rs"),
        "pub fn hello() {}\n// TODO later\n",
    )
    .unwrap();
    std::fs::write(dir.join("notes.md"), "todo: nothing\n").unwrap();
    let ctx = Arc::new(ToolCtx::new(dir.clone()));

    let g = call(&ctx, "Glob", json!({"pattern": "**/*.rs"}))
        .await
        .unwrap();
    assert_eq!(g.lines().count(), 2);
    let g = call(&ctx, "Glob", json!({"pattern": "*.md"}))
        .await
        .unwrap();
    assert!(g.ends_with("notes.md"));

    let files = call(
        &ctx,
        "Grep",
        json!({"pattern": "todo", "case_insensitive": true}),
    )
    .await
    .unwrap();
    assert_eq!(files.lines().count(), 2);
    let content = call(
        &ctx,
        "Grep",
        json!({"pattern": "TODO", "output_mode": "content", "glob": "*.rs"}),
    )
    .await
    .unwrap();
    assert!(content.contains(":2:// TODO later"), "{content}");
}

#[tokio::test]
async fn bash_runs_and_reports_exit_code() {
    let ctx = Arc::new(ToolCtx::new(std::env::temp_dir()));
    let ok = call(&ctx, "Bash", json!({"command": "echo hello"}))
        .await
        .unwrap();
    assert!(ok.contains("hello"));
    let err = call(&ctx, "Bash", json!({"command": "exit 3"}))
        .await
        .unwrap_err();
    assert!(err.starts_with("Exit code 3"), "{err}");
}

#[test]
fn validate_checks_required_and_types() {
    let defs = tools::definitions(&tools::Shell::Sh, Some("web_search_20260318"));
    assert!(tools::validate(&defs, "Read", &json!({"file_path": "x"})).is_ok());
    assert!(tools::validate(&defs, "Read", &json!({})).is_err());
    assert!(tools::validate(&defs, "Read", &json!({"file_path": 5})).is_err());
    assert!(tools::validate(&defs, "web_search", &json!({})).is_err());
    assert!(defs
        .as_array()
        .unwrap()
        .iter()
        .all(|d| d.get("input_schema").is_none() || d["eager_input_streaming"] == true));
}

#[test]
fn stream_rebuilds_blocks() {
    let events = vec![
        json!({"type": "message_start", "message": {"usage": {"input_tokens": 10, "cache_read_input_tokens": 5}}}),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": "", "signature": ""}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": "plan"}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "signature_delta", "signature": "sig"}}),
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": ""}}),
        json!({"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": "Hi "}}),
        json!({"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": "there"}}),
        json!({"type": "content_block_stop", "index": 1}),
        json!({"type": "content_block_start", "index": 2, "content_block": {"type": "tool_use", "id": "t1", "name": "Read", "input": {}}}),
        json!({"type": "content_block_delta", "index": 2, "delta": {"type": "input_json_delta", "partial_json": "{\"file_pa"}}),
        json!({"type": "content_block_delta", "index": 2, "delta": {"type": "input_json_delta", "partial_json": "th\": \"x\"}"}}),
        json!({"type": "content_block_stop", "index": 2}),
        json!({"type": "content_block_start", "index": 3, "content_block": {"type": "tool_use", "id": "t2", "name": "Read", "input": {}}}),
        json!({"type": "content_block_delta", "index": 3, "delta": {"type": "input_json_delta", "partial_json": "{\"file_path\": \"unterminated"}}),
        json!({"type": "content_block_stop", "index": 3}),
        json!({"type": "message_delta", "delta": {"stop_reason": "tool_use"}, "usage": {"output_tokens": 42}}),
        json!({"type": "message_stop"}),
    ];
    let turn = from_events(events).unwrap();
    assert_eq!(
        turn.content[0],
        json!({"type": "thinking", "thinking": "plan", "signature": "sig"})
    );
    assert_eq!(turn.content[1]["text"], "Hi there");
    assert_eq!(turn.content[2]["input"], json!({"file_path": "x"}));
    assert!(turn.invalid.contains_key("t2"));
    assert_eq!(turn.stop_reason.as_deref(), Some("tool_use"));
    assert_eq!(
        (turn.usage.input, turn.usage.output, turn.usage.cache_read),
        (10, 42, 5)
    );
}

#[test]
fn fallback_cleanup_keeps_text_and_boundary() {
    let content = vec![
        json!({"type": "thinking", "thinking": "", "signature": "s"}),
        json!({"type": "text", "text": "partial"}),
        json!({"type": "tool_use", "id": "a", "name": "Read", "input": {}}),
        json!({"type": "fallback", "from": {"model": "x"}, "to": {"model": "y"}}),
        json!({"type": "thinking", "thinking": "", "signature": "t"}),
        json!({"type": "text", "text": "rest"}),
    ];
    let cleaned = clean_after_fallback(content);
    let kinds: Vec<&str> = cleaned
        .iter()
        .map(|b| b["type"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["text", "fallback", "thinking", "text"]);
}

#[test]
fn interrupted_tool_calls_get_results() {
    let mut msgs = vec![
        json!({"role": "user", "content": "hi"}),
        json!({"role": "assistant", "content": [{"type": "tool_use", "id": "x1", "name": "Bash", "input": {}}]}),
    ];
    repair_history(&mut msgs);
    assert_eq!(msgs.len(), 3);
    assert_eq!(msgs[2]["content"][0]["tool_use_id"], "x1");
}
