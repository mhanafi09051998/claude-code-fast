//! The agent loop: stream a response, run the requested tools, repeat.

use crate::config::{self, Config};
use crate::history::{clean_after_fallback, repair_history, tool_result};
use crate::permissions::{Decision, Permissions};
use crate::stream::{self, Usage};
use crate::tools::{self, ToolCtx};
use crate::ui::{self, Printer};
use crate::{api, prompt, session};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

pub struct Agent {
    pub cfg: Config,
    http: reqwest::Client,
    pub messages: Vec<Value>,
    system: String,
    tools: Value,
    pub usage: Usage,
    pub ctx: Arc<ToolCtx>,
    perms: Permissions,
    pub session_id: String,
}

/// (tool_use id, tool name, input)
type ToolUse = (String, String, Value);

impl Agent {
    pub fn new(cfg: Config) -> Result<Self> {
        let ctx = Arc::new(ToolCtx::new(cfg.cwd.clone()));
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(30))
            .tcp_keepalive(Duration::from_secs(30))
            .build()?;
        let perms = Permissions::new(cfg.skip_permissions, cfg.interactive, &cfg.allowed_tools);
        let mut agent = Self {
            system: prompt::build(&cfg, &ctx.shell),
            tools: Value::Null,
            http,
            messages: Vec::new(),
            usage: Usage::default(),
            ctx,
            perms,
            session_id: session::new_id(),
            cfg,
        };
        agent.refresh_tools();
        Ok(agent)
    }

    fn refresh_tools(&mut self) {
        let web = self
            .cfg
            .web_search
            .then(|| config::caps(&self.cfg.model).web_search_tool);
        self.tools = tools::definitions(&self.ctx.shell, web);
    }

    pub fn set_model(&mut self, model: &str) {
        self.cfg.model = model.to_string();
        self.refresh_tools();
    }

    pub fn restore(&mut self, saved: session::Saved) {
        self.session_id = saved.id;
        self.messages = saved.messages;
        repair_history(&mut self.messages);
    }

    pub fn clear(&mut self) {
        self.messages.clear();
        self.session_id = session::new_id();
        self.ctx.todos.lock().unwrap().clear();
    }

    pub fn cost(&self) -> f64 {
        let u = &self.usage;
        config::estimate_cost(
            &self.cfg.model,
            u.input,
            u.output,
            u.cache_read,
            u.cache_write,
        )
    }

    /// Handle one user prompt to completion. Ctrl+C cancels the turn.
    pub async fn run_turn(&mut self, input: &str, printer: &mut Printer) -> Result<()> {
        self.messages
            .push(json!({"role": "user", "content": input}));
        let result = tokio::select! {
            r = self.agent_loop(printer) => r,
            _ = tokio::signal::ctrl_c() => Err(anyhow!("Interrupted")),
        };
        printer.end_block();
        repair_history(&mut self.messages);
        if let Err(e) = session::save(
            &self.cfg.cwd,
            &self.session_id,
            &self.cfg.model,
            &self.messages,
        ) {
            ui::warn(&format!("could not save the session: {e}"));
        }
        result
    }

    async fn agent_loop(&mut self, printer: &mut Printer) -> Result<()> {
        for _ in 0..self.cfg.max_turns {
            let body = api::build_body(&self.cfg, &self.system, &self.tools, &self.messages);
            printer.waiting();
            let resp = api::send(&self.http, &self.cfg, &body).await?;
            let turn = stream::consume(resp, printer).await?;
            printer.end_block();
            self.usage.add(&turn.usage);

            let stop = turn.stop_reason.clone().unwrap_or_default();
            if stop == "refusal" {
                ui::warn("The model declined this request (stop_reason: refusal). Rephrase or try a different model with /model.");
                return Ok(());
            }
            let content = clean_after_fallback(turn.content);
            let uses: Vec<ToolUse> = content
                .iter()
                .filter(|b| b["type"] == "tool_use")
                .map(|b| (str_of(b, "id"), str_of(b, "name"), b["input"].clone()))
                .collect();
            self.messages
                .push(json!({"role": "assistant", "content": content}));

            if stop == "pause_turn" {
                continue; // server tool loop paused; resume with the same history
            }
            if uses.is_empty() {
                if stop == "max_tokens" {
                    ui::warn("The response hit max_tokens and was cut off.");
                }
                return Ok(());
            }
            let results = if stop == "max_tokens" {
                uses.iter()
                    .map(|(id, ..)| tool_result(id, "Not run: the response hit max_tokens before this call was complete. Retry with smaller steps.", true))
                    .collect()
            } else {
                self.run_tools(&uses, &turn.invalid, printer).await
            };
            self.messages
                .push(json!({"role": "user", "content": results}));
        }
        ui::warn(&format!(
            "Stopped after {} agent iterations (--max-turns).",
            self.cfg.max_turns
        ));
        Ok(())
    }

    /// Read-only tools run concurrently; the rest run in order, after asking.
    /// All results go back in one user message, in the order of the calls.
    async fn run_tools(
        &mut self,
        uses: &[ToolUse],
        invalid: &HashMap<String, String>,
        printer: &mut Printer,
    ) -> Vec<Value> {
        let mut results: Vec<Option<Value>> = vec![None; uses.len()];
        for (i, (id, name, input)) in uses.iter().enumerate() {
            let problem = match invalid.get(id) {
                Some(raw) => Some(json!({"INVALID_JSON": raw}).to_string()),
                None => tools::validate(&self.tools, name, input).err(),
            };
            if let Some(msg) = problem {
                printer.tool_call(name, &tools::summarize(name, input));
                printer.tool_result(&msg, true);
                results[i] = Some(tool_result(id, &msg, true));
            }
        }

        let parallel: Vec<usize> = (0..uses.len())
            .filter(|&i| results[i].is_none() && tools::parallel_safe(&uses[i].1))
            .collect();
        let outs = futures_util::future::join_all(
            parallel
                .iter()
                .map(|&i| tools::execute(self.ctx.clone(), uses[i].1.clone(), uses[i].2.clone())),
        )
        .await;
        for (&i, out) in parallel.iter().zip(outs) {
            let (id, name, input) = &uses[i];
            printer.tool_call(name, &tools::summarize(name, input));
            results[i] = Some(self.finish(id, name, out, printer));
        }

        for i in 0..uses.len() {
            if results[i].is_some() {
                continue;
            }
            let (id, name, input) = &uses[i];
            printer.tool_call(name, &tools::summarize(name, input));
            let out = match self.perms.check(name, &tools::preview(name, input)) {
                Decision::Allow => {
                    tools::execute(self.ctx.clone(), name.clone(), input.clone()).await
                }
                Decision::Deny(why) => Err(why),
            };
            results[i] = Some(self.finish(id, name, out, printer));
        }
        results.into_iter().flatten().collect()
    }

    fn finish(&self, id: &str, name: &str, out: tools::ToolResult, printer: &mut Printer) -> Value {
        match out {
            Ok(text) => {
                if name == "TodoWrite" {
                    printer.block(&tools::format_todos(&self.ctx.todos.lock().unwrap()));
                } else {
                    printer.tool_result(&text, false);
                }
                tool_result(id, &text, false)
            }
            Err(e) => {
                printer.tool_result(&e, true);
                tool_result(id, &e, true)
            }
        }
    }

    /// Replace the history with a model-written summary (`/compact`).
    pub async fn compact(&mut self) -> Result<()> {
        if self.messages.is_empty() {
            return Ok(());
        }
        let mut msgs = self.messages.clone();
        msgs.push(json!({"role": "user", "content": "Write a concise but complete summary of this conversation so the work can continue in a fresh session: the user's goals, decisions made, files changed and why, current state, and open next steps. Reply with the summary only and do not call tools."}));
        let body = api::build_body(&self.cfg, &self.system, &self.tools, &msgs);
        let resp = api::send(&self.http, &self.cfg, &body).await?;
        let turn = stream::consume(resp, &mut Printer::silent()).await?;
        self.usage.add(&turn.usage);
        let summary: String = turn
            .content
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if summary.trim().is_empty() {
            return Err(anyhow!("the model returned no summary"));
        }
        self.messages = vec![json!({"role": "user", "content": format!(
            "This session continues an earlier conversation. Summary of it:\n\n{summary}"
        )})];
        Ok(())
    }
}

fn str_of(b: &Value, k: &str) -> String {
    b[k].as_str().unwrap_or("").to_string()
}
