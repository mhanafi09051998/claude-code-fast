//! Terminal output: colors, streaming printer, tool call lines.

use crate::config::Config;
use std::io::{IsTerminal, Write};
use std::sync::OnceLock;

static COLOR: OnceLock<bool> = OnceLock::new();

pub fn init() {
    let mut on = std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
    #[cfg(windows)]
    if on && enable_ansi_support::enable_ansi_support().is_err() {
        on = false;
    }
    let _ = COLOR.set(on);
}

fn color() -> bool {
    *COLOR.get().unwrap_or(&false)
}

fn paint(code: &str, s: &str) -> String {
    if color() {
        format!("\x1b[{code}m{s}\x1b[0m")
    } else {
        s.to_string()
    }
}

pub fn dim(s: &str) -> String {
    paint("2", s)
}
pub fn bold(s: &str) -> String {
    paint("1", s)
}
pub fn red(s: &str) -> String {
    paint("31", s)
}
pub fn green(s: &str) -> String {
    paint("32", s)
}
pub fn yellow(s: &str) -> String {
    paint("33", s)
}
pub fn accent(s: &str) -> String {
    paint("38;5;209", s)
}

pub fn info(msg: &str) {
    eprintln!("{}", dim(msg));
}
pub fn warn(msg: &str) {
    eprintln!("{}", yellow(&format!("! {msg}")));
}
pub fn error(msg: &str) {
    eprintln!("{}", red(&format!("x {msg}")));
}

pub fn banner(cfg: &Config) {
    println!(
        "{} {}\n{}\n{}\n",
        accent("*"),
        bold("Claude Code Fast"),
        dim(&format!("  model {} · effort {} · {}", cfg.model, cfg.effort, cfg.cwd.display())),
        dim("  /help for commands · Ctrl+C interrupts · Ctrl+D exits · end a line with \\ for more lines")
    );
}

#[derive(PartialEq, Clone, Copy)]
enum Mode {
    Idle,
    Text,
    Thinking,
}

/// Prints a streaming response. In print mode (`-p`) only the answer goes to
/// stdout; tool activity goes to stderr and thinking is hidden.
pub struct Printer {
    mode: Mode,
    print_mode: bool,
    silent: bool,
    spinner: bool,
}

impl Printer {
    pub fn new(print_mode: bool) -> Self {
        Self {
            mode: Mode::Idle,
            print_mode,
            silent: false,
            spinner: false,
        }
    }

    pub fn silent() -> Self {
        Self {
            silent: true,
            ..Self::new(true)
        }
    }

    pub fn waiting(&mut self) {
        if self.silent || self.print_mode || !color() {
            return;
        }
        eprint!("{}", dim("* Working..."));
        let _ = std::io::stderr().flush();
        self.spinner = true;
    }

    fn clear_spinner(&mut self) {
        if self.spinner {
            eprint!("\r\x1b[2K");
            let _ = std::io::stderr().flush();
            self.spinner = false;
        }
    }

    pub fn text(&mut self, t: &str) {
        if self.silent {
            return;
        }
        self.clear_spinner();
        if self.mode != Mode::Text {
            self.end_block();
            if !self.print_mode {
                print!("{} ", accent("⏺"));
            }
            self.mode = Mode::Text;
        }
        print!("{t}");
        let _ = std::io::stdout().flush();
    }

    pub fn thinking(&mut self, t: &str) {
        if self.silent || self.print_mode || t.is_empty() {
            return;
        }
        self.clear_spinner();
        if self.mode != Mode::Thinking {
            self.end_block();
            print!("{}", dim("✻ "));
            self.mode = Mode::Thinking;
        }
        print!("{}", dim(t));
        let _ = std::io::stdout().flush();
    }

    pub fn end_block(&mut self) {
        self.clear_spinner();
        if self.mode != Mode::Idle {
            println!();
            self.mode = Mode::Idle;
        }
    }

    fn line(&mut self, s: &str) {
        if self.silent {
            return;
        }
        self.end_block();
        if self.print_mode {
            eprintln!("{s}");
        } else {
            println!("{s}");
        }
    }

    pub fn tool_call(&mut self, name: &str, summary: &str) {
        self.line(&format!("{} {}({})", green("⏺"), bold(name), summary));
    }

    pub fn server_tool(&mut self, name: &str) {
        self.line(&format!("{} {}", green("⏺"), bold(name)));
    }

    pub fn tool_result(&mut self, text: &str, is_error: bool) {
        let lines: Vec<&str> = text.lines().collect();
        let first = lines.first().copied().unwrap_or("(no output)");
        let first: String = first.chars().take(160).collect();
        let more = if lines.len() > 1 {
            format!(" {}", dim(&format!("(+{} lines)", lines.len() - 1)))
        } else {
            String::new()
        };
        let body = if is_error { red(&first) } else { dim(&first) };
        self.line(&format!("  {} {}{}", dim("⎿"), body, more));
    }

    /// Show a multi-line block (e.g. the todo list) under a tool call.
    pub fn block(&mut self, text: &str) {
        for l in text.lines() {
            self.line(&format!("    {l}"));
        }
    }
}
