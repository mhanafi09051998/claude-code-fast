//! Claude Code Fast (`ccf`): an unofficial, Rust-native agentic coding CLI.

mod agent;
mod api;
mod config;
mod history;
mod permissions;
mod prompt;
mod repl;
mod session;
mod stream;
mod tools;
mod ui;

#[cfg(test)]
mod tests;

use anyhow::{bail, Result};
use clap::Parser;
use std::io::{IsTerminal, Read};

#[derive(Parser, Debug, Clone)]
#[command(
    name = "ccf",
    version,
    about = "Claude Code Fast - an unofficial, Rust-native agentic coding CLI for the Claude API"
)]
pub struct Cli {
    /// Prompt to start with (in print mode: the prompt to run)
    pub prompt: Option<String>,

    /// Print mode: run the prompt non-interactively, print the answer and exit
    #[arg(short = 'p', long = "print")]
    pub print: bool,

    /// Model to use
    #[arg(short = 'm', long, env = "CCF_MODEL", default_value = config::DEFAULT_MODEL)]
    pub model: String,

    /// Effort level: low, medium, high, xhigh, max
    #[arg(short = 'e', long, env = "CCF_EFFORT", default_value = "high")]
    pub effort: String,

    /// Maximum output tokens per model response
    #[arg(long, default_value_t = 64000)]
    pub max_tokens: u32,

    /// Maximum agent loop iterations per prompt
    #[arg(long, default_value_t = 200)]
    pub max_turns: u32,

    /// Continue the most recent session in this directory
    #[arg(short = 'c', long = "continue")]
    pub continue_session: bool,

    /// Tools allowed without asking, comma separated (e.g. "Bash,Edit,Write")
    #[arg(long, value_delimiter = ',')]
    pub allowed_tools: Vec<String>,

    /// Run every tool without asking for permission (use with care)
    #[arg(long)]
    pub dangerously_skip_permissions: bool,

    /// Do not enable server-side refusal fallbacks
    #[arg(long)]
    pub no_fallback: bool,

    /// Do not give the model the server-side web search tool
    #[arg(long)]
    pub no_web_search: bool,
}

#[tokio::main]
async fn main() {
    ui::init();
    let cli = Cli::parse();
    if let Err(e) = run(cli).await {
        ui::error(&format!("{e:#}"));
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> Result<()> {
    let cfg = config::Config::from_cli(&cli)?;
    let mut agent = agent::Agent::new(cfg)?;

    if cli.continue_session {
        match session::load_latest(&agent.cfg.cwd)? {
            Some(saved) => {
                ui::info(&format!(
                    "Resumed session {} ({} messages)",
                    saved.id,
                    saved.messages.len()
                ));
                agent.restore(saved);
            }
            None => ui::warn("No earlier session found in this directory; starting fresh."),
        }
    }

    if cli.print {
        let mut prompt = cli.prompt.clone().unwrap_or_default();
        if !std::io::stdin().is_terminal() {
            let piped = read_piped_stdin(!prompt.is_empty());
            if !piped.trim().is_empty() {
                prompt = if prompt.is_empty() {
                    piped
                } else {
                    format!("{prompt}\n\n{piped}")
                };
            }
        }
        if prompt.trim().is_empty() {
            bail!("No prompt given. Usage: ccf -p \"your prompt\"");
        }
        let mut printer = ui::Printer::new(true);
        agent.run_turn(&prompt, &mut printer).await?;
        println!();
        return Ok(());
    }

    repl::run(agent, cli.prompt).await
}

/// Read piped stdin (`git diff | ccf -p "review"`). When a prompt was given and
/// nothing arrives within 500 ms, stdin is an idle inherited handle: skip it.
fn read_piped_stdin(have_prompt: bool) -> String {
    use std::sync::mpsc;
    use std::time::Duration;
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        let mut buf = [0u8; 64 * 1024];
        while let Ok(n) = stdin.read(&mut buf) {
            if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let first = if have_prompt {
        rx.recv_timeout(Duration::from_millis(500)).ok()
    } else {
        rx.recv().ok()
    };
    let Some(mut data) = first else {
        return String::new();
    };
    while let Ok(chunk) = rx.recv() {
        data.extend(chunk);
    }
    String::from_utf8_lossy(&data).into_owned()
}
