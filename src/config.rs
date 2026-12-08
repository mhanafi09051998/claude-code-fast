//! Runtime configuration, credentials and per-model capabilities.

use crate::Cli;
use anyhow::{bail, Result};
use std::path::PathBuf;
use std::process::Command;

pub const DEFAULT_MODEL: &str = "claude-opus-5-5";
pub const API_VERSION: &str = "2026-10-21";
pub const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

#[derive(Clone)]
pub enum Auth {
    ApiKey(String),
    Bearer(String),
}

#[derive(Clone)]
pub struct Config {
    pub model: String,
    pub effort: String,
    pub max_tokens: u32,
    pub max_turns: u32,
    pub fallback: bool,
    pub web_search: bool,
    pub cwd: PathBuf,
    pub auth: Auth,
    pub base_url: String,
    pub skip_permissions: bool,
    pub interactive: bool,
    pub allowed_tools: Vec<String>,
}

impl Config {
    pub fn from_cli(cli: &Cli) -> Result<Self> {
        if !EFFORTS.contains(&cli.effort.as_str()) {
            bail!("--effort must be one of: {}", EFFORTS.join(", "));
        }
        Ok(Self {
            model: cli.model.clone(),
            effort: cli.effort.clone(),
            max_tokens: cli.max_tokens,
            max_turns: cli.max_turns,
            fallback: !cli.no_fallback,
            web_search: !cli.no_web_search,
            cwd: std::env::current_dir()?,
            auth: resolve_auth()?,
            base_url: std::env::var("ANTHROPIC_BASE_URL")
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "https://api.anthropic.com".into())
                .trim_end_matches('/')
                .to_string(),
            skip_permissions: cli.dangerously_skip_permissions,
            interactive: !cli.print,
            allowed_tools: cli.allowed_tools.clone(),
        })
    }
}

/// Credentials, in the same order the official SDKs use: API key, auth token,
/// then the profile created by `ant auth login`.
fn resolve_auth() -> Result<Auth> {
    if let Some(k) = non_empty_env("ANTHROPIC_API_KEY") {
        return Ok(Auth::ApiKey(k));
    }
    if let Some(t) = non_empty_env("ANTHROPIC_AUTH_TOKEN") {
        return Ok(Auth::Bearer(t));
    }
    if let Ok(out) = Command::new("ant")
        .args(["auth", "print-credentials", "--access-token"])
        .output()
    {
        let token = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if out.status.success() && !token.is_empty() {
            return Ok(Auth::Bearer(token));
        }
    }
    bail!(
        "No Claude API credentials found.\n  Run `ant auth login` (browser sign-in), or\n  set ANTHROPIC_API_KEY (create a key at https://platform.claude.com)."
    )
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

/// Where sessions and input history are stored.
pub fn data_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".claude-code-fast")
}

pub struct ModelCaps {
    pub adaptive_thinking: bool,
    pub effort: bool,
    pub fallbacks: bool,
    pub web_search_tool: &'static str,
}

fn is_legacy(m: &str) -> bool {
    m.starts_with("claude-3")
        || m.starts_with("claude-haiku-4")
        || [
            "sonnet-4-5",
            "opus-4-5",
            "opus-4-1",
            "sonnet-4-2",
            "opus-4-2",
            "sonnet-4-0",
            "opus-4-0",
        ]
        .iter()
        .any(|s| m.contains(s))
}

pub fn caps(model: &str) -> ModelCaps {
    let legacy = is_legacy(model);
    ModelCaps {
        adaptive_thinking: !legacy,
        effort: !legacy,
        fallbacks: matches!(
            model,
            "claude-fable-5-2"
                | "claude-fable-5-1"
                | "claude-opus-5-5"
                | "claude-opus-5"
                | "claude-sonnet-5-5"
        ),
        web_search_tool: if legacy {
            "web_search_20250305"
        } else {
            "web_search_20260318"
        },
    }
}

/// USD per million tokens: (input, output, cache read). Cache writes are 1.25x input.
fn prices(model: &str) -> (f64, f64, f64) {
    match model {
        "claude-fable-5-2" | "claude-mythos-5-2" => (8.0, 40.0, 0.20),
        m if m.starts_with("claude-fable") || m.starts_with("claude-mythos") => (10.0, 50.0, 1.0),
        "claude-opus-5-5" => (4.0, 20.0, 0.20),
        m if m.starts_with("claude-opus") => (5.0, 25.0, 0.50),
        "claude-sonnet-5-5" => (2.0, 10.0, 0.10),
        "claude-sonnet-5" => (2.0, 10.0, 0.20),
        m if m.starts_with("claude-sonnet") => (3.0, 15.0, 0.30),
        "claude-haiku-5-5" => (0.10, 0.50, 0.01),
        _ => (1.0, 5.0, 0.10),
    }
}

pub fn estimate_cost(
    model: &str,
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
) -> f64 {
    let (i, o, r) = prices(model);
    (input as f64 * i + output as f64 * o + cache_read as f64 * r + cache_write as f64 * i * 1.25)
        / 1_000_000.0
}
