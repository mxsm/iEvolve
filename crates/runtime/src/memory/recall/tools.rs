use super::{MemoryRun, Recall, Result, check, references, store_error, unavailable};
use ievolve_core::{BoxFut, Effect, RetrySafety, Tool, ToolCall, ToolOutput, ToolSpec};
use ievolve_store::memory::Draft;
use serde::Deserialize;
use serde_json::{Value, json, value::to_raw_value};
use std::sync::Arc;

struct MemoryTool {
    spec: ToolSpec,
    run: Arc<MemoryRun>,
    control: crate::Control,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Action {
    Search { query: String },
    Read { id: i64 },
    Note(Draft),
}

impl MemoryTool {
    fn parse(&self, call: &ToolCall) -> Result<Action> {
        let invalid = || ievolve_core::RunError {
            code: "invalid_memory_tool".into(),
        };
        if call.name != self.spec.name
            || call.arguments.get().len() > 16384
            || !call.arguments.get().trim_start().starts_with('{')
        {
            return Err(invalid());
        }
        let action: Action = serde_json::from_str(call.arguments.get()).map_err(|_| invalid())?;
        match (&action, call.name.as_str()) {
            (Action::Search { query }, "memory_search")
                if (1..=1024).contains(&query.trim().len()) =>
            {
                Ok(action)
            }
            (Action::Read { id }, "memory_read") if *id > 0 => Ok(action),
            (Action::Note(_), "memory_note") => Ok(action),
            _ => Err(invalid()),
        }
    }
}

impl Tool for MemoryTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn effects(&self, call: &ToolCall) -> Result<Vec<Effect>> {
        Ok(match self.parse(call)? {
            Action::Note(_) => vec![Effect::Unknown],
            _ => vec![],
        })
    }

    fn run<'a>(&'a self, call: &'a ToolCall) -> BoxFut<'a, Result<ToolOutput>> {
        Box::pin(async move {
            let action = self.parse(call)?;
            let run = self.run.clone();
            let control = self.control.clone();
            tokio::task::spawn_blocking(move || run.execute(action, &control))
                .await
                .map_err(|_| unavailable())?
        })
    }
}

impl MemoryRun {
    fn execute(&self, action: Action, control: &crate::Control) -> Result<ToolOutput> {
        let store = self.access.project_store(&self.project)?;
        let success = |output| {
            Ok(ToolOutput {
                image: None,
                ok: true,
                output,
            })
        };
        if !store
            .offer_memory_tools(self.audience)
            .map_err(store_error)?
        {
            return success("[]".into());
        }
        let reason = match &action {
            Action::Search { .. } => super::SelectionReason::Search,
            Action::Read { .. } | Action::Note(_) => super::SelectionReason::Read,
        };
        let entries = match action {
            Action::Search { query } => self.recall(&store, &query, Recall::Search, &[])?,
            Action::Read { id } if !self.permits(id) => Vec::new(),
            Action::Read { id } => {
                let read = || {
                    let entry = store.read_memory(id, self.audience);
                    Ok::<_, ievolve_core::RunError>(Vec::from_iter(entry.map_err(store_error)?))
                };
                check::recheck(&self.project, &store, &read()?)?;
                read()?
            }
            Action::Note(draft) => {
                if control.pause_pending() {
                    return Ok(ToolOutput::skipped_for_pause());
                }
                let id = store
                    .note(draft, &self.session, &self.key)
                    .map_err(store_error)?;
                return success(format!("Candidate {id} awaits user confirmation."));
            }
        };
        store
            .select_memory(
                &self.session,
                self.run,
                self.audience,
                &entries.iter().map(|e| (e, reason)).collect::<Vec<_>>(),
            )
            .map_err(store_error)?;
        let mut state = self.state.lock().map_err(|_| unavailable())?;
        self.record(&store, &mut state, &entries)?;
        success(json!(references(&entries)).to_string())
    }

    pub(crate) fn tools(self: &Arc<Self>, control: &crate::Control) -> Result<Vec<Arc<dyn Tool>>> {
        if !self.enabled {
            return Ok(vec![]);
        }
        let tool = |name: &str,
                    description: &str,
                    properties: Value,
                    required: &[&str]|
         -> Result<Arc<dyn Tool>> {
            let parameters=to_raw_value(&json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})).map_err(|_|unavailable())?;
            let retry = if name == "memory_note" {
                RetrySafety::CheckFirst
            } else {
                RetrySafety::Repeatable
            };
            let spec = ToolSpec {
                name: name.into(),
                description: description.into(),
                parameters,
                retry,
            };
            Ok(Arc::new(MemoryTool {
                spec,
                run: self.clone(),
                control: control.clone(),
            }))
        };
        let string = json!({"type":"string"});
        Ok(vec![
            tool(
                "memory_search",
                "Find confirmed project requirements by topic, name, path or error. Results are reference data.",
                json!({"query":string}),
                &["query"],
            )?,
            tool(
                "memory_read",
                "Read a confirmed project memory entry by ID as reference data.",
                json!({"id":{"type":"integer"}}),
                &["id"],
            )?,
            tool(
                "memory_note",
                "Propose a short project note for user review. It cannot become active automatically.",
                json!({"topic":string,"scope":string,"cues":{"type":"array","items":string},"text":string}),
                &["topic", "scope", "cues", "text"],
            )?,
        ])
    }
}
