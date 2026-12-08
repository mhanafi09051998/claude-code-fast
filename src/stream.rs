//! Server-sent events parser that rebuilds the assistant message from the stream.

use crate::api;
use crate::ui::Printer;
use anyhow::{bail, Result};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Default, Clone, Copy, Debug)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl Usage {
    pub fn add(&mut self, o: &Usage) {
        self.input += o.input;
        self.output += o.output;
        self.cache_read += o.cache_read;
        self.cache_write += o.cache_write;
    }

    fn absorb(&mut self, u: &Value) {
        let get = |k: &str| u[k].as_u64();
        if let Some(v) = get("input_tokens") {
            self.input = v;
        }
        if let Some(v) = get("output_tokens") {
            self.output = v;
        }
        if let Some(v) = get("cache_read_input_tokens") {
            self.cache_read = v;
        }
        if let Some(v) = get("cache_creation_input_tokens") {
            self.cache_write = v;
        }
    }
}

/// One finished model response.
pub struct Turn {
    /// Content blocks exactly as the API produced them (echoed back unchanged).
    pub content: Vec<Value>,
    pub stop_reason: Option<String>,
    pub usage: Usage,
    /// tool_use id -> raw input text that was not valid JSON.
    pub invalid: HashMap<String, String>,
}

/// Read the whole SSE stream, printing text and thinking as they arrive.
pub async fn consume(resp: reqwest::Response, printer: &mut Printer) -> Result<Turn> {
    let mut bytes = resp.bytes_stream();
    let mut buf: Vec<u8> = Vec::new();
    let mut st = State::default();

    while let Some(chunk) = bytes.next().await {
        buf.extend(chunk?.iter().filter(|b| **b != b'\r'));
        while let Some(pos) = buf.windows(2).position(|w| w == b"\n\n") {
            let raw: Vec<u8> = buf.drain(..pos + 2).collect();
            let text = String::from_utf8_lossy(&raw);
            let data: String = text
                .lines()
                .filter_map(|l| l.strip_prefix("data:"))
                .map(|d| d.trim_start())
                .collect::<Vec<_>>()
                .join("\n");
            if data.is_empty() {
                continue;
            }
            let event: Value = serde_json::from_str(&data)?;
            if st.handle(event, printer)? {
                return Ok(st.finish());
            }
        }
    }
    if st.blocks.is_empty() && st.stop_reason.is_none() {
        bail!("the stream ended before any content arrived");
    }
    Ok(st.finish())
}

#[derive(Default)]
struct State {
    blocks: Vec<Option<Value>>,
    partial_json: HashMap<usize, String>,
    stop_reason: Option<String>,
    usage: Usage,
    invalid: HashMap<String, String>,
}

impl State {
    /// Returns true on message_stop.
    fn handle(&mut self, ev: Value, printer: &mut Printer) -> Result<bool> {
        match ev["type"].as_str().unwrap_or("") {
            "message_start" => self.usage.absorb(&ev["message"]["usage"]),
            "content_block_start" => {
                let i = ev["index"].as_u64().unwrap_or(0) as usize;
                let mut block = ev["content_block"].clone();
                if self.blocks.len() <= i {
                    self.blocks.resize(i + 1, None);
                }
                if block["type"] == "tool_use" {
                    block["input"] = json!({});
                    self.partial_json.insert(i, String::new());
                }
                if block["type"] == "server_tool_use" {
                    printer.server_tool(block["name"].as_str().unwrap_or("server tool"));
                }
                self.blocks[i] = Some(block);
            }
            "content_block_delta" => self.delta(&ev, printer),
            "content_block_stop" => {
                let i = ev["index"].as_u64().unwrap_or(0) as usize;
                if let Some(raw) = self.partial_json.remove(&i) {
                    if let Some(Some(block)) = self.blocks.get_mut(i) {
                        let parsed = if raw.trim().is_empty() {
                            Ok(json!({}))
                        } else {
                            serde_json::from_str::<Value>(&raw)
                        };
                        match parsed {
                            Ok(v) if v.is_object() => block["input"] = v,
                            _ => {
                                let id = block["id"].as_str().unwrap_or("").to_string();
                                self.invalid.insert(id, raw);
                            }
                        }
                    }
                }
                printer.end_block();
            }
            "message_delta" => {
                if let Some(r) = ev["delta"]["stop_reason"].as_str() {
                    self.stop_reason = Some(r.to_string());
                }
                self.usage.absorb(&ev["usage"]);
            }
            "message_stop" => return Ok(true),
            "error" => bail!("stream error: {}", api::error_message(&ev.to_string())),
            _ => {} // ping and unknown events
        }
        Ok(false)
    }

    fn delta(&mut self, ev: &Value, printer: &mut Printer) {
        let i = ev["index"].as_u64().unwrap_or(0) as usize;
        let d = &ev["delta"];
        let Some(Some(block)) = self.blocks.get_mut(i) else {
            return;
        };
        match d["type"].as_str().unwrap_or("") {
            "text_delta" => {
                let t = d["text"].as_str().unwrap_or("");
                append(block, "text", t);
                printer.text(t);
            }
            "thinking_delta" => {
                let t = d["thinking"].as_str().unwrap_or("");
                append(block, "thinking", t);
                printer.thinking(t);
            }
            "signature_delta" => {
                block["signature"] = d["signature"].clone();
            }
            "input_json_delta" => {
                if let Some(p) = self.partial_json.get_mut(&i) {
                    p.push_str(d["partial_json"].as_str().unwrap_or(""));
                }
            }
            "citations_delta" => {
                if !block["citations"].is_array() {
                    block["citations"] = json!([]);
                }
                if let Some(arr) = block["citations"].as_array_mut() {
                    arr.push(d["citation"].clone());
                }
            }
            _ => {}
        }
    }

    fn finish(self) -> Turn {
        Turn {
            content: self.blocks.into_iter().flatten().collect(),
            stop_reason: self.stop_reason,
            usage: self.usage,
            invalid: self.invalid,
        }
    }
}

fn append(block: &mut Value, key: &str, s: &str) {
    match &mut block[key] {
        Value::String(cur) => cur.push_str(s),
        other => *other = Value::String(s.to_string()),
    }
}

/// Build a turn from already-parsed events (used by tests).
#[cfg(test)]
pub(crate) fn from_events(events: Vec<Value>) -> Result<Turn> {
    let mut st = State::default();
    let mut printer = Printer::silent();
    for ev in events {
        if st.handle(ev, &mut printer)? {
            break;
        }
    }
    Ok(st.finish())
}
