#[cfg(test)]
use crate::access::NAME;
use crate::{ApprovalReply, approvals::Action, capture::RunLog};
use ievolve_authz::{Approval, Decision, Layer, PermissionMode, Policy, decide};
use ievolve_core::{AgentEvent, Effect, RunError, ToolCall, ToolOutput};
use ievolve_sandbox::{Job, Update};
use ievolve_store::redact::redact;
use ievolve_supervisor::Session;
use ievolve_tools::{Terminal, TerminalAction};
use secrecy::SecretString;
use serde_json::json;
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, OnceLock},
    time::Instant,
};

/// When to ask about a command, and what the user can choose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Confirm {
    /// Always ask, for this call only. It can send data or publish work.
    Always,
    /// Ask as the permission mode requires, for this call only.
    Each,
    /// Like `Each`. The user can also allow identical commands for the session.
    Session,
}

pub(crate) struct Gate {
    pub commands: Arc<Commands>,
    pub channel: crate::interaction::Channel,
    pub mode: PermissionMode,
    pub plan: bool,
    pub available: OnceLock<bool>,
}

impl Gate {
    fn isolation_available(&self) -> bool {
        *self.available.get_or_init(|| {
            ievolve_sandbox::ProjectSandbox::new(self.commands.root.root(), &self.commands.tools)
                .check_paths()
                .is_ok()
                && ievolve_sandbox::self_check().is_ok()
        })
    }

    /// A direct edit can be reviewed before this turn needs any process.
    /// Keep an unknown boundary unknown. A failed check still clears grants.
    pub(crate) fn single_edit_only(&self, interactive: bool) -> bool {
        interactive
            && self.mode == PermissionMode::Ask
            && (self.available.get().is_none() || !self.sandbox())
    }

    pub(crate) fn sandbox(&self) -> bool {
        let ready = self.mode != PermissionMode::ReadOnly && self.isolation_available();
        if !ready {
            self.commands.control.approvals.clear();
        }
        ready
    }
    /// The user's own settings are the approval for a hook. It runs without a
    /// network in a disposable copy, so the mode only limits publishing edits.
    /// Policy denials still apply, and there is no fallback to the host.
    pub(crate) fn hook_allowed(&self) -> Result<bool, RunError> {
        self.commands.ensure_running()?;
        let evaluation = self.commands.policy.evaluate(&[Effect::Unknown]);
        Ok(evaluation.sandbox.is_some()
            && evaluation.decision != Decision::Deny
            && self.isolation_available())
    }

    pub(crate) fn authorize(
        &self,
        call: &ToolCall,
        confirm: Confirm,
    ) -> Result<Option<ToolOutput>, RunError> {
        self.authorize_command(call, confirm, "")
    }

    /// The mode for the next command. An uncertain result or an earlier
    /// refusal requires an approval for each one, because a shell command can
    /// express the same action in different ways.
    pub(crate) fn command_mode(&self) -> Result<PermissionMode, RunError> {
        let session = self.commands.session()?;
        let uncertain = !session.uncertain_commands().is_empty();
        if uncertain {
            self.commands.control.approvals.clear();
        }
        Ok(match self.mode {
            PermissionMode::Auto if uncertain || !session.declined().is_empty() => {
                PermissionMode::Ask
            }
            mode => mode,
        })
    }

    pub(crate) fn authorize_command(
        &self,
        call: &ToolCall,
        confirm: Confirm,
        scope: &str,
    ) -> Result<Option<ToolOutput>, RunError> {
        self.commands.ensure_running()?;
        if self.commands.control.pause_pending() {
            return Ok(Some(ToolOutput::skipped_for_pause()));
        }
        if self
            .commands
            .session()?
            .refusals()
            .contains(&Effect::Unknown)
        {
            return Ok(Some(failure(
                "The user refused command execution for this session.",
            )));
        }
        let evaluation = self.commands.policy.evaluate(&[Effect::Unknown]);
        let effects = &evaluation.effects;
        let action = Action::Command {
            name: call.name.clone(),
            arguments: call.arguments.get().to_owned(),
            scope: scope.to_owned(),
            effects: effects.clone(),
        };
        let approvals = &self.commands.control.approvals;
        if approvals.declined(&action) {
            return Ok(Some(failure(
                "The user declined this exact command. Do not repeat it or try another route.",
            )));
        }
        let mode = match self.command_mode()? {
            PermissionMode::Auto if confirm == Confirm::Always => PermissionMode::Ask,
            mode => mode,
        };
        let decision = decide(mode, self.plan, self.sandbox(), &evaluation);
        self.commands.ensure_running()?;
        match decision {
            Decision::Deny => {
                let reason = if self.commands.files_only {
                    "Commands are disabled for this file review."
                } else if self.commands.tools_changed {
                    "Sandbox tool folders need review. The command was not run."
                } else if self.mode == PermissionMode::Ask && self.available.get() == Some(&false) {
                    "The command sandbox is unavailable. The command was not run."
                } else {
                    "Only file reads are available. The command was not run."
                };
                return Ok(Some(failure(reason)));
            }
            Decision::Ask => {
                self.commands.checked_key(call)?;
                let offer = confirm == Confirm::Session && {
                    let session = self.commands.session()?;
                    session.declined().is_empty() && session.uncertain_commands().is_empty()
                };
                if offer && approvals.allows(&action) {
                    return Ok(None);
                }
                let describe = || format!("{} {}{scope}", call.name, call.arguments.get());
                let request = describe();
                let approval = Approval::new(&request, effects, call.arguments.get().as_bytes());
                let reply = self.channel.approve_with(
                    AgentEvent::ApprovalRequested {
                        request,
                        effects: effects.clone(),
                    },
                    None,
                    crate::interaction::ApprovalScope::standard(offer),
                )?;
                if self.commands.control.pause_pending() {
                    return Ok(Some(ToolOutput::skipped_for_pause()));
                }
                // An explicit refusal is durable even if Esc races the reply.
                if let Some(ApprovalReply::Refuse(_)) = reply {
                    self.commands.session()?.decline(effects)?;
                    approvals.decline(action.clone());
                }
                self.commands.ensure_running()?;
                let Some(reply) = reply.filter(ApprovalReply::allows) else {
                    return Ok(Some(failure(
                        "Command not approved. Do not try another route.",
                    )));
                };
                if !approval.matches(&describe(), effects, call.arguments.get().as_bytes()) {
                    return Ok(Some(failure("Action changed. Request a new approval.")));
                }
                if reply == ApprovalReply::Session {
                    approvals.allow(action);
                }
            }
            Decision::Allow => {}
        }
        Ok(None)
    }
}
pub(crate) fn needs_git_confirmation(command: &str) -> bool {
    command
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| matches!(word, "commit" | "push"))
}

pub(crate) fn shell_confirmation(command: &str) -> Confirm {
    if needs_git_confirmation(command) {
        Confirm::Always
    } else {
        Confirm::Session
    }
}

impl Terminal for Gate {
    fn perform(&self, call: &ToolCall, action: TerminalAction) -> Result<ToolOutput, RunError> {
        let confirm = match &action {
            TerminalAction::Shell { command, .. } => shell_confirmation(command),
            // A process ID can name another job later.
            _ => Confirm::Each,
        };
        if let Some(blocked) = self.authorize(call, confirm)? {
            return Ok(blocked);
        }
        self.commands.perform(call, action)
    }
}

struct Background {
    label: String,
    job: Job,
}

// Arguments, assignments and shell syntax can contain secrets or terminal
// control sequences. Only display a plain executable name.
fn job_label(command: &str, key: &SecretString) -> String {
    redact(command, key)
        .split_whitespace()
        .next()
        .filter(|word| {
            word.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/_.+-".contains(&b))
        })
        .and_then(|word| word.rsplit('/').next())
        .filter(|name| !name.is_empty() && name.len() <= 80)
        .unwrap_or("shell")
        .to_owned()
}

pub(crate) struct Commands {
    pub(crate) control: crate::Control,
    pub(crate) root: ievolve_tools::Project,
    pub(crate) policy: Policy,
    pub(crate) log: RunLog,
    /// Tells the active controller what a command does.
    pub(crate) updates: Option<tokio::sync::mpsc::UnboundedSender<crate::ToolUpdate>>,
    jobs: Mutex<BTreeMap<String, Background>>,
    // Drop background jobs before releasing the directory handles.
    pub(crate) tools: crate::SandboxToolGrant,
    pub(crate) tools_changed: bool,
    pub(crate) files_only: bool,
}

fn error(code: &str) -> RunError {
    RunError { code: code.into() }
}
fn unavailable<T>(_: T) -> RunError {
    error("sandbox_unavailable")
}
pub(crate) fn failure(reason: &str) -> ToolOutput {
    ToolOutput {
        image: None,
        ok: false,
        output: reason.into(),
    }
}

// The opt-in command capability permits only sandboxed actions and project
// reads. Neither a repository setting nor a command can add host permissions.
pub(crate) fn policy(root: &Path) -> Result<Policy, RunError> {
    let read_only = Layer::new(Decision::Deny)
        .with(Effect::Read(".".into()), Decision::Allow)
        .with(Effect::Unknown, Decision::Allow);
    Policy::new(root, read_only.clone(), read_only.clone(), read_only).map_err(unavailable)
}

pub(crate) fn stage(
    project: &ievolve_tools::Project,
    rules: &Policy,
    key: &SecretString,
) -> Result<Vec<(String, String)>, RunError> {
    stage_measured(project, rules, key, &mut Default::default())
}

pub(crate) fn stage_measured(
    project: &ievolve_tools::Project,
    rules: &Policy,
    key: &SecretString,
    stats: &mut ievolve_tools::ScanStats,
) -> Result<Vec<(String, String)>, RunError> {
    masked_inputs(permitted_inputs(project, rules, key, stats)?, key)
}

type Source = Vec<(std::path::PathBuf, Vec<u8>)>;

fn permitted_inputs(
    project: &ievolve_tools::Project,
    rules: &Policy,
    key: &SecretString,
    stats: &mut ievolve_tools::ScanStats,
) -> Result<Source, RunError> {
    let check = rules.evaluate(&[Effect::Unknown]);
    let limits = check
        .sandbox
        .filter(|_| check.decision == Decision::Allow)
        .ok_or_else(|| error("sandbox_denied"))?;
    project.measured_files(
        |relative| {
            let name = relative.to_string_lossy();
            redact(&name, key) == name && limits.permits(&Effect::Read(relative.into()))
        },
        stats,
    )
}

fn masked_inputs(files: Source, key: &SecretString) -> Result<Vec<(String, String)>, RunError> {
    files
        .into_iter()
        .map(|(path, bytes)| {
            let name = path
                .to_str()
                .ok_or_else(|| error("invalid_path"))?
                .replace('\\', "/");
            let text = std::str::from_utf8(&bytes).map_err(unavailable)?;
            Ok((name, redact(text, key)))
        })
        .collect()
}

pub(crate) fn update(mut value: Update, stopped: bool) -> ToolOutput {
    if value.status.is_some_and(|code| code != 0) && !stopped {
        let lower = value.output.to_ascii_lowercase();
        if [
            "network is unreachable",
            "failed to connect",
            "name resolution",
            "could not resolve",
            "connection refused",
            "proxy",
            "network unreachable",
            "no route to host",
            "couldn't connect",
            "curl: (",
            "403 forbidden",
        ]
        .iter()
        .any(|s| lower.contains(s))
        {
            value.output.push_str("\nDirect network access is blocked. Programs that ignore the proxy cannot connect. Approved foreground downloads must use HTTP GET through the proxy. The host uses HTTPS.");
        }
    }
    ToolOutput {
        image: None,
        ok: stopped || value.status.is_none_or(|s| s == 0),
        output: json!({"output":value.output,"exit":value.status}).to_string(),
    }
}

impl Commands {
    pub fn controlled(
        root: &Path,
        log: RunLog,
        control: crate::Control,
        tools: crate::SandboxToolGrant,
    ) -> Result<Self, RunError> {
        Ok(Self {
            control,
            tools,
            ..Self::new(root, log)?
        })
    }

    pub(crate) fn command_begins(&self, id: &str, command: &str, key: &SecretString) -> Instant {
        self.report(crate::ToolUpdate::Started {
            id: id.into(),
            command: redact(command, key),
        });
        Instant::now()
    }

    /// The output must already be masked.
    pub(crate) fn command_ends(
        &self,
        id: &str,
        output: &ToolOutput,
        started: Instant,
        key: &SecretString,
    ) {
        self.report(crate::ToolUpdate::finished(
            id,
            output,
            started.elapsed(),
            key,
        ));
    }

    /// Leave out files that cannot be shown safely.
    pub(crate) fn files_written(
        &self,
        id: &str,
        applied: &[crate::changes::Replacement],
        key: &SecretString,
    ) {
        let files: Vec<_> = applied
            .iter()
            .filter_map(|file| file.preview(key).ok().flatten())
            .filter(|file| file.before.as_deref() != Some(&file.after))
            .collect();
        if !files.is_empty() {
            self.report(crate::ToolUpdate::Edited {
                id: id.into(),
                files,
            });
        }
    }

    // Nobody has to be present, and a slow reader must not delay a command.
    fn report(&self, update: crate::ToolUpdate) {
        if let Some(updates) = &self.updates {
            let _ = updates.send(update);
        }
    }

    pub(crate) fn session(&self) -> Result<MutexGuard<'_, Session>, RunError> {
        self.log.session.lock().map_err(|_| error("session_failed"))
    }

    pub(crate) fn ensure_running(&self) -> Result<(), RunError> {
        if self.control.cancelled() {
            return Err(error("interrupted"));
        }
        Ok(())
    }

    // The UI tick must never wait for process I/O or consume pending output.
    pub fn refresh_jobs(&self) {
        if let Ok(jobs) = self.jobs.try_lock() {
            let active = jobs
                .iter()
                .filter(|(_, entry)| !entry.job.is_finished())
                .map(|(id, entry)| format!("{id} {}", entry.label))
                .collect::<Vec<_>>();
            if self.control.jobs() != active {
                self.control.jobs_changed(active);
            }
        }
    }

    pub fn new(root: &Path, log: RunLog) -> Result<Self, RunError> {
        Ok(Self {
            control: crate::Control::default(),
            root: ievolve_tools::Project::open(root)?,
            policy: policy(root)?,
            log,
            updates: None,
            tools: Default::default(),
            tools_changed: false,
            files_only: false,
            jobs: Mutex::default(),
        })
    }

    fn dispatch(&self, action: TerminalAction, key: &SecretString) -> Result<ToolOutput, RunError> {
        let mut jobs = self.jobs.lock().map_err(unavailable)?;
        if self.control.pause_pending() {
            return Ok(ToolOutput::skipped_for_pause());
        }
        let missing = || failure("Unknown or finished process.");
        Ok(match action {
            TerminalAction::Shell {
                command,
                background,
            } => {
                if background && jobs.len() >= 4 {
                    return Ok(failure("Background process limit reached."));
                }
                let snapshot = stage(&self.root, &self.policy, key)?;
                let cancelled = || self.control.cancelled();
                let failed = |e| {
                    if cancelled() {
                        error("interrupted")
                    } else {
                        unavailable(e)
                    }
                };
                if self.control.pause_pending() {
                    return Ok(ToolOutput::skipped_for_pause());
                }
                let job = ievolve_sandbox::ProjectSandbox::new(self.root.root(), &self.tools)
                    .spawn(snapshot, &command, background, cancelled)
                    .map_err(failed)?;
                if background {
                    let mut bytes = [0; 16];
                    getrandom::fill(&mut bytes).map_err(unavailable)?;
                    let id = hex::encode(bytes);
                    let output = json!({"id":id}).to_string();
                    jobs.insert(
                        id,
                        Background {
                            label: job_label(&command, key),
                            job,
                        },
                    );
                    ToolOutput {
                        image: None,
                        ok: true,
                        output,
                    }
                } else {
                    drop(jobs);
                    update(job.wait_cancellable(cancelled).map_err(failed)?, false)
                }
            }
            TerminalAction::Read { id } => {
                let Some(entry) = jobs.get_mut(&id) else {
                    return Ok(missing());
                };
                let next = entry.job.poll().map_err(unavailable)?;
                if next.status.is_some() {
                    jobs.remove(&id);
                }
                update(next, false)
            }
            TerminalAction::Send { id, input } => {
                let Some(entry) = jobs.get_mut(&id) else {
                    return Ok(missing());
                };
                entry.job.send(&input).map_err(unavailable)?;
                ToolOutput {
                    image: None,
                    ok: true,
                    output: "Input sent.".into(),
                }
            }
            TerminalAction::Stop { id } => {
                let Some(entry) = jobs.remove(&id) else {
                    return Ok(missing());
                };
                update(entry.job.stop().map_err(unavailable)?, true)
            }
        })
    }

    // On journal or credential failure the owned job handles must still die.
    pub fn shutdown(&self) -> Result<(), RunError> {
        let ids: Vec<_> = self
            .jobs
            .lock()
            .map_err(unavailable)?
            .keys()
            .cloned()
            .collect();
        let mut result = Ok(());
        for id in ids {
            let call = ToolCall {
                call_id: format!("cleanup-{id}"),
                name: "process".into(),
                arguments: serde_json::value::to_raw_value(
                    &json!({"id":id,"action":"stop","input":""}),
                )
                .map_err(unavailable)?,
            };
            if let Err(e) = self.perform(&call, TerminalAction::Stop { id }) {
                result = Err(e);
            }
        }
        self.jobs.lock().map_err(unavailable)?.clear();
        self.control.jobs_changed(vec![]);
        result
    }
    pub(crate) fn checked_key(&self, call: &ToolCall) -> Result<SecretString, RunError> {
        let key = self
            .log
            .vault
            .redaction_key()
            .map_err(|_| error("credential_unavailable"))?;
        if redact(call.arguments.get(), &key) != call.arguments.get()
            || redact(&call.call_id, &key) != call.call_id
        {
            return Err(error("sensitive_command"));
        }
        Ok(key)
    }
}

impl Terminal for Commands {
    fn perform(&self, call: &ToolCall, action: TerminalAction) -> Result<ToolOutput, RunError> {
        // Shutdown still has to record and stop all handles after Esc.
        if !matches!(action, TerminalAction::Stop { .. }) {
            self.ensure_running()?;
        }
        let key = self.checked_key(call)?;
        let session = || self.log.session.lock().map_err(|_| error("session_failed"));
        session()?.command_started(call)?;
        let started = match &action {
            TerminalAction::Shell { command, .. } => {
                Some(self.command_begins(&call.call_id, command, &key))
            }
            _ => None,
        };
        let result = self.dispatch(action, &key);
        self.refresh_jobs();
        let mut output = match &result {
            Ok(value) => value.clone(),
            Err(e) if e.code == "interrupted" => failure("Command interrupted."),
            Err(_) => failure("The sandbox could not run the operation."),
        };
        output.output = redact(&output.output, &key);
        if let Some(started) = started {
            self.command_ends(&call.call_id, &output, started, &key);
        }
        session()?.command_finished(&call.call_id, &output)?;
        result.map(|_| output)
    }
}

#[cfg(test)]
mod controls;

#[cfg(test)]
mod reuse;

#[cfg(test)]
mod tests {
    use super::*;
    use ievolve_core::Effect;
    use std::fs;

    #[test]
    fn project_copy_honors_the_narrowest_policy_and_masks_tokens()
    -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        fs::write(root.join("sample"), "user supplied-key")?;
        fs::write(root.join(".gitignore"), "hidden\n")?;
        fs::write(root.join("hidden"), "not visible")?;
        fs::write(root.join("blocked"), "manually refused")?;
        let mut rules = policy(root)?;
        rules.refuse(Effect::Read("blocked".into()))?;
        let evaluation = rules.evaluate(&[Effect::Unknown]);
        assert_eq!(evaluation.decision, Decision::Allow);
        let limits = evaluation.sandbox.ok_or("missing sandbox restrictions")?;
        assert!(!limits.permits(&Effect::Write("sample".into())));
        assert!(!limits.permits(&Effect::Connect {
            host: "example.com".into(),
            port: 443
        }));
        let copy: BTreeMap<_, _> = stage(
            &ievolve_tools::Project::open(root)?,
            &rules,
            &"supplied-key".into(),
        )?
        .into_iter()
        .collect();
        assert_eq!(copy.get("sample").ok_or("sample")?, "user [REDACTED]");
        for file in ["blocked", "hidden"] {
            assert!(!copy.contains_key(file));
        }
        assert_eq!(
            fs::read_to_string(root.join("sample"))?,
            "user supplied-key"
        );
        Ok(())
    }
}
