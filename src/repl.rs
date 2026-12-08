//! Interactive prompt and slash commands.

use crate::agent::Agent;
use crate::config::{self, EFFORTS};
use crate::tools;
use crate::ui::{self, Printer};
use anyhow::Result;
use rustyline::error::ReadlineError;
use rustyline::DefaultEditor;

const HELP: &str = "Commands:
  /help              show this help
  /clear             start a new conversation
  /compact           summarize the conversation to free context
  /model [id]        show or switch the model (e.g. claude-sonnet-5-5)
  /effort [level]    show or set effort: low, medium, high, xhigh, max
  /cost              token usage and estimated cost of this session
  /todos             show the current task list
  /init              create or update CLAUDE.md for this project
  /exit              quit (also Ctrl+D)
Tips: end a line with \\ to keep typing on the next line; Ctrl+C interrupts a running turn.";

const INIT_PROMPT: &str = "Analyze this codebase and create a CLAUDE.md file in the working directory (or improve the existing one). It is read by coding agents working in this repository. Include: the commands to build, lint, run and test (including how to run a single test), and the high-level architecture that takes several files to understand. Keep it concise, do not list every file, and do not invent information that is not in the repository.";

pub async fn run(mut agent: Agent, initial: Option<String>) -> Result<()> {
    ui::banner(&agent.cfg);
    let mut rl = DefaultEditor::new()?;
    let history = config::data_dir().join("history.txt");
    let _ = std::fs::create_dir_all(config::data_dir());
    let _ = rl.load_history(&history);
    let mut printer = Printer::new(false);
    let mut pending = initial.filter(|s| !s.trim().is_empty());

    loop {
        let line = match pending.take() {
            Some(p) => p,
            None => match read_input(&mut rl)? {
                Some(l) => l,
                None => break,
            },
        };
        let line = line.trim().to_string();
        if line.is_empty() {
            continue;
        }
        let _ = rl.add_history_entry(line.as_str());

        let outcome = if line.starts_with('/') {
            match command(&mut agent, &line, &mut printer).await {
                Ok(Flow::Quit) => break,
                Ok(Flow::Continue) => Ok(()),
                Err(e) => Err(e),
            }
        } else {
            agent.run_turn(&line, &mut printer).await
        };
        if let Err(e) = outcome {
            ui::error(&format!("{e:#}"));
        }
        println!();
    }

    let _ = rl.save_history(&history);
    ui::info(&format!(
        "Session cost: ~${:.4}. Resume with `ccf --continue`.",
        agent.cost()
    ));
    Ok(())
}

fn read_input(rl: &mut DefaultEditor) -> Result<Option<String>> {
    let mut buf = String::new();
    loop {
        let prompt = if buf.is_empty() { "> " } else { ". " };
        match rl.readline(prompt) {
            Ok(line) => {
                if let Some(head) = line.strip_suffix('\\') {
                    buf.push_str(head);
                    buf.push('\n');
                    continue;
                }
                buf.push_str(&line);
                return Ok(Some(buf));
            }
            Err(ReadlineError::Interrupted) => {
                if buf.is_empty() {
                    ui::info("(Press Ctrl+D or type /exit to quit)");
                }
                buf.clear();
            }
            Err(ReadlineError::Eof) => return Ok(None),
            Err(e) => return Err(e.into()),
        }
    }
}

enum Flow {
    Continue,
    Quit,
}

async fn command(agent: &mut Agent, line: &str, printer: &mut Printer) -> Result<Flow> {
    let mut parts = line.splitn(2, char::is_whitespace);
    let cmd = parts.next().unwrap_or("");
    let arg = parts.next().unwrap_or("").trim();
    match cmd {
        "/exit" | "/quit" => return Ok(Flow::Quit),
        "/help" | "/?" => println!("{HELP}"),
        "/clear" => {
            agent.clear();
            ui::info("Started a new conversation.");
        }
        "/compact" => {
            ui::info("Compacting the conversation...");
            agent.compact().await?;
            ui::info("Done. The conversation now starts from a summary.");
        }
        "/model" if arg.is_empty() => println!("Model: {}", agent.cfg.model),
        "/model" => {
            agent.set_model(arg);
            ui::info(&format!("Model set to {arg}"));
        }
        "/effort" if arg.is_empty() => println!("Effort: {}", agent.cfg.effort),
        "/effort" if EFFORTS.contains(&arg) => {
            agent.cfg.effort = arg.to_string();
            ui::info(&format!("Effort set to {arg}"));
        }
        "/effort" => ui::warn(&format!("Effort must be one of: {}", EFFORTS.join(", "))),
        "/cost" => {
            let u = &agent.usage;
            println!(
                "Input {} · output {} · cache read {} · cache write {} tokens\nEstimated cost: ${:.4}",
                u.input, u.output, u.cache_read, u.cache_write,
                agent.cost()
            );
        }
        "/todos" => println!("{}", tools::format_todos(&agent.ctx.todos.lock().unwrap())),
        "/init" => agent.run_turn(INIT_PROMPT, printer).await?,
        _ => ui::warn(&format!("Unknown command {cmd}. Type /help.")),
    }
    Ok(Flow::Continue)
}
