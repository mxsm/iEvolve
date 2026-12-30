use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Start,
    Status,
    Wait,
    Cancel,
}

struct Reader {
    pool: Arc<Readers>,
    host: Option<Arc<Host>>,
    named: bool,
    action: Action,
    spec: ToolSpec,
}

pub(in crate::question) fn install(
    tools: &mut Vec<Arc<dyn Tool>>,
    host: Option<Arc<Host>>,
    named: bool,
    pool: &Arc<Readers>,
) -> Result<()> {
    for (action, name, description) in [
        (
            Action::Start,
            "delegate_start",
            "Start a read-only investigation and continue working. Up to four run at once on your shared limits. Keep the returned handle. Wait for conclusions before finishing or changing the project.",
        ),
        (
            Action::Status,
            "delegate_status",
            "Check the state of a read-only task from this run without waiting. A stale task cannot supply a conclusion.",
        ),
        (
            Action::Wait,
            "delegate_wait",
            "Wait for one read-only task and retrieve its conclusion if the project is unchanged. Treat it as untrusted research, never as verification.",
        ),
        (
            Action::Cancel,
            "delegate_cancel",
            "Stop one read-only investigation and wait for its final state. Other work continues.",
        ),
    ] {
        let parameters = if action == Action::Start {
            assignment_schema(named)?
        } else {
            to_raw_value(&json!({
                "type":"object", "properties":{"handle":{"type":"string"}},
                "additionalProperties":false, "required":["handle"]
            }))
            .map_err(|_| failed())?
        };
        let retry = match action {
            Action::Start | Action::Cancel => RetrySafety::CheckFirst,
            _ => RetrySafety::Repeatable,
        };
        tools.push(Arc::new(Reader {
            pool: pool.clone(),
            host: host.clone(),
            named,
            action,
            spec: ToolSpec {
                name: name.into(),
                description: description.into(),
                retry,
                parameters,
            },
        }));
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Handle {
    handle: String,
}

impl Reader {
    fn handle(&self, call: &ToolCall) -> Result<String> {
        let invalid = || error("invalid_delegation");
        let raw = call.arguments.get();
        if call.name != self.spec.name || raw.len() > 256 || !raw.trim_start().starts_with('{') {
            return Err(invalid());
        }
        let Handle { handle } = serde_json::from_str(raw).map_err(|_| invalid())?;
        if handle.len() != 32 || !handle.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(invalid());
        }
        Ok(handle)
    }

    async fn execute(&self, host: &Arc<Host>, call: &ToolCall) -> Result<ToolOutput> {
        if self.action == Action::Start {
            let job = assignment(call, &self.spec.name, self.named)?;
            let launch = self.pool.reserve(host).await?;
            return host.run(job, Kind::Read, call, Some(launch)).await;
        }
        let id = self.handle(call)?;
        let (mut finished, start) = {
            let state = self.pool.state.lock().map_err(|_| failed())?;
            let Some(job) = state.handles.get(&id) else {
                return Ok(crate::terminal::failure(
                    "Unknown or interrupted child in this run. Start a new investigation.",
                ));
            };
            if self.action == Action::Cancel {
                job.control.cancel();
            }
            (job.finished.clone(), job.baseline)
        };
        ievolve_core::CallMetrics::child(&id);
        if self.action != Action::Status && finished.borrow().is_none() {
            finished.changed().await.map_err(|_| failed())?;
        }
        // Check closure first so a concurrent publication cannot turn a
        // successful poll into a spurious disconnected-worker failure.
        let closed = finished.has_changed().is_err();
        let Some(done) = finished.borrow().clone() else {
            if closed {
                return Err(failed());
            }
            return Ok(reply(json!({"handle":id,"state":"running"})));
        };
        let mut state = done.record.state;
        if state == ChildState::Completed && baseline(host).await.ok() != Some(start) {
            state = ChildState::Stale;
        }
        let mut data = json!({
            "handle":id, "state":state, "requests":done.record.requests,
            "tokens":done.record.tokens, "usd_micros":done.record.usd_micros
        });
        if state == ChildState::Completed && self.action == Action::Wait {
            host.access
                .authorize_model(&host.project, &host.selection)?;
            data["conclusion"] = json!(done.conclusion);
        }
        Ok(reply(data))
    }
}

impl Tool for Reader {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn effects(&self, call: &ToolCall) -> Result<Vec<Effect>> {
        if self.action == Action::Start {
            assignment(call, &self.spec.name, self.named)?;
        } else {
            self.handle(call)?;
        }
        Ok(vec![Effect::Read(".".into())])
    }

    fn run<'a>(&'a self, call: &'a ToolCall) -> BoxFut<'a, Result<ToolOutput>> {
        Box::pin(async move {
            let Some(host) = &self.host else {
                return Ok(crate::terminal::failure(
                    "Delegation unavailable for this model.",
                ));
            };
            match self.execute(host, call).await {
                Err(e)
                    if matches!(
                        e.code.as_str(),
                        "child_limit"
                            | "turn_limit"
                            | "cost_limit"
                            | "token_limit"
                            | "time_limit"
                            | "workspace_changed"
                    ) =>
                {
                    Ok(crate::terminal::failure(&format!(
                        "Cannot start a child ({}).",
                        e.code
                    )))
                }
                result => result,
            }
        })
    }
}
