//! Prints a task as text, one JSON object or JSON lines. All three come from
//! the same updates.

use crate::args::{Format, Output, usage};
use ievolve_core::{AgentEvent, CheckResult, Effect, RunError, Usage, Verdict};
use ievolve_runtime::{Refusal, Update};
use serde::Serialize;
use std::{
    collections::HashMap,
    io::{self, Write},
    path::PathBuf,
};

/// The outcome of a task for `--output-format json`.
#[derive(Debug, Default, Serialize)]
struct Report {
    session: Option<String>,
    status: &'static str,
    answer: Option<String>,
    changed: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    publication: Option<ievolve_core::Publication>,
    checks: Vec<CheckResult>,
    verdict: Option<Verdict>,
    usage: Usage,
    /// Missing when the price of any request is unknown.
    usd_micros: Option<u64>,
    error: Option<String>,
}

pub(super) struct Printer {
    format: Format,
    file: Option<PathBuf>,
    /// Without a person, a request for approval is refused.
    attended: bool,
    report: Report,
    reply: String,
    /// The model finished this reply. Text that follows belongs to the next one.
    complete: bool,
    unpriced: bool,
    tools: HashMap<String, String>,
}

fn failed() -> RunError {
    RunError {
        code: "output_failed".into(),
    }
}

/// Escape control characters that could change the terminal.
pub(super) fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.replace("\r\n", "\n").chars() {
        match ch {
            '\n' | '\t' => out.push(ch),
            '\u{061c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2066}'..='\u{206f}'
            | '\u{feff}' => out.extend(ch.escape_default()),
            _ if ch.is_control() => out.extend(ch.escape_default()),
            _ => out.push(ch),
        }
    }
    out
}

/// Keep a description on one line of a reasonable length.
fn brief(text: &str) -> String {
    let mut chars = text.chars();
    let mut line = chars
        .by_ref()
        .take(200)
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect::<String>();
    if chars.next().is_some() {
        line.push('…');
    }
    line
}

/// Describe a tool call by what it affects.
fn describe(name: &str, effects: &[Effect]) -> String {
    let parts = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Read(path) => Some(format!("Read {}", path.display())),
            Effect::Write(path) => Some(format!("Edit {}", path.display())),
            Effect::Execute { program, args } => Some(format!("Run {program} {}", args.join(" "))),
            Effect::Connect { host, .. } => Some(format!("Connect to {host}")),
            Effect::Unknown => None,
        })
        .collect::<Vec<_>>();
    if parts.is_empty() {
        name.into()
    } else {
        brief(parts.join(", ").trim_end())
    }
}

/// Explain why a finished change still counts as a failure.
fn reason(code: &str, checks: &[CheckResult]) -> Option<&'static str> {
    match code {
        "not_verified"
            if checks
                .iter()
                .any(|r| r.evidence.as_ref().is_some_and(|e| e.requires_review())) =>
        {
            Some(
                "The change was saved. Review the modified test runner, build settings or embedded tests and verify the requirement independently.",
            )
        }
        "not_verified" if checks.is_empty() => Some(
            "The change was saved, but no check is configured to verify it. Add --check NAME=COMMAND or an ievolve-checks.json file.",
        ),
        "not_verified" => Some("The change was saved, but at least one check could not run."),
        "verification_failed" => Some("The change was saved, but a check failed."),
        _ => None,
    }
}

impl Printer {
    pub(super) fn new(output: &Output, attended: bool) -> Result<Self, clap::Error> {
        if let Some(path) = &output.file {
            let folder = path.parent().filter(|p| !p.as_os_str().is_empty());
            if path.is_dir() || folder.is_some_and(|p| !p.is_dir()) {
                return Err(usage(format!("Cannot write a file at --output {path:?}")));
            }
        }
        Ok(Self {
            format: output.format(),
            file: output.file.clone(),
            attended,
            report: Report::default(),
            reply: String::new(),
            complete: false,
            unpriced: false,
            tools: HashMap::new(),
        })
    }

    pub(super) fn update(&mut self, update: &Update) -> Result<(), RunError> {
        if self.format == Format::StreamJson {
            write_line(io::stdout().lock(), &update.event)?;
        }
        let lines = self.observe(&update.event);
        if self.format == Format::Text {
            note(&lines);
        }
        Ok(())
    }

    /// Collect the result and return the progress to show.
    fn observe(&mut self, event: &AgentEvent) -> Vec<String> {
        let mut lines = Vec::new();
        match event {
            AgentEvent::Session { id } => {
                self.report.session = Some(id.clone());
                lines.push(format!("Session {id}"));
            }
            AgentEvent::Text(text) => {
                if self.complete {
                    lines.extend(self.comment());
                }
                self.reply.push_str(text);
            }
            AgentEvent::Discarded => {
                if !self.reply.is_empty() {
                    lines.push("The reply was interrupted. Trying again.".into());
                }
                self.reply.clear();
                self.complete = false;
            }
            AgentEvent::Usage { tokens, usd_micros } => {
                self.complete = !self.reply.is_empty();
                let total = &mut self.report.usage;
                total.input += tokens.input;
                total.cached += tokens.cached;
                total.cache_write += tokens.cache_write;
                total.output += tokens.output;
                total.reasoning += tokens.reasoning;
                self.unpriced |= usd_micros.is_none();
                *self.report.usd_micros.get_or_insert(0) += usd_micros.unwrap_or(0);
            }
            AgentEvent::Paused => lines.push("Paused by user.".into()),
            AgentEvent::Resumed => lines.push("Resumed by user.".into()),
            AgentEvent::ToolSkipped { name, .. } => {
                lines.push(format!("Skipped while pausing: {}", brief(name)))
            }
            AgentEvent::ToolStarted { id, name, effects } => {
                // What the model says before it uses a tool is not the answer.
                lines.extend(self.comment());
                let action = describe(name, effects);
                lines.push(format!("• {action}"));
                self.tools.insert(id.clone(), action);
            }
            AgentEvent::ToolFinished { id, ok } => {
                if let Some(action) = self.tools.remove(id).filter(|_| !ok) {
                    lines.push(format!("  Did not succeed: {action}"));
                }
            }
            AgentEvent::PlanUpdated(plan) => {
                lines.extend(plan.lines().iter().map(|line| brief(line)));
            }
            AgentEvent::Plan(steps) => {
                lines.push("Plan".into());
                lines.extend(steps.iter().map(|step| format!("  {}", brief(step))));
            }
            AgentEvent::Checked(result) => {
                let verdict = match result.verdict {
                    Verdict::Passed => "Passed",
                    Verdict::Failed => "Failed",
                    Verdict::NotVerified
                        if result
                            .evidence
                            .as_ref()
                            .is_some_and(|e| e.requires_review()) =>
                    {
                        "Review required"
                    }
                    Verdict::NotVerified => "Could not run",
                };
                lines.push(format!(
                    "{verdict}: {} ({:.1} s)",
                    brief(&result.check.requirement),
                    result.duration_ms as f64 / 1000.0
                ));
                if let Some(evidence) = &result.evidence {
                    if let Some(original) = &evidence.original {
                        lines.push(format!(
                            "  Original tests {:?} · Proposed tests {:?}",
                            original.verdict, evidence.candidate.verdict
                        ));
                    }
                    if let Some(files) = &evidence.files {
                        for (label, paths) in [
                            ("Review before trusting this check", &files.review),
                            ("Changed tests", &files.changed),
                            ("New tests", &files.added),
                            ("New helpers", &files.helpers),
                        ] {
                            if !paths.is_empty() {
                                lines.push(format!("  {label} {paths:?}"));
                            }
                        }
                        if files.omitted > 0 {
                            lines.push(format!("  {} more files", files.omitted));
                        }
                    }
                }
                if result.verdict != Verdict::Passed {
                    let excerpt = ievolve_tui::check_excerpt(result);
                    if !excerpt.is_empty() {
                        lines.push(format!("  {excerpt}"));
                    }
                }
            }
            AgentEvent::Publication(p) => {
                self.report.publication = Some(p.clone());
                lines.push(format!(
                    "Files on disk {} · Pending {} · Conflicts {}",
                    p.applied.len(),
                    p.pending.len(),
                    p.conflicts.len()
                ));
                if p.revised {
                    lines.push("Revised specification accepted after fresh checks. Original requirement failed.".into());
                }
            }
            AgentEvent::Summary {
                changed,
                checks,
                verdict,
            } => {
                if !changed.is_empty() {
                    lines.push(format!("Changed: {}", changed.join(", ")));
                }
                if *verdict != Verdict::Passed
                    && self
                        .report
                        .publication
                        .as_ref()
                        .is_some_and(|p| !p.applied.is_empty())
                {
                    lines.push("Files have already changed on disk. Review the unmet requirements before continuing.".into());
                }
                self.report.changed.clone_from(changed);
                self.report.checks.clone_from(checks);
                self.report.verdict = Some(*verdict);
            }
            AgentEvent::ApprovalRequested { request, .. } if !self.attended => {
                // Later lines hold details such as the complete text of an edit.
                let action = request.lines().next().unwrap_or_default();
                lines.push(format!(
                    "Not allowed without a terminal to ask in: {}",
                    brief(action)
                ));
            }
            AgentEvent::Question { question, .. } if !self.attended => {
                lines.push(format!(
                    "Not answered without a terminal: {}",
                    brief(question)
                ));
            }
            AgentEvent::Compacted { .. } => {
                lines.push("Summarized the earlier conversation.".into());
            }
            AgentEvent::Notice(text) => lines.push(text.clone()),
            AgentEvent::PackNotice {
                pack,
                version,
                reason,
                recovery,
                ..
            } => lines.push(format!("Pack {pack} {version}: {reason}. {recovery}")),
            _ => {}
        }
        // A result object leaves standard error to warnings.
        if self.format == Format::Json
            && !matches!(
                event,
                AgentEvent::Notice(_)
                    | AgentEvent::PackNotice { .. }
                    | AgentEvent::ApprovalRequested { .. }
                    | AgentEvent::Question { .. }
            )
        {
            lines.clear();
        }
        lines
    }

    fn comment(&mut self) -> Option<String> {
        self.complete = false;
        let text = std::mem::take(&mut self.reply);
        (!text.trim().is_empty()).then(|| text.trim().into())
    }

    /// Settle the result. Return the answer and the messages that explain it.
    fn settle(
        &mut self,
        result: Result<(), &str>,
        interrupted: bool,
    ) -> (Option<String>, Vec<String>) {
        let mut lines = Vec::new();
        self.report.status = match result {
            _ if interrupted => "interrupted",
            Ok(()) => "completed",
            Err(_) => "failed",
        };
        let explanation = result
            .err()
            .and_then(|code| reason(code, &self.report.checks));
        // A partial reply is not an answer.
        if result.is_ok() || self.complete || explanation.is_some() {
            let answer = clean(self.reply.trim());
            self.report.answer = (!answer.is_empty()).then_some(answer);
        } else if !self.reply.trim().is_empty() {
            lines.extend(self.comment());
            lines.push("The reply above is incomplete.".into());
        }
        self.report.error = result.err().map(Into::into);
        if self.unpriced {
            self.report.usd_micros = None;
        }
        lines.extend(explanation.map(Into::into));
        (self.report.answer.clone(), lines)
    }

    pub(super) fn finish(
        mut self,
        result: &Result<(), Refusal>,
        interrupted: bool,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let outcome = result.as_ref().map(|_| ()).map_err(|e| e.code.as_str());
        let (answer, lines) = self.settle(outcome, interrupted);
        if self.format == Format::Text {
            note(&lines);
        }
        if let (Some(path), Some(answer)) = (&self.file, &answer) {
            std::fs::write(path, format!("{answer}\n"))
                .map_err(|error| format!("Cannot save the answer to {path:?}: {error}"))?;
        } else if let Some(path) = &self.file {
            eprintln!("There is no answer to save, so {path:?} was not written.");
        }
        let mut out = io::stdout().lock();
        match self.format {
            Format::Text => {
                if let Some(answer) = answer {
                    writeln!(out, "{answer}")?;
                }
            }
            Format::Json => write_line(&mut out, &self.report)?,
            Format::StreamJson => {}
        }
        out.flush()?;
        Ok(())
    }
}

fn note(lines: &[String]) {
    let mut err = io::stderr().lock();
    for line in lines {
        // Progress is optional. A closed stream must not stop the task.
        let _ = writeln!(err, "{}", clean(line));
    }
}

/// Write one JSON value per line.
pub(super) fn write_line(mut out: impl Write, value: &impl Serialize) -> Result<(), RunError> {
    serde_json::to_writer(&mut out, value).map_err(|_| failed())?;
    out.write_all(b"\n")
        .and_then(|()| out.flush())
        .map_err(|_| failed())
}

#[cfg(test)]
mod tests;
