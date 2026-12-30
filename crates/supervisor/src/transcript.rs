//! Read-only desktop transcript of an authenticated journal prefix.
use crate::{History, Observation, Record, Session, storage_error};
use ievolve_core::{AgentEvent, RunError};
use ievolve_store::{Store, StoreError, credentials::Credentials, redact::redact};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandStatus {
    Running,
    Succeeded,
    Failed,
    Uncertain,
}

pub struct RecordedCommand {
    pub text: String,
    pub status: CommandStatus,
    pub exit: Option<i32>,
    pub verification: bool,
}

pub struct Transcript {
    /// Resolved from the same journal prefix as the visible events.
    pub selection: Option<(String, String)>,
    pub failure: Option<String>,
    pub agent: Option<String>,
    pub receipt: Option<String>,
    pub pending_publication: Option<crate::PublicationIntent>,
    pub checks: Vec<ievolve_core::Check>,
    pub project_checks: std::collections::HashSet<String>,
    pub commands: Vec<RecordedCommand>,
    pub plan: Vec<String>,
    pub mappings: std::collections::HashMap<String, Option<u32>>,
    pub scope: Option<crate::TaskScope>,
    pub planning: bool,
    pub proposed: bool,
    pub checkpoint: Option<usize>,
    /// Public event frames keep their original sequence numbers across undo.
    pub events: Vec<(u64, AgentEvent)>,
    /// Redacted user messages, positioned after the given public event.
    pub inputs: Vec<(u64, Input)>,
    /// One output per terminal completion or verifier receipt, in journal order.
    pub output: Vec<String>,
    /// The current task's authenticated endpoints, when safe to compare.
    pub snapshots: Option<(String, String)>,
    /// The endpoints of all messages, and whether earlier ones are left out
    /// because something else changed the files.
    pub session: (Option<(String, String)>, bool),
    /// The numbers of the messages that undo can go back to.
    pub undoable: std::ops::RangeInclusive<usize>,
}

/// A message that someone typed at the terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Input {
    /// As redacted when it was stored.
    pub text: String,
    /// Unknown for older sessions.
    pub pasted: Option<bool>,
}

/// What a list of sessions says about one conversation.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Headline {
    /// The first message, as redacted when it was stored.
    pub text: String,
    /// The task ran without the interface.
    pub command: bool,
    /// Another agent did the work.
    pub agent: Option<String>,
}

fn first_message(request: &ievolve_core::ModelRequest) -> Option<String> {
    request.items.iter().find_map(|item| {
        let message: serde_json::Value = serde_json::from_str(item.raw.get()).ok()?;
        if message["role"] != "user" {
            return None;
        }
        let content = &message["content"];
        let text = content.as_str().or_else(|| content[0]["text"].as_str())?;
        Some(text.to_owned())
    })
}

fn visible(root: &Path, id: &str) -> Result<(), RunError> {
    if Store::listed_sessions(root)
        .map_err(storage_error)?
        .iter()
        .any(|session| session.id == id)
    {
        Ok(())
    } else {
        Err(storage_error(StoreError::Missing))
    }
}

fn terminal_output(text: &str) -> String {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Terminal {
        output: String,
        exit: serde_json::Value,
    }
    // The native verifier appends a diagnostic after a 126 or 127 exit.
    // Decode just the outer envelope and retain that diagnostic verbatim.
    let (body, suffix) = text.split_at(text.find('\n').unwrap_or(text.len()));
    if body.trim_start().starts_with('{')
        && let Ok(mut value) = serde_json::from_str::<Terminal>(body)
        && (value.exit.is_number() || value.exit.is_null())
        && (suffix.is_empty() || matches!(value.exit.as_i64(), Some(126 | 127)))
    {
        value.output.push_str(suffix);
        return redact(&value.output, &"".into());
    }
    redact(text, &"".into())
}

// Read a command only from an execution intent. An approval request can
// be denied, and neither process input nor a tool's reply is a command.
fn command(
    state: &History,
    result: Option<(&ievolve_core::ToolOutput, bool)>,
) -> Option<RecordedCommand> {
    let call = &state.pending.as_ref()?.call;
    if !matches!(call.name.as_str(), "shell" | "run_check") {
        return None;
    }
    let args: serde_json::Value = serde_json::from_str(call.arguments.get()).ok()?;
    if args.get("hook").is_some() || args.get("pack").is_some() {
        return None;
    }
    let text = redact(args.get("command")?.as_str()?, &"".into());
    let exit = result.and_then(|(output, _)| {
        let envelope: serde_json::Value = serde_json::from_str(&output.output).ok()?;
        i32::try_from(envelope.get("exit")?.as_i64()?).ok()
    });
    let status = match result {
        None => CommandStatus::Running,
        Some((_, true)) => CommandStatus::Uncertain,
        Some((out, false)) if out.ok && exit.is_none_or(|code| code == 0) => {
            CommandStatus::Succeeded
        }
        _ => CommandStatus::Failed,
    };
    Some(RecordedCommand {
        text,
        status,
        exit,
        verification: call.name == "run_check" && call.call_id.starts_with("accept-"),
    })
}

fn recorded_output(state: &History, record: &Record) -> Option<String> {
    match record {
        // Checked and Summary are display copies of this verifier receipt.
        Record::CheckRecorded { result } => Some(terminal_output(&result.output)),
        Record::CommandFinished { result, .. }
        | Record::PublicationReconciled { result, .. }
        | Record::CommandUncertain { result, .. } => {
            let call = &state.pending.as_ref()?.call;
            if !matches!(call.name.as_str(), "shell" | "process" | "run_check") {
                return None;
            }
            // Hook and pack completions are bookkeeping. The native verifier
            // records its own result separately, even when the command is denied.
            let args: serde_json::Value = serde_json::from_str(call.arguments.get()).ok()?;
            if args.get("hook").is_some()
                || args.get("pack").is_some()
                || (call.name == "run_check" && call.call_id.starts_with("accept-"))
            {
                return None;
            }
            Some(terminal_output(&result.output))
        }
        _ => None,
    }
}

impl Session {
    /// Read the first message without taking a controller lease. Reviews,
    /// subagents and sessions without a message have no headline.
    pub fn headline(
        root: &Path,
        vault: &dyn Credentials,
        id: &str,
    ) -> Result<Option<Headline>, RunError> {
        let records = Store::observe(root, vault, id).map_err(storage_error)?;
        let mut found: Option<Headline> = None;
        let mut conversation = false;
        for bytes in &records {
            match serde_json::from_slice(bytes).map_err(|_| crate::failed())? {
                Record::Event {
                    event: AgentEvent::Session { .. },
                    ..
                } => conversation = true,
                Record::DisplayInput { text, command, .. } if found.is_none() => {
                    found = Some(Headline {
                        text,
                        command,
                        agent: None,
                    });
                }
                Record::DesktopAgent { agent, .. } => {
                    found.get_or_insert_default().agent = Some(agent);
                }
                Record::Forked(seed) => {
                    found = seed.request().and_then(first_message).map(|text| Headline {
                        text,
                        ..Headline::default()
                    });
                }
                // Tasks without the interface used to keep no display input.
                Record::Sent { request, .. } => {
                    if found.is_none() && conversation {
                        found = first_message(&request).map(|text| Headline {
                            text,
                            command: true,
                            agent: None,
                        });
                    }
                    break;
                }
                _ => {}
            }
        }
        visible(root, id)?;
        Ok(found)
    }

    /// Read the messages without taking a controller lease. Tasks that ran
    /// without the interface are left out.
    pub fn inputs(root: &Path, vault: &dyn Credentials, id: &str) -> Result<Vec<Input>, RunError> {
        let mut found = vec![];
        for bytes in Store::observe(root, vault, id).map_err(storage_error)? {
            if let Record::DisplayInput {
                text,
                command: false,
                pasted,
            } = serde_json::from_slice(&bytes).map_err(|_| crate::failed())?
            {
                found.push(Input { text, pasted });
            }
        }
        visible(root, id)?;
        Ok(found)
    }

    /// Observe a single authenticated prefix without taking a controller lease.
    /// A session may have been erased or reserved during the read.
    pub fn transcript(
        root: &Path,
        vault: &dyn Credentials,
        id: &str,
    ) -> Result<Transcript, RunError> {
        visible(root, id)?;
        let records = Store::observe(root, vault, id).map_err(storage_error)?;
        let mut events = Vec::new();
        let mut inputs = Vec::new();
        let mut mappings = std::collections::HashMap::new();
        let mut commands = Vec::new();
        let mut project_checks = std::collections::HashSet::new();
        let mut scope = None;
        let mut agent = None;
        let mut receipt = None;
        let mut failure = None;
        let mut output = Vec::new();
        let history = History::replay(
            &records,
            |observation| {
                if let Observation::Event(sequence, event) = observation {
                    events.push((sequence, event));
                }
            },
            |state, record| {
                if let Record::ChecksUpdated {
                    add,
                    remove,
                    project_count,
                } = record
                {
                    for name in remove {
                        project_checks.remove(name);
                    }
                    for check in add.iter().take(project_count.unwrap_or_default()) {
                        project_checks.insert(check.requirement.clone());
                    }
                }
                if let Record::CommandFinished { result, .. }
                | Record::PublicationReconciled { result, .. }
                | Record::CommandUncertain { result, .. } = record
                    && let Some(entry) = command(
                        state,
                        Some((
                            result,
                            matches!(
                                record,
                                Record::CommandUncertain { .. }
                                    | Record::PublicationReconciled { .. }
                            ),
                        )),
                    )
                {
                    commands.push(entry);
                }
                if let Record::ChangeMapping {
                    revision,
                    criterion,
                } = record
                {
                    mappings.insert(revision.clone(), *criterion);
                }
                if let Record::DesktopScope(value) = record {
                    failure = None;
                    scope = Some(value.clone());
                }
                if let Record::DesktopAgent {
                    agent: name,
                    receipt: id,
                } = record
                {
                    agent = Some(name.clone());
                    failure = None;
                    receipt = id.clone();
                }
                if let Record::DisplayInput { text, pasted, .. } = record {
                    failure = None;
                    let input = Input {
                        text: text.clone(),
                        pasted: *pasted,
                    };
                    inputs.push((state.last_event, input));
                }
                if let Record::DesktopFailure(code) = record {
                    failure = Some(code.clone());
                }
                if let Some(text) = recorded_output(state, record) {
                    output.push(text);
                }
            },
        )?;
        if let Some(entry) = command(&history, None) {
            commands.push(entry);
        }
        let plan = history
            .plan
            .pending()
            .map(|content| vec![content.to_owned()])
            .unwrap_or_else(|| history.progress.display_steps());
        visible(root, id)?;
        Ok(Transcript {
            selection: history.selected(),
            pending_publication: history.batch().cloned(),
            failure,
            agent,
            receipt,
            commands,
            project_checks,
            plan,
            scope,
            planning: !matches!(history.plan, crate::Plan::Inactive),
            proposed: history.plan.pending().is_some(),
            checkpoint: history.current_message(),
            events,
            inputs,
            output,
            snapshots: history.current_snapshots(),
            session: history.session_snapshots(),
            undoable: history.undoable(),
            checks: history.checks.required,
            mappings,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ievolve_core::{Check, CheckResult, ModelRequest, ToolCall, ToolOutput, Verdict};
    use ievolve_store::credentials::CredentialError;
    use secrecy::SecretString;
    use serde_json::json;
    use std::sync::OnceLock;

    type Test = Result<(), Box<dyn std::error::Error>>;

    #[derive(Default)]
    struct Vault(OnceLock<SecretString>);

    impl Credentials for Vault {
        fn save(&self, _: &str, secret: &SecretString) -> Result<(), CredentialError> {
            self.0
                .set(secret.clone())
                .map_err(|_| CredentialError::Unavailable)
        }

        fn get(&self, _: &str) -> Result<SecretString, CredentialError> {
            self.0.get().cloned().ok_or(CredentialError::Missing)
        }
    }

    fn call(id: &str, name: &str, args: serde_json::Value) -> serde_json::Result<ToolCall> {
        Ok(ToolCall {
            call_id: id.into(),
            name: name.into(),
            arguments: serde_json::value::to_raw_value(&args)?,
        })
    }

    fn output(text: &str) -> ToolOutput {
        ToolOutput {
            ok: true,
            output: text.into(),
            image: None,
        }
    }

    #[test]
    fn transcript_only_decodes_a_complete_terminal_envelope_once() {
        for raw in [
            r#"{"output":"only"}"#,
            r#"{"exit":"bad","output":"error"}"#,
            r#"{"exit":null,"output":"ok","other":1}"#,
            r#"["output",0]"#,
            "{\"exit\":0,\"output\":\"ok\"}\ntrailing content",
            "plain terminal output",
        ] {
            assert_eq!(terminal_output(raw), raw);
        }
        let nested = r#"{"exit":0,"output":"keep this whole object"}"#;
        assert_eq!(
            terminal_output(&json!({"exit":0,"output":nested}).to_string()),
            nested
        );
    }

    #[test]
    fn timing_uses_the_existing_cursor_when_resuming_an_older_journal() -> Test {
        let dir = tempfile::tempdir()?;
        let vault = Vault::default();
        let mut session = Session::open(dir.path(), &vault, None)?;
        let id = session.id().to_owned();
        let old: AgentEvent =
            serde_json::from_str(r#"{"ToolFinished":{"id":"legacy-id","ok":true}}"#)?;
        let cursor = session.record_event(&old)?;
        drop(session);
        let mut session = Session::open(dir.path(), &vault, Some(&id))?;
        let event = AgentEvent::Timing(ievolve_core::Timing {
            version: 1,
            run: cursor + 1,
            turn: 1,
            start_ms: 10,
            elapsed_ms: 80,
            outcome: ievolve_core::TimingOutcome::Failed,
            work: ievolve_core::Work::Tool {
                call: 1,
                queued_ms: 10,
                running_ms: 50,
                approval_ms: 30,
                child: None,
            },
        });
        let last = session.record_event(&event)?;
        drop(session);
        let read = |after| Session::events(dir.path(), &vault, &id, after);
        assert_eq!(read(0)?, [(cursor, old), (last, event.clone())]);
        assert_eq!(read(cursor)?, [(last, event)]);
        assert_eq!(read(cursor)?, read(cursor)?);
        assert!(read(last)?.is_empty());
        Ok(())
    }

    #[test]
    fn transcript_excludes_private_tool_and_model_data_while_the_writer_is_active() -> Test {
        let dir = tempfile::tempdir()?;
        let vault = Vault::default();
        let mut session = Session::open(dir.path(), &vault, None)?;
        session.checkpoint(&"1".repeat(40))?;
        let event = AgentEvent::Text("visible".into());
        session.record_event(&event)?;
        let request: ModelRequest = serde_json::from_value(json!({
            "model": "sample", "effort": "none", "max_output_tokens": 20,
            "items": [{"type":"message", "content":"private model input"}], "tools": []
        }))?;
        session.sent(&request, b"private wire body")?;
        session.read_started(&call("r", "read", json!({}))?)?;
        let mut private = output("private read");
        private.image = Some("private image".into());
        session.read_finished("r", &private)?;
        session.file_started(&call("f", "edit", json!({"path":"x"}))?, None, b"private")?;
        session.command_finished("f", &output("private edit"))?;
        session.proposal_started(
            &call("d", "delegate_edit", json!({}))?,
            &[("x", None, b"change")],
        )?;
        session.proposal_finished("d", &output("private proposal"), 1)?;
        for name in ["web_search", "web_fetch", "mcp_call", "write", "edit"] {
            session.command_started(&call(name, name, json!({}))?)?;
            session.command_finished(name, &output("private operation"))?;
        }
        session.command_started(&call("s", "shell", json!({"command":"echo sample"}))?)?;
        session.command_finished("s", &output(&format!("printed sk-{}", "x".repeat(20))))?;
        session.command_started(&call("p", "process", json!({"action":"poll"}))?)?;
        session.accept_unknown("p", &output("interrupted"))?;
        let transcript = Session::transcript(dir.path(), &vault, session.id())?;
        assert_eq!(transcript.events, vec![(1, event)]);
        assert_eq!(transcript.output, ["printed [REDACTED]", "interrupted"]);
        assert_eq!(transcript.commands.len(), 1);
        assert_eq!(transcript.commands[0].text, "echo sample");
        assert_eq!(session.last_sequence(), 1);
        Ok(())
    }

    #[test]
    fn transcript_preserves_repeated_checks_without_counting_their_event_copies() -> Test {
        let dir = tempfile::tempdir()?;
        let vault = Vault::default();
        let mut session = Session::open(dir.path(), &vault, None)?;
        let check_output = "passed\n\x1b[32msecond\x1b[0m\n{\"exit\":0,\"output\":\"keep me\"}";
        let result = CheckResult {
            evidence: None,
            check: Check {
                shell: ievolve_core::CheckShell::PosixSh,
                requirement: "suite".into(),
                command: "make test".into(),
            },
            started_ms: 1,
            duration_ms: 2,
            verdict: Verdict::Passed,
            output: json!({"exit":0,"output":check_output}).to_string(),
        };
        session.add_project_checks(std::slice::from_ref(&result.check))?;
        for (id, name, args) in [
            (
                "hook-1",
                "shell",
                json!({"hook":"setup", "command":"setup"}),
            ),
            (
                "pack-2",
                "run_check",
                json!({"pack":"sample","check":"test"}),
            ),
        ] {
            session.command_started(&call(id, name, args)?)?;
            session.command_finished(id, &output("private diagnostic"))?;
        }
        session.command_started(&call("tool", "run_check", json!({"command":"make test"}))?)?;
        session.command_finished("tool", &output(r#"{"output":"tool result","exit":null}"#))?;
        let id = format!("accept-{}", "1".repeat(32));
        session.command_started(&call(&id, "run_check", json!({"command":"make test"}))?)?;
        session.command_finished(&id, &output(&result.output))?;
        session.record_check(&result)?;
        session.record_event(&AgentEvent::Checked(result.clone()))?;
        session.command_started(&call("last", "shell", json!({"command":"echo end"}))?)?;
        session.command_finished("last", &output(r#"{"exit":0,"output":"end"}"#))?;
        session.record_check(&result)?;
        session.record_event(&AgentEvent::Summary {
            changed: vec![],
            checks: vec![result],
            verdict: Verdict::Passed,
        })?;
        let transcript = Session::transcript(dir.path(), &vault, session.id())?;
        assert_eq!(
            transcript
                .commands
                .iter()
                .map(|c| c.text.as_str())
                .collect::<Vec<_>>(),
            ["make test", "make test", "echo end"]
        );
        assert!(transcript.commands[1].verification);
        assert_eq!(transcript.commands[1].exit, Some(0));
        assert_eq!(
            transcript.output,
            ["tool result", check_output, "end", check_output]
        );
        assert_eq!(
            transcript.events,
            Session::events(dir.path(), &vault, session.id(), 0)?
        );
        Ok(())
    }

    #[test]
    fn interrupted_command_is_never_a_success_and_input_is_not_command_text() -> Test {
        let dir = tempfile::tempdir()?;
        let vault = Vault::default();
        let mut session = Session::open(dir.path(), &vault, None)?;
        let command = call(
            "run",
            "shell",
            json!({"command":"echo test","input":"hidden"}),
        )?;
        session.command_started(&command)?;
        let current = Session::transcript(dir.path(), &vault, session.id())?;
        assert_eq!(current.commands[0].status, CommandStatus::Running);
        session.accept_unknown("run", &output("uncertain"))?;
        let last = Session::transcript(dir.path(), &vault, session.id())?;
        assert_eq!(last.commands.len(), 1);
        assert_eq!(last.commands[0].text, "echo test");
        assert_eq!(last.commands[0].status, CommandStatus::Uncertain);
        Ok(())
    }

    #[test]
    fn transcript_rewinds_the_comparison_but_keeps_the_audit_log() -> Test {
        let dir = tempfile::tempdir()?;
        let vault = Vault::default();
        let mut session = Session::open(dir.path(), &vault, None)?;
        let id = session.id().to_owned();
        let read = || Session::transcript(dir.path(), &vault, &id);
        let [a, b, c, d] = ["a", "b", "c", "d"].map(|s| s.repeat(40));
        assert!(read()?.snapshots.is_none());
        session.checkpoint(&a)?;
        session.snapshot_taken(&b)?;
        session.checkpoint(&b)?;
        session.record_event(&AgentEvent::Text("second task".into()))?;
        session.snapshot_taken(&c)?;
        assert_eq!(read()?.snapshots, Some((b.clone(), c.clone())));
        assert_eq!(read()?.session, (Some((a.clone(), c.clone())), false));
        assert_eq!(read()?.undoable, 1..=2);
        session.rewind(2)?;
        session.record_event(&AgentEvent::Rewound { message: 2 })?;
        let rewound = read()?;
        assert_eq!(rewound.snapshots, Some((a, b)));
        assert_eq!(rewound.events.len(), 2);
        session.diverged()?;
        session.snapshot_taken(&c)?;
        assert!(read()?.snapshots.is_none());
        // Changes from elsewhere never count as changes of the session.
        assert_eq!(read()?.session, (None, true));
        assert!(read()?.undoable.is_empty());
        session.checkpoint(&c)?;
        session.snapshot_taken(&d)?;
        assert_eq!(read()?.session, (Some((c, d)), true));
        assert_eq!(read()?.undoable, 2..=2);
        Ok(())
    }

    #[test]
    fn transcript_preserves_a_startup_advisory_after_the_verifier_envelope() {
        let raw = format!(
            "{}\nCheck failed to start",
            json!({"exit":127,"output":"missing\nprogram"})
        );
        assert_eq!(
            terminal_output(&raw),
            "missing\nprogram\nCheck failed to start"
        );
    }

    #[test]
    fn transcript_hides_missing_session_ids_without_creating_any_state() -> Test {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("uninitialized");
        let result = Session::transcript(&root, &Vault::default(), &"0".repeat(32));
        assert_eq!(
            result.err().map(|e| e.code).as_deref(),
            Some("session_missing")
        );
        assert!(!root.exists());
        Ok(())
    }
}
