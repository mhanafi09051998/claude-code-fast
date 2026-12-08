//! Raw HTTP client for the Claude Messages API (there is no official Rust SDK).

use crate::config::{self, Auth, Config};
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::time::Duration;

const MAX_RETRIES: u32 = 4;

/// Build a streaming Messages request body.
pub fn build_body(cfg: &Config, system: &str, tools: &Value, messages: &[Value]) -> Value {
    let caps = config::caps(&cfg.model);
    let mut body = json!({
        "model": cfg.model,
        "max_tokens": cfg.max_tokens,
        "stream": true,
        // Top-level automatic prompt caching: caches the last cacheable block,
        // so each agent-loop iteration re-reads the growing prefix from cache.
        "cache_control": {"type": "ephemeral"},
        "system": [{"type": "text", "text": system}],
        "tools": tools,
        "messages": messages,
    });
    if caps.adaptive_thinking {
        body["thinking"] = json!({"type": "adaptive", "display": "summarized"});
    }
    if caps.effort {
        body["output_config"] = json!({"effort": cfg.effort});
    }
    if caps.fallbacks && cfg.fallback {
        body["fallbacks"] = json!("default");
    }
    body
}

fn betas(cfg: &Config) -> Vec<&'static str> {
    let mut b = Vec::new();
    if config::caps(&cfg.model).fallbacks && cfg.fallback {
        b.push("server-side-fallback-2026-07-01");
    }
    b
}

/// POST /v1/messages with retries on rate limits, overload and transient errors.
/// Returns the open streaming response.
pub async fn send(http: &reqwest::Client, cfg: &Config, body: &Value) -> Result<reqwest::Response> {
    let url = format!("{}/v1/messages", cfg.base_url);
    let betas = betas(cfg);
    let mut attempt = 0u32;
    loop {
        let mut req = http
            .post(&url)
            .header("anthropic-version", config::API_VERSION)
            .header("content-type", "application/json")
            .json(body);
        req = match &cfg.auth {
            Auth::ApiKey(k) => req.header("x-api-key", k),
            Auth::Bearer(t) => req.bearer_auth(t),
        };
        if !betas.is_empty() {
            req = req.header("anthropic-beta", betas.join(","));
        }

        match req.send().await {
            Ok(resp) if resp.status().is_success() => return Ok(resp),
            Ok(resp) => {
                let status = resp.status().as_u16();
                let retry_after = resp
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.parse::<f64>().ok());
                let text = resp.text().await.unwrap_or_default();
                let retryable = matches!(status, 408 | 409 | 429 | 500..=599);
                if retryable && attempt < MAX_RETRIES {
                    let wait = backoff(attempt, retry_after);
                    crate::ui::warn(&format!(
                        "API returned {status}; retrying in {:.1}s ({}/{MAX_RETRIES})",
                        wait.as_secs_f64(),
                        attempt + 1
                    ));
                    tokio::time::sleep(wait).await;
                    attempt += 1;
                    continue;
                }
                bail!("API error {status}: {}", error_message(&text));
            }
            Err(e)
                if attempt < MAX_RETRIES
                    && (e.is_connect() || e.is_timeout() || e.is_request()) =>
            {
                let wait = backoff(attempt, None);
                crate::ui::warn(&format!(
                    "Network error ({e}); retrying in {:.1}s",
                    wait.as_secs_f64()
                ));
                tokio::time::sleep(wait).await;
                attempt += 1;
            }
            Err(e) => return Err(anyhow!(e).context("request to the Claude API failed")),
        }
    }
}

fn backoff(attempt: u32, retry_after: Option<f64>) -> Duration {
    let secs = retry_after.unwrap_or_else(|| (0.5 * 2f64.powi(attempt as i32)).min(16.0));
    Duration::from_secs_f64(secs.clamp(0.1, 60.0))
}

/// Pull `error.message` out of an API error body, falling back to the raw text.
pub fn error_message(text: &str) -> String {
    serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|v| {
            let e = &v["error"];
            let msg = e["message"].as_str()?;
            Some(match e["type"].as_str() {
                Some(t) => format!("{t}: {msg}"),
                None => msg.to_string(),
            })
        })
        .unwrap_or_else(|| text.chars().take(500).collect())
}
