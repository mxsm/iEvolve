//! A read can be retried after an interruption. Persist its intent before
//! accessing project text and its masked output before returning to the kernel.
use crate::capture::RunLog;
use ievolve_core::{
    AgentEvent, BoxFut, Effect, RetrySafety, RunError, Tool, ToolCall, ToolOutput, ToolSpec,
};
use ievolve_store::{credentials::Credentials, redact::redact};
use ievolve_supervisor::Session;
use secrecy::SecretString;
use std::{path::Path, sync::Arc};
use tokio::task::spawn_blocking;

struct Reader {
    control: crate::Control,
    channel: Option<crate::interaction::Channel>,
    inner: Arc<dyn Tool>,
    log: RunLog,
}

fn failed<T>(_: T) -> RunError {
    RunError {
        code: "session_failed".into(),
    }
}

fn key(vault: &dyn Credentials, call: &ToolCall) -> Result<SecretString, RunError> {
    let secret = vault.redaction_key().map_err(|_| RunError {
        code: "credential_unavailable".into(),
    })?;
    if redact(call.arguments.get(), &secret) != call.arguments.get()
        || redact(&call.call_id, &secret) != call.call_id
    {
        return Err(RunError {
            code: "sensitive_read".into(),
        });
    }
    Ok(secret)
}

fn effects(tool: &dyn Tool, call: &ToolCall) -> Result<Vec<Effect>, RunError> {
    let effects = tool.effects(call)?;
    if tool.spec().retry != RetrySafety::Repeatable
        || !matches!(effects.as_slice(), [Effect::Read(_)])
    {
        return Err(failed(()));
    }
    Ok(effects)
}

async fn read(
    tool: &dyn Tool,
    call: &ToolCall,
    secret: &SecretString,
) -> Result<ToolOutput, RunError> {
    let mut result = tool.run(call).await?;
    result.output = redact(&result.output, secret);
    Ok(result)
}

impl Tool for Reader {
    fn spec(&self) -> &ToolSpec {
        self.inner.spec()
    }

    fn independent_read(&self, effects: &[Effect]) -> bool {
        self.inner.independent_read(effects)
    }

    fn effects(&self, call: &ToolCall) -> Result<Vec<Effect>, RunError> {
        effects(self.inner.as_ref(), call)
    }

    fn run<'a>(&'a self, call: &'a ToolCall) -> BoxFut<'a, Result<ToolOutput, RunError>> {
        Box::pin(async move {
            let effects = self.effects(call)?;
            let channel = self.channel.clone();
            let control = self.control.clone();
            let log = self.log.clone();
            let pending = call.clone();
            let secret = spawn_blocking(ievolve_core::CallMetrics::carry(move || {
                let secret = key(log.vault.as_ref(), &pending)?;
                if pending.name == "read" && let [Effect::Read(path)] = effects.as_slice()
                    && path.to_str().is_some_and(ievolve_tools::image_path)
                {
                    let refused = || log.session.lock().map(|s| s.refusals().contains(&effects[0])).map_err(failed);
                    if refused()? {
                        return Ok::<_, RunError>(None);
                    }
                    let Some(channel) = channel else { return Ok(None) };
                    let reply = channel.approve(AgentEvent::ApprovalRequested {
                        request: format!("Send project image {path:?} to the model? Visible secrets in pixels cannot be redacted."),
                        effects: effects.clone(),
                    })?;
                    if control.pause_pending() {return Ok(None);}
                    if !reply.as_ref().is_some_and(crate::ApprovalReply::allows) {
                        if let Some(crate::ApprovalReply::Refuse(_)) = reply {
                            log.session.lock().map_err(failed)?.refuse(&effects)?;
                        }
                        return Ok(None);
                    }
                    if refused()? {
                        return Ok(None);
                    }
                }
                log.session.lock().map_err(failed)?.read_started(&pending)?;
                Ok::<_, RunError>(Some(secret))
            }))
            .await
            .map_err(failed)??;

            let Some(secret) = secret else {
                if self.control.pause_pending() {
                    return Ok(ToolOutput::skipped_for_pause());
                }
                return Ok(crate::terminal::failure(
                    "Image read not approved. Do not retry.",
                ));
            };
            let result = read(self.inner.as_ref(), call, &secret).await?;
            let session = self.log.session.clone();
            let id = call.call_id.clone();
            spawn_blocking(move || {
                session
                    .lock()
                    .map_err(failed)?
                    .read_finished(&id, &result)?;
                Ok(result)
            })
            .await
            .map_err(failed)?
        })
    }
}

pub(crate) fn journal(
    control: &crate::Control,
    tools: &mut [Arc<dyn Tool>],
    log: RunLog,
    channel: Option<crate::interaction::Channel>,
) {
    for tool in tools {
        if matches!(
            tool.spec().name.as_str(),
            "read" | "search" | "read_range" | "search_scope"
        ) {
            *tool = Arc::new(Reader {
                control: control.clone(),
                inner: tool.clone(),
                channel: channel.clone(),
                log: log.clone(),
            });
        }
    }
}

pub(crate) async fn repeat(
    project: &Path,
    session: &mut Session,
    vault: &dyn Credentials,
    emit: &mut (impl FnMut(&mut Session, AgentEvent) -> Result<(), RunError> + Send),
) -> Result<(), RunError> {
    let pending = session.pending_reads();
    if pending.is_empty() {
        return Ok(());
    }
    // Restrict recovery to the built-in readers. Their existing intent stays
    // pending until its matching result commits, even across another restart.
    // Validate the original path without opening the interrupted image again.
    let tools = ievolve_tools::readers(project, None, true)?;
    for call in pending {
        let tool = tools
            .iter()
            .find(|tool| tool.spec().name == call.name)
            .ok_or_else(|| failed(()))?;
        let effects = effects(tool.as_ref(), &call)?;
        let image = call.name == "read"
            && matches!(effects.as_slice(),[Effect::Read(p)] if p.to_str().is_some_and(ievolve_tools::image_path));
        let secret = key(vault, &call)?;
        emit(
            session,
            AgentEvent::ToolStarted {
                id: call.call_id.clone(),
                name: call.name.clone(),
                effects,
            },
        )?;
        let result = if image {
            crate::terminal::failure("Interrupted image read requires fresh permission.")
        } else {
            read(tool.as_ref(), &call, &secret).await?
        };
        session.read_finished(&call.call_id, &result)?;
        emit(
            session,
            AgentEvent::ToolFinished {
                id: call.call_id,
                ok: result.ok,
            },
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ievolve_store::{Store, credentials::CredentialError};
    use serde_json::{json, value::to_raw_value};
    use std::{
        collections::HashMap,
        fs,
        sync::{
            Mutex,
            atomic::{AtomicBool, Ordering},
        },
    };

    type Test = Result<(), Box<dyn std::error::Error>>;
    const FAKE: &str = "fake-credential-only-for-tests";

    #[derive(Default)]
    struct Vault {
        keys: Mutex<HashMap<String, SecretString>>,
        runtime: Option<std::thread::ThreadId>,
    }

    impl Credentials for Vault {
        fn save(&self, name: &str, value: &SecretString) -> Result<(), CredentialError> {
            self.keys
                .lock()
                .map_err(|_| CredentialError::Unavailable)?
                .insert(name.into(), value.clone());
            Ok(())
        }
        fn get(&self, name: &str) -> Result<SecretString, CredentialError> {
            if name == crate::access::NAME {
                assert_ne!(self.runtime, Some(std::thread::current().id()));
                return Ok(FAKE.into());
            }
            self.keys
                .lock()
                .map_err(|_| CredentialError::Unavailable)?
                .get(name)
                .cloned()
                .ok_or(CredentialError::Missing)
        }
    }

    fn call(name: &str, value: &str) -> serde_json::Result<ToolCall> {
        let key = if name == "read" { "path" } else { "query" };
        Ok(ToolCall {
            call_id: name.into(),
            name: name.into(),
            arguments: to_raw_value(&json!({(key):value}))?,
        })
    }

    #[tokio::test]
    async fn reads_commit_intent_before_io_and_mask_results_without_changing_definitions() -> Test {
        let state = tempfile::tempdir()?;
        let work = tempfile::tempdir()?;
        fs::write(work.path().join("file"), format!("public {FAKE}"))?;
        let vault = Arc::new(Vault {
            runtime: Some(std::thread::current().id()),
            ..Vault::default()
        });
        let session = Session::open(state.path(), &*vault, None)?;
        let id = session.id().to_owned();
        let log = RunLog {
            session: Arc::new(Mutex::new(session)),
            vault: vault.clone(),
            example: None,
        };
        let observed = Arc::new(AtomicBool::new(false));
        let mark = observed.clone();
        let started = log.session.clone();
        let mut tools = ievolve_tools::read_tracked(
            work.path(),
            Arc::new(move |_| {
                mark.store(
                    started
                        .lock()
                        .is_ok_and(|s| s.pending_reads().iter().any(|c| c.call_id == "read")),
                    Ordering::SeqCst,
                );
            }),
        )?;
        let definitions = ievolve_kernel::definitions(&tools)?;
        journal(&crate::Control::default(), &mut tools, log.clone(), None);
        for tool in &tools {
            assert!(tool.independent_read(&[Effect::Read("file".into())]));
        }
        assert!(!tools[0].independent_read(&[Effect::Read("image.png".into())]));
        assert_eq!(
            serde_json::to_vec(&definitions)?,
            serde_json::to_vec(&ievolve_kernel::definitions(&tools)?)?
        );
        for (i, request) in [call("read", "file")?, call("search", "public")?]
            .iter()
            .enumerate()
        {
            let result = tools[i].run(request).await?;
            assert!(
                result.ok && result.output.contains("[REDACTED]") && !result.output.contains(FAKE)
            );
        }
        assert!(observed.load(Ordering::SeqCst));
        assert!(
            log.session
                .lock()
                .map_err(|_| "lock")?
                .pending_reads()
                .is_empty()
        );
        let records = Store::observe(state.path(), &*vault, &id)?;
        assert_eq!(records.len(), 4);
        let bytes = String::from_utf8(records.concat())?;
        assert!(!bytes.contains(FAKE));
        assert_eq!(bytes.matches("[REDACTED]").count(), 2);
        for mut request in [call("search", FAKE)?, call("search", "other")?] {
            request.call_id = if request.arguments.get().contains(FAKE) {
                "sensitive-argument"
            } else {
                FAKE
            }
            .into();
            assert!(tools[1].run(&request).await.is_err());
        }
        assert_eq!(Store::observe(state.path(), &*vault, &id)?, records);
        Ok(())
    }

    #[tokio::test]
    async fn interrupted_event_delivery_retries_only_until_the_result_is_durable() -> Test {
        let state = tempfile::tempdir()?;
        let work = tempfile::tempdir()?;
        let vault = Vault::default();
        let mut session = Session::open(state.path(), &vault, None)?;
        let id = session.id().to_owned();
        session.read_started(&call("search", "text")?)?;
        drop(session);
        for fail_on_start in [true, false] {
            let mut session = Session::open(state.path(), &vault, Some(&id))?;
            let attempt = repeat(work.path(), &mut session, &vault, &mut |_, event| {
                if matches!(event, AgentEvent::ToolStarted { .. }) == fail_on_start {
                    return Err(RunError {
                        code: "output_failed".into(),
                    });
                }
                Ok(())
            })
            .await;
            assert!(attempt.is_err_and(|e| e.code == "output_failed"));
        }
        let session = Session::open(state.path(), &vault, Some(&id))?;
        assert!(session.pending_reads().is_empty());
        assert_eq!(session.unreported().len(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn repeated_pages_recheck_the_version_and_mask_read_and_search_output() -> Test {
        let state = tempfile::tempdir()?;
        let work = tempfile::tempdir()?;
        let vault = Vault::default();
        fs::write(work.path().join("file"), format!("line\n{FAKE}\n"))?;
        let mut session = Session::open(state.path(), &vault, None)?;
        let id = session.id().to_owned();
        for (id, revision) in [
            ("stale", json!("0".repeat(64))),
            ("ok", serde_json::Value::Null),
        ] {
            session.read_started(&ToolCall {
                call_id: id.into(),
                name: "read_range".into(),
                arguments: to_raw_value(
                    &json!({"path":"file","start_line":2,"max_lines":1,"revision":revision}),
                )?,
            })?;
        }
        session.read_started(&ToolCall {
            call_id:"scoped".into(),
            name:"search_scope".into(),
            arguments:to_raw_value(&json!({"query":"line","directory":null,"extension":null,"context":1,"cursor":null}))?,
        })?;
        drop(session);
        let mut session = Session::open(state.path(), &vault, Some(&id))?;
        let mut done = Vec::new();
        repeat(work.path(), &mut session, &vault, &mut |_, event| {
            if let AgentEvent::ToolFinished { id, ok } = event {
                done.push((id, ok));
            }
            Ok(())
        })
        .await?;
        assert_eq!(
            done,
            [
                ("stale".into(), false),
                ("ok".into(), true),
                ("scoped".into(), true)
            ]
        );
        assert!(session.pending_reads().is_empty());
        let records = String::from_utf8(Store::observe(state.path(), &vault, &id)?.concat())?;
        assert_eq!(records.matches("[REDACTED]").count(), 2);
        assert!(!records.contains(FAKE));
        Ok(())
    }

    #[tokio::test]
    async fn a_recovered_image_request_needs_fresh_permission() -> Test {
        let state = tempfile::tempdir()?;
        let work = tempfile::tempdir()?;
        let vault = Vault::default();
        let mut session = Session::open(state.path(), &vault, None)?;
        session.read_started(&call("read", "example.png")?)?;
        fs::write(
            work.path().join("example.png"),
            include_bytes!("../../../tests/fixtures/images/red.png"),
        )?;
        repeat(work.path(), &mut session, &vault, &mut |_, _| Ok(())).await?;
        assert!(session.pending_reads().is_empty());
        assert!(session.unreported()[0].1.image.is_none());
        assert!(session.unreported()[0].1.output.contains("permission"));
        Ok(())
    }
    #[tokio::test]
    async fn restart_retries_only_unfinished_reads_against_current_files_and_rules() -> Test {
        let state = tempfile::tempdir()?;
        let work = tempfile::tempdir()?;
        let vault = Vault::default();
        let mut session = Session::open(state.path(), &vault, None)?;
        let id = session.id().to_owned();
        fs::write(work.path().join("file"), "old")?;
        session.read_started(&call("read", "file")?)?;
        session.read_started(&call("search", "fresh")?)?;
        drop(session);
        fs::write(work.path().join("file"), "hidden")?;
        fs::write(work.path().join(".gitignore"), "file\n")?;
        fs::write(work.path().join("new"), format!("fresh {FAKE}"))?;
        let mut events = vec![];
        for _ in 0..2 {
            let mut session = Session::open(state.path(), &vault, Some(&id))?;
            repeat(work.path(), &mut session, &vault, &mut |_, event| {
                events.push(event);
                Ok(())
            })
            .await?;
            assert!(session.pending_reads().is_empty());
        }
        assert_eq!(
            events,
            [
                AgentEvent::ToolStarted {
                    id: "read".into(),
                    name: "read".into(),
                    effects: vec![Effect::Read("file".into())]
                },
                AgentEvent::ToolFinished {
                    id: "read".into(),
                    ok: false
                },
                AgentEvent::ToolStarted {
                    id: "search".into(),
                    name: "search".into(),
                    effects: vec![Effect::Read(".".into())]
                },
                AgentEvent::ToolFinished {
                    id: "search".into(),
                    ok: true
                },
            ]
        );
        let records = String::from_utf8(Store::observe(state.path(), &vault, &id)?.concat())?;
        assert!(records.contains("fresh [REDACTED]"));
        assert!(!records.contains(FAKE) && !records.contains("hidden"));
        Ok(())
    }
}
