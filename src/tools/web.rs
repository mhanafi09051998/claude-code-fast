//! WebFetch: GET a URL and return readable text.

use super::{s, ToolResult};
use regex::Regex;
use serde_json::Value;
use std::time::Duration;

const MAX_CHARS: usize = 100_000;

pub async fn fetch(input: &Value) -> ToolResult {
    let url = s(input, "url").trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("url must start with http:// or https://".into());
    }
    let client = reqwest::Client::builder()
        .user_agent(concat!("claude-code-fast/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("fetch failed: {e}"))?;
    let status = resp.status();
    let ctype = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();
    let body = resp
        .text()
        .await
        .map_err(|e| format!("could not read body: {e}"))?;
    let text = if ctype.contains("html") {
        html_to_text(&body)
    } else {
        body
    };
    let mut text: String = text.chars().take(MAX_CHARS).collect();
    if text.len() >= MAX_CHARS {
        text.push_str("\n… [truncated]");
    }
    if !status.is_success() {
        return Err(format!("HTTP {status}\n{text}"));
    }
    Ok(format!("URL: {url}\nStatus: {status}\n\n{text}"))
}

fn html_to_text(html: &str) -> String {
    let strip_blocks = Regex::new(
        r"(?is)<(script|style|noscript|svg|head)\b.*?</(script|style|noscript|svg|head)>",
    )
    .unwrap();
    let breaks =
        Regex::new(r"(?i)<(br|/p|/div|/li|/tr|/h[1-6]|/section|/article|/pre)\s*/?>").unwrap();
    let bullets = Regex::new(r"(?i)<li\b[^>]*>").unwrap();
    let tags = Regex::new(r"(?s)<[^>]+>").unwrap();
    let blank = Regex::new(r"\n[ \t]*(\n[ \t]*)+").unwrap();

    let t = strip_blocks.replace_all(html, "");
    let t = breaks.replace_all(&t, "\n");
    let t = bullets.replace_all(&t, "\n- ");
    let t = tags.replace_all(&t, "");
    let t = t
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    blank.replace_all(t.trim(), "\n\n").into_owned()
}
