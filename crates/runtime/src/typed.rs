//! Runs a command that the user typed.
//!
//! It takes the place of the model for one message and asks for exactly this
//! command. Permissions, the runner, hooks and the journal treat it like any
//! other command. The shell can access the network without a model call.
use crate::capture::RunLog;
use ievolve_core::{
    BoxFut, Item, ModelError, ModelEvent, ModelProvider, ModelRequest, ModelStream, NewInput, Stop,
    Usage,
};
use ievolve_store::redact::sanitize_request;
use secrecy::SecretString;
use serde_json::{Value, json, value::to_raw_value};
use std::{
    collections::VecDeque,
    sync::atomic::{AtomicBool, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

/// The reply to a command without anything to explain.
pub(crate) const RAN: &str = "The user ran this command.";

/// What the runtime says about the command besides its own output, for example
/// why it did not run or why its changes were not saved.
fn explanation(request: &ModelRequest) -> Option<String> {
    let last: Value = serde_json::from_str(request.items.last()?.raw.get()).ok()?;
    let output = last.get("output")?.as_str()?;
    let end = output.find("Command result\n").unwrap_or(output.len());
    let text = output[..end].trim();
    (!text.is_empty() && !text.starts_with('{')).then(|| text.into())
}

fn arguments(command: &str) -> String {
    json!({"background": false, "command": command}).to_string()
}

/// The request for a typed command if no extra broker authorization is involved.
/// A client whose user has just typed the command can recognize it.
pub fn command_request(command: &str) -> String {
    format!("shell {}", arguments(command))
}

pub(crate) struct Typed {
    pub command: String,
    pub log: RunLog,
    pub key: SecretString,
    pub requested: AtomicBool,
}

struct Script(VecDeque<ModelEvent>);

impl ModelStream for Script {
    fn next(&mut self) -> BoxFut<'_, Option<Result<ModelEvent, ModelError>>> {
        Box::pin(async move { self.0.pop_front().map(Ok) })
    }
}

fn item(value: &Value) -> Result<ModelEvent, ModelError> {
    let raw = to_raw_value(value).map_err(|_| ModelError::InvalidItem)?;
    Ok(ModelEvent::Item(Item { raw }))
}

impl Typed {
    fn reply(&self, request: &ModelRequest) -> Result<ModelEvent, ModelError> {
        if self.requested.swap(true, Ordering::Relaxed) {
            // The model reads this in the next message.
            let text = explanation(request).unwrap_or_else(|| RAN.into());
            return item(&json!({
                "type": "message",
                "role": "assistant",
                "content": [{"type": "output_text", "text": text}],
            }));
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let id = now.unwrap_or_default().as_nanos();
        item(&json!({
            "type": "function_call",
            "call_id": format!("call_typed_{id:x}"),
            "name": "shell",
            "arguments": arguments(&self.command),
        }))
    }
}

impl ModelProvider for Typed {
    fn encode(&self, input: NewInput) -> Result<Item, ModelError> {
        ievolve_model::encode(input)
    }

    fn stream<'a>(
        &'a self,
        request: &'a ModelRequest,
    ) -> BoxFut<'a, Result<Box<dyn ModelStream>, ModelError>> {
        Box::pin(async move {
            // Keep the message in the session like any other.
            let request = sanitize_request(request, &self.key)?;
            let reply = self.reply(&request)?;
            let log = self.log.clone();
            tokio::task::spawn_blocking(move || log.sent(&request))
                .await
                .map_err(|_| ModelError::InvalidItem)??;
            let end = ModelEvent::Finished {
                stop: Stop::Complete,
                usage: Usage::default(),
            };
            Ok(Box::new(Script([reply, end].into())) as Box<dyn ModelStream>)
        })
    }
}
