//! Personal hooks around an external agent. The agent edits its own copy, so
//! the host checks the calls it can hold back and then the finished proposal.
use super::{Attempt, Controller, Files, review::overlay};
use crate::{
    changes::hook_decision,
    hooks::{Context, Hook, Host, Settings, State},
};
use ievolve_core::RunError;
use ievolve_policy::{Decision, Moment};
use secrecy::SecretString;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io,
    time::{Duration, Instant},
};

#[cfg(test)]
mod tests;

pub(super) const STOPPED: &str = "hook_blocked";

pub(super) fn notice(user: &mut dyn Controller, text: &str) {
    user.progress(&json!({"sessionUpdate":"hook","title":text}));
}

fn error(code: &str) -> RunError {
    RunError { code: code.into() }
}

pub(super) struct Hooks {
    settings: Settings,
    key: SecretString,
    tools: Vec<String>,
    deadline: Instant,
    original: Files,
    state: State,
}

struct Run<'a> {
    user: &'a mut dyn Controller,
    key: &'a SecretString,
    tools: &'a [String],
    deadline: Instant,
    files: &'a mut Files,
    publish: bool,
}

impl Run<'_> {
    fn run_hook(
        &self,
        command: &str,
        input: &str,
        collect: bool,
        timeout: Duration,
    ) -> Result<(ievolve_commands::Update, Files), RunError> {
        let start = Instant::now();
        let limit = self.deadline.saturating_duration_since(start).min(timeout);
        let stopped = || self.user.cancelled() || Instant::now() >= self.deadline;
        if limit.is_zero() || stopped() {
            return Err(error("time_limit"));
        }
        let result = ievolve_commands::run_hook(
            self.files.clone(),
            command,
            input,
            collect,
            limit,
            self.tools,
            stopped,
        );
        if stopped() {
            return Err(error("time_limit"));
        }
        if start.elapsed() >= limit {
            return Err(error("hook_timeout"));
        }
        result.map_err(|e| match e.kind() {
            io::ErrorKind::TimedOut => error("hook_timeout"),
            _ => error("hook_unavailable"),
        })
    }
}

impl Host for Run<'_> {
    fn run(&mut self, hook: &Hook, input: &str) -> Result<Decision, RunError> {
        let timeout = Duration::from_secs(hook.timeout_seconds);
        let (update, changes) = self.run_hook(&hook.command, input, true, timeout)?;
        let decision = hook_decision(update, !changes.is_empty(), self.key)?;
        if !changes.is_empty() && decision == Decision::Allow {
            if !self.publish {
                return Err(error("hook_refused"));
            }
            *self.files = overlay(self.files, &changes).map_err(|_| error("hook_refused"))?;
        }
        Ok(decision)
    }

    fn notice(&mut self, text: String) -> Result<(), RunError> {
        notice(self.user, &text);
        Ok(())
    }
}

impl Hooks {
    pub fn new(
        settings: Settings,
        key: SecretString,
        tools: Vec<String>,
        deadline: Instant,
        original: Files,
    ) -> Self {
        Self {
            settings,
            key,
            tools,
            deadline,
            original,
            state: State::default(),
        }
    }

    /// Return why the agent must not go on. A hook that could not finish has
    /// already been judged by its own error policy.
    fn at(
        &mut self,
        at: Moment,
        context: &Context,
        files: &mut Files,
        publish: bool,
        user: &mut dyn Controller,
    ) -> Option<String> {
        let mut run = Run {
            user,
            key: &self.key,
            tools: &self.tools,
            deadline: self.deadline,
            files,
            publish,
        };
        self.settings
            .evaluate(&mut self.state, at, context, self.deadline, &mut run)
            .unwrap_or_else(|e| Some(format!("Hooks stopped ({})", e.code)))
    }

    pub fn start(&mut self, user: &mut dyn Controller) -> Option<String> {
        let mut files = self.original.clone();
        self.at(
            Moment::RunStart,
            &Context::default(),
            &mut files,
            false,
            user,
        )
    }

    /// Call before the agent can run the tool. The agent's own edits so far
    /// are not visible to the host, so the hook sees the original files.
    pub fn before(
        &mut self,
        tool: &str,
        paths: &[String],
        user: &mut dyn Controller,
    ) -> Option<String> {
        let context = Context::external(tool, paths, None);
        let mut files = self.original.clone();
        let blocked = self.at(Moment::BeforeTool, &context, &mut files, false, user);
        if blocked.is_none() && context.writes() {
            return self.at(Moment::BeforeFirstWrite, &context, &mut files, false, user);
        }
        blocked
    }

    /// Call before the result can reach the model.
    pub fn after(
        &mut self,
        tool: &str,
        paths: &[String],
        ok: bool,
        user: &mut dyn Controller,
    ) -> Option<String> {
        let context = Context::external(tool, paths, Some(ok));
        let mut files = self.original.clone();
        let blocked = self.at(Moment::AfterTool, &context, &mut files, false, user);
        if ok {
            return blocked;
        }
        blocked.or(self.at(Moment::OnFailure, &context, &mut files, false, user))
    }

    /// Judge a completed turn. A veto ends the attempt, so its proposal can
    /// neither be verified nor published.
    pub fn finish(&mut self, attempt: &mut Attempt, user: &mut dyn Controller) -> Option<String> {
        if attempt.stop != "end_turn"
            || attempt.status.unsupported
            || attempt.status.status != Some(0)
        {
            return None;
        }
        let blocked = self.review(&mut attempt.changes, user);
        if blocked.is_some() {
            attempt.stop = STOPPED.into();
        }
        blocked
    }

    /// Treat each file of the proposal as one successful edit. Only here can a
    /// hook change files. The user still reviews and accepts the result.
    fn review(&mut self, changes: &mut Files, user: &mut dyn Controller) -> Option<String> {
        let refused = || Some("The proposal changes a protected file.".to_owned());
        let Ok(mut files) = overlay(&self.original, changes) else {
            return refused();
        };
        for (path, _) in changes.clone() {
            let known = self.original.iter().any(|(name, _)| *name == path);
            let tool = if known { "edit" } else { "write" };
            let context = Context::external(tool, &[path], Some(true));
            let blocked = self.at(Moment::AfterTool, &context, &mut files, true, user);
            if blocked.is_some() {
                return blocked;
            }
        }
        let before: BTreeMap<_, _> = self.original.iter().cloned().collect();
        *changes = files
            .iter()
            .filter(|(path, text)| before.get(path) != Some(text))
            .cloned()
            .collect();
        let end = Context::default();
        let blocked = self.at(Moment::BeforeFinish, &end, &mut files, false, user);
        if blocked.is_some() {
            return blocked;
        }
        let mut run = Run {
            user,
            key: &self.key,
            tools: &self.tools,
            deadline: self.deadline,
            files: &mut files,
            publish: false,
        };
        for (name, command) in self.settings.requested(&self.state) {
            let passed = match run.run_hook(command, "{}", false, Duration::from_secs(600)) {
                Ok((update, _)) => update.status == Some(0) && !update.unsupported,
                Err(e) => return Some(format!("Hook check {name} stopped ({})", e.code)),
            };
            let result = if passed { "succeeded" } else { "failed" };
            let _ = run.notice(format!("Supplementary hook check {name} {result}"));
            if !passed {
                return Some(format!("Hook check {name} failed"));
            }
        }
        None
    }

    /// The outcome is already final. A veto has nothing left to stop.
    pub fn failed(&mut self, changes: &Files, user: &mut dyn Controller) {
        if let Ok(mut files) = overlay(&self.original, changes) {
            self.at(
                Moment::OnFailure,
                &Context::default(),
                &mut files,
                false,
                user,
            );
        }
    }
}

/// One file call in a model reply that the agent has not received yet.
#[derive(Debug, PartialEq)]
pub(super) struct Call {
    pub id: String,
    pub tool: String,
    pub path: String,
}

/// Resolve a path the way the agent does in its copy. Links cannot exist there.
pub(super) fn relative(path: &str) -> Option<String> {
    let path = match path.strip_prefix('/') {
        Some(rest) => rest.strip_prefix("workspace/")?,
        None => path,
    };
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Collect the read and edit calls of a streamed Chat Completions reply.
/// None means that the host cannot tell which file a call would use.
pub(super) fn calls(reply: &[u8]) -> Option<Vec<Call>> {
    let mut pending: BTreeMap<(u64, u64), (String, String, String)> = BTreeMap::new();
    for line in reply.split(|b| *b == b'\n') {
        let Some(data) = line.strip_prefix(b"data:") else {
            continue;
        };
        let data = data.trim_ascii();
        if data == b"[DONE]" || data.is_empty() {
            continue;
        }
        let event: Value = serde_json::from_slice(data).ok()?;
        for (i, choice) in event["choices"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let choice_index = choice["index"].as_u64().unwrap_or(i as u64);
            let deltas = choice["delta"]["tool_calls"].as_array();
            for (n, delta) in deltas.into_iter().flatten().enumerate() {
                let index = delta["index"].as_u64().unwrap_or(n as u64);
                let call = pending.entry((choice_index, index)).or_default();
                for (field, value) in [
                    (&mut call.0, &delta["id"]),
                    (&mut call.1, &delta["function"]["name"]),
                ] {
                    if let Some(text) = value.as_str().filter(|s| !s.is_empty()) {
                        if !field.is_empty() && field != text {
                            return None;
                        }
                        *field = text.into();
                    }
                }
                if let Some(text) = delta["function"]["arguments"].as_str() {
                    call.2.push_str(text);
                }
            }
        }
    }
    let mut calls = Vec::new();
    for (id, tool, arguments) in pending.into_values() {
        // The host answers its own task tools and checks them there.
        if tool.starts_with("mcp__ievolve__") {
            continue;
        }
        let arguments: Value = serde_json::from_str(&arguments).ok()?;
        let path = match (arguments["file_path"].as_str(), arguments["path"].as_str()) {
            (Some(path), None) | (None, Some(path)) => relative(path)?,
            _ => return None,
        };
        calls.push(Call { id, tool, path });
    }
    Some(calls)
}
