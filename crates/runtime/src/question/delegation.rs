//! An independent read-only kernel. No parent history, steering or writable tools.
use super::*;
use ievolve_core::{BoxFut, Effect, RetrySafety, Tool, ToolCall, ToolOutput, ToolSpec};
use serde::Deserialize;
use serde_json::{Value, json, value::to_raw_value};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Assignment {
    task: String,
}

pub(super) struct Host {
    pub access: CloudAccess,
    pub project: PathBuf,
    pub parent: RunLog,
    pub meter: Arc<Mutex<Meter>>,
    pub selection: crate::Selection,
    pub channel: crate::interaction::Channel,
    pub control: crate::Control,
    pub record: Option<PathBuf>,
    pub next: AtomicUsize,
}

struct Delegate {
    spec: ToolSpec,
    host: Option<Host>,
}

pub(super) fn enabled(choice: &crate::Selection, prior: Option<&ModelRequest>) -> bool {
    prior.map_or_else(
        || !choice.local(),
        |r| {
            r.tools.iter().any(|t| {
                serde_json::from_str::<Value>(t.get()).is_ok_and(|def| def["name"] == "delegate")
            })
        },
    )
}

pub(super) fn tool(host: Option<Host>) -> Result<Arc<dyn Tool>, RunError> {
    let parameters = to_raw_value(&json!({
        "type":"object","properties":{"task":{"type":"string"}},
        "required":["task"],"additionalProperties":false
    }))
    .map_err(|_| error("invalid_tool"))?;
    let spec = ToolSpec {
        name:"delegate".into(),
        description:"Ask a separate read-only agent to investigate a focused project question. It can read and search text and returns only a conclusion. Independent questions may run together. It shares your limits.".into(),
        retry: RetrySafety::Repeatable,
        parameters,
    };
    Ok(Arc::new(Delegate { spec, host }))
}

fn assignment(call: &ToolCall) -> Result<Assignment, RunError> {
    let invalid = || error("invalid_delegation");
    let raw = call.arguments.get();
    if call.name != "delegate" || raw.len() > 16_384 || !raw.trim_start().starts_with('{') {
        return Err(invalid());
    }
    let job: Assignment = serde_json::from_str(raw).map_err(|_| invalid())?;
    if job.task.trim().is_empty() || job.task.contains('\0') {
        return Err(invalid());
    }
    Ok(job)
}

impl Tool for Delegate {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }
    fn effects(&self, call: &ToolCall) -> Result<Vec<Effect>, RunError> {
        assignment(call)?;
        Ok(vec![Effect::Read(".".into())])
    }
    fn run<'a>(&'a self, call: &'a ToolCall) -> BoxFut<'a, Result<ToolOutput, RunError>> {
        Box::pin(async move {
            let Some(host) = &self.host else {
                return Ok(crate::terminal::failure(
                    "Delegation unavailable for this model.",
                ));
            };
            let task = assignment(call)?.task;
            match host.run(task).await {
                Ok(text) => Ok(ToolOutput {
                    ok: true,
                    output: text,
                    image: None,
                }),
                Err(e)
                    if matches!(
                        e.code.as_str(),
                        "unknown_tool"
                            | "invalid_arguments"
                            | "invalid_tool_call"
                            | "output_limit"
                            | "turn_limit"
                            | "cost_limit"
                            | "token_limit"
                            | "time_limit"
                    ) =>
                {
                    Ok(crate::terminal::failure(&format!(
                        "Subagent failed ({}). No conclusion.",
                        e.code
                    )))
                }
                Err(e) => Err(e),
            }
        })
    }
}

impl Host {
    async fn run(&self, task: String) -> Result<String, RunError> {
        let child = self
            .meter
            .lock()
            .map_err(|_| error("meter_unavailable"))?
            .child()?;
        let deadline = child.deadline();
        let limits = child.remaining_limits()?;
        let control = self.control.child();
        let account = Arc::new(Mutex::new(child));
        let access = self.access.clone();
        let project = self.project.clone();
        let parent = self.parent.session.clone();
        let channel = self.channel.clone();
        let selection = self.selection.clone();
        let capture = self.record.as_ref().map(|_| Capture::default());
        let example = capture.clone();
        let log = tokio::task::spawn_blocking(move || {
            let failure = || error("session_failed");
            let from = parent.lock().map_err(|_| failure())?.id().to_owned();
            let mut session = Session::child(access.project_store(&project)?, &from)?;
            session.select_model(&selection.model, &selection.effort)?;
            let id = session.id().to_owned();
            channel.request(AgentEvent::Notice(format!("Read-only subagent {id}")))?;
            Ok::<_, RunError>(RunLog {
                session: Arc::new(Mutex::new(session)),
                vault: access.credentials,
                example,
            })
        })
        .await
        .map_err(|_| error("session_failed"))??;

        let mut tools = ievolve_tools::readers(&self.project, None, false)?;
        crate::reads::journal(&mut tools, log.clone(), None);
        let before = account.clone();
        let requests = log.clone();
        let access = self.access.clone();
        let project = self.project.clone();
        let stop = control.clone();
        let prices = PriceTable::default();
        let rates = prices.clone();
        let provider = self
            .access
            .checked_provider(
                self.project.clone(),
                prices.clone(),
                move |r| {
                    if stop.cancelled() {
                        return Err(ModelError::Interrupted);
                    }
                    let session = requests
                        .session
                        .lock()
                        .map_err(|_| ModelError::InvalidItem)?
                        .id()
                        .to_owned();
                    if !access.project_store(&project).is_ok_and(|store| {
                        store
                            .history_allowed(&session, ievolve_store::memory::Audience::Cloud)
                            .unwrap_or(false)
                    }) {
                        return Err(ModelError::NeedsUser {
                            code: "memory_scope_changed".into(),
                        });
                    }
                    before
                        .lock()
                        .map_err(|_| ModelError::InvalidItem)?
                        .reserve(&rates, r)?;
                    requests.sent(r)
                },
                move |notice| {
                    if let Ok(mut meter) = account.lock() {
                        meter.report(notice)
                    }
                },
            )
            .map_err(|_| error("provider_unavailable"))?;
        let encode = |x| provider.encode(x).map_err(|_| error("invalid_input"));
        let mut items = vec![encode(NewInput::Guidance(
            include_str!("../read-only.md").replace("\r\n", "\n"),
        ))?];
        if let Some(notes) =
            crate::context::instructions(&self.project, self.access.folder.as_deref())?
        {
            items.push(encode(NewInput::Guidance(notes.to_string()))?);
        }
        items.push(encode(NewInput::User(task))?);
        let request = ModelRequest {
            model: self.selection.model.clone(),
            effort: self.selection.effort.clone(),
            tools: ievolve_kernel::definitions(&tools)?,
            items,
            max_output_tokens: 2048,
        };
        let recording = RecordingProvider(&provider, log);
        let mut conclusion = String::new();
        ievolve_kernel::run_controlled(
            &recording,
            &tools,
            request,
            limits,
            |tokens| prices.estimate(&self.selection.model, tokens),
            |event| {
                match event {
                    AgentEvent::Text(text) => conclusion.push_str(&text),
                    AgentEvent::ToolStarted { .. } | AgentEvent::Discarded => conclusion.clear(),
                    _ => {}
                }
                Ok(())
            },
            (deadline, &control.kernel),
        )
        .await?;
        if let (Some(c), Some(p)) = (capture, &self.record) {
            let n = self.next.fetch_add(1, Ordering::Relaxed) + 1;
            c.save(&p.with_extension(format!("child-{n}.json")))?;
        }
        let key = self
            .parent
            .vault
            .get(crate::access::NAME)
            .map_err(|_| error("credential_unavailable"))?;
        Ok(ievolve_store::redact::redact(&conclusion, &key))
    }
}
