//! Asking the user before a tool changes files, runs commands or goes online.

use crate::tools;
use crate::ui;
use std::collections::HashSet;
use std::io::Write;

pub struct Permissions {
    skip: bool,
    interactive: bool,
    always: HashSet<String>,
}

pub enum Decision {
    Allow,
    Deny(String),
}

impl Permissions {
    pub fn new(skip: bool, interactive: bool, allowed: &[String]) -> Self {
        Self {
            skip,
            interactive,
            always: allowed
                .iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
        }
    }

    pub fn check(&mut self, name: &str, preview: &str) -> Decision {
        if !tools::needs_permission(name) || self.skip || self.always.contains(name) {
            return Decision::Allow;
        }
        if !self.interactive {
            return Decision::Deny(format!(
                "{name} is not allowed in print mode. Re-run with --allowed-tools {name} or --dangerously-skip-permissions."
            ));
        }
        println!("{}", ui::yellow(&format!("┌ {name} wants to run:")));
        for line in preview.lines().take(30) {
            println!("{} {line}", ui::yellow("│"));
        }
        loop {
            print!(
                "{} Allow? {} / {} / {} ",
                ui::yellow("└"),
                ui::bold("[y]es"),
                ui::bold("[a]lways this session"),
                ui::bold("[n]o")
            );
            let _ = std::io::stdout().flush();
            let mut answer = String::new();
            if std::io::stdin().read_line(&mut answer).unwrap_or(0) == 0 {
                return Decision::Deny("No answer from the user.".into());
            }
            match answer.trim().to_lowercase().as_str() {
                "" | "y" | "yes" => return Decision::Allow,
                "a" | "always" => {
                    self.always.insert(name.to_string());
                    return Decision::Allow;
                }
                "n" | "no" => {
                    return Decision::Deny(
                        "The user declined this tool call. Ask them how they want to proceed instead of retrying the same call.".into(),
                    )
                }
                _ => continue,
            }
        }
    }
}
