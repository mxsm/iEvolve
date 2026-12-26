//! Durable, single-controller model sessions.

use std::{collections::HashSet, path::Path};

use ievolve_core::{Item, ItemKind, ModelRequest, RunError, ToolCall, ToolOutput};
use ievolve_store::{Controller, Store, StoreError, credentials::Credentials};
use serde::{Deserialize, Serialize};

// Keep the wire JSON as a string so that even its outer whitespace survives.
// The structured request retains raw items for continuing the conversation.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Record {
    Sent { request: ModelRequest, body: String },
    Completed { items: Vec<Item> },
    CommandStarted { call: ToolCall },
    CommandFinished { id: String, result: ToolOutput },
}

pub struct Session {
    id: String,
    controller: Controller,
    history: History,
}

#[derive(Default)]
struct History {
    request: Option<ModelRequest>,
    awaiting_reply: bool,
    commands: HashSet<String>,
    pending: Option<ToolCall>,
}

fn failed() -> RunError {
    RunError {
        code: "session_failed".into(),
    }
}

fn storage_error(error: StoreError) -> RunError {
    match error {
        StoreError::Busy => RunError {
            code: "session_busy".into(),
        },
        StoreError::Missing => RunError {
            code: "session_missing".into(),
        },
        _ => failed(),
    }
}

impl History {
    fn require_checked(&self) -> Result<(), RunError> {
        if self.pending.is_some() {
            return Err(RunError {
                code: "command_check_required".into(),
            });
        }
        Ok(())
    }

    fn load(records: &[Vec<u8>], mut observe: impl FnMut(String)) -> Result<Self, RunError> {
        let mut state = Self::default();
        for bytes in records {
            let record = serde_json::from_slice(bytes).map_err(|_| failed())?;
            if let Some(body) = state.apply(record, None)? {
                observe(body);
            }
        }
        Ok(state)
    }

    // Live updates and recovery follow the same transitions. A failed
    // validation or journal sync must leave the in-memory history unchanged.
    fn apply(
        &mut self,
        record: Record,
        writer: Option<&mut Controller>,
    ) -> Result<Option<String>, RunError> {
        if !matches!(&record, Record::CommandFinished { .. }) {
            self.require_checked()?;
        }
        let extend = match &record {
            Record::Sent { .. } => false,
            Record::Completed { items } => self.can_extend(items)?,
            Record::CommandStarted { call } => {
                if !matches!(call.name.as_str(), "shell" | "process")
                    || call.call_id.trim().is_empty()
                    || !call.arguments.get().trim_start().starts_with('{')
                    || self.commands.contains(&call.call_id)
                {
                    return Err(failed());
                }
                false
            }
            Record::CommandFinished { id, .. } => {
                if self.pending.as_ref().map(|c| &c.call_id) != Some(id) {
                    return Err(failed());
                }
                false
            }
        };
        if let Some(writer) = writer {
            let bytes = serde_json::to_vec(&record).map_err(|_| failed())?;
            writer.append(&bytes).map_err(storage_error)?;
        }
        match record {
            Record::Sent { request, body } => {
                self.request = Some(request);
                self.awaiting_reply = true;
                Ok(Some(body))
            }
            Record::Completed { items } => {
                if extend {
                    self.request
                        .as_mut()
                        .ok_or_else(failed)?
                        .items
                        .extend(items);
                }
                self.awaiting_reply = false;
                Ok(None)
            }
            Record::CommandStarted { call } => {
                self.commands.insert(call.call_id.clone());
                self.pending = Some(call);
                Ok(None)
            }
            Record::CommandFinished { .. } => {
                self.pending = None;
                Ok(None)
            }
        }
    }

    // If interrupted between a call and its results, fall back to the last
    // sent input. The next sent request will include the complete exchange.
    fn can_extend(&self, items: &[Item]) -> Result<bool, RunError> {
        if !self.awaiting_reply {
            return Err(failed());
        }
        let mut pending = HashSet::new();
        for item in items {
            match item.kind().map_err(|_| failed())? {
                ItemKind::ToolCall { call_id, .. } => {
                    if !pending.insert(call_id) {
                        return Err(failed());
                    }
                }
                ItemKind::ToolResult { call_id } if !pending.remove(&call_id) => {
                    return Err(failed());
                }
                _ => {}
            }
        }
        Ok(pending.is_empty())
    }
}

impl Session {
    /// Use the project's private state directory. Only an absent ID creates a new session.
    pub fn open(root: &Path, vault: &dyn Credentials, id: Option<&str>) -> Result<Self, RunError> {
        if id.is_some() && !root.try_exists().map_err(|_| failed())? {
            return Err(storage_error(StoreError::Missing));
        }
        let store = Store::open_in(root, vault).map_err(storage_error)?;
        let id = match id {
            Some(id) => id.to_owned(),
            None => store.create_session().map_err(storage_error)?,
        };
        let controller = store.control(&id).map_err(storage_error)?;
        let history = History::load(controller.records(), |_| {})?;
        Ok(Self {
            id,
            controller,
            history,
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    fn append(&mut self, record: Record) -> Result<(), RunError> {
        self.history.apply(record, Some(&mut self.controller))?;
        Ok(())
    }

    /// Commit each sanitized attempt before transport, including retries.
    /// The body must be the exact UTF-8 payload, without headers.
    pub fn sent(&mut self, request: &ModelRequest, body: &[u8]) -> Result<(), RunError> {
        let body = std::str::from_utf8(body).map_err(|_| failed())?.to_owned();
        self.append(Record::Sent {
            request: request.clone(),
            body,
        })
    }

    /// Commit the final items as one record, excluding provisional deltas.
    pub fn completed(&mut self, items: &[Item]) -> Result<(), RunError> {
        self.append(Record::Completed {
            items: items.to_vec(),
        })
    }

    pub fn history(&self) -> Result<Option<ModelRequest>, RunError> {
        self.history.require_checked()?;
        Ok(self.history.request.clone())
    }

    /// Commit the sanitized intent before dispatch. Do not execute on error.
    pub fn command_started(&mut self, call: &ToolCall) -> Result<(), RunError> {
        self.append(Record::CommandStarted { call: call.clone() })
    }

    /// Record the sanitized result for this call, including failed attempts.
    /// For a background launch, the result is its handle. A later process
    /// action such as shutdown gets its own intent and result.
    pub fn command_finished(&mut self, id: &str, result: &ToolOutput) -> Result<(), RunError> {
        self.append(Record::CommandFinished {
            id: id.into(),
            result: result.clone(),
        })
    }

    /// A pending intent after a restart needs verification before continuing.
    pub fn pending_command(&self) -> Option<&ToolCall> {
        self.history.pending.as_ref()
    }

    /// Read the authenticated prefix without taking ownership of the session.
    pub fn observe(
        root: &Path,
        vault: &dyn Credentials,
        id: &str,
    ) -> Result<Vec<Vec<u8>>, RunError> {
        let records = Store::observe(root, vault, id).map_err(storage_error)?;
        let mut bodies = Vec::new();
        History::load(&records, |body| bodies.push(body.into_bytes()))?;
        Ok(bodies)
    }
}
