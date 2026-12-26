//! Conversation loop for reads, edits, sandboxed commands and user interaction.

mod tools;

use std::{collections::HashSet, sync::Arc};

use ievolve_core::{
    AgentEvent, Item, ItemKind, ModelError, ModelEvent, ModelProvider, ModelRequest, RunError,
    Stop, Tool, Usage,
};
use serde_json::Value;

pub use tools::definitions;

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub turns: u32,
    pub usd_micros: u64,
}

fn error(code: &str) -> RunError {
    RunError { code: code.into() }
}

fn model_error(err: ModelError) -> RunError {
    // Provider errors can carry untrusted text, including the code itself.
    error(match &err {
        ModelError::NeedsUser { code } | ModelError::Rejected { code, .. }
            if matches!(
                code.as_str(),
                "cost_limit"
                    | "project_consent_required"
                    | "credential_unavailable"
                    | "session_failed"
                    | "invalid_api_key"
                    | "unknown_price"
                    | "invalid_usage"
                    | "insufficient_quota"
            ) =>
        {
            code
        }
        ModelError::NeedsUser { .. } => "user_action_required",
        ModelError::Rejected { .. } => "request_rejected",
        ModelError::InvalidItem => "invalid_item",
        ModelError::Replay(_) => "replay_failed",
        ModelError::Interrupted => "interrupted",
        ModelError::Busy { .. } => "provider_busy",
    })
}

impl Limits {
    fn check(self) -> Result<(), RunError> {
        if self.usd_micros == 0 {
            return Err(error("cost_limit"));
        }
        if self.turns == 0 {
            return Err(error("turn_limit"));
        }
        Ok(())
    }
}

struct Reply {
    items: Vec<Item>,
    has_text: bool,
    stop: Stop,
    usage: Usage,
}

async fn receive(
    provider: &dyn ModelProvider,
    request: &ModelRequest,
    emit: &mut (impl FnMut(AgentEvent) -> Result<(), RunError> + Send),
) -> Result<Reply, RunError> {
    let mut stream = provider.stream(request).await.map_err(model_error)?;
    let mut items = Vec::new();
    let mut has_text = false;
    while let Some(event) = stream.next().await {
        match event.map_err(model_error)? {
            ModelEvent::Discarded => {
                items.clear();
                has_text = false;
                emit(AgentEvent::Discarded)?;
            }
            ModelEvent::Thinking(text) => emit(AgentEvent::Thinking(text))?,
            ModelEvent::Text(text) => {
                has_text |= !text.trim().is_empty();
                emit(AgentEvent::Text(text))?;
            }
            ModelEvent::Item(item) => items.push(item),
            ModelEvent::Finished { stop, usage } => {
                return Ok(Reply {
                    items,
                    has_text,
                    stop,
                    usage,
                });
            }
        }
    }
    Err(error("interrupted"))
}

// Some providers send only the final message, without text deltas.
fn answer(items: &[Item]) -> Result<String, RunError> {
    let mut text = String::new();
    for item in items {
        if item.kind().map_err(model_error)? != ItemKind::Message {
            continue;
        }
        let message: Value =
            serde_json::from_str(item.raw.get()).map_err(|_| error("invalid_item"))?;
        if message.get("role").is_some_and(|r| r != "assistant") {
            continue;
        }
        match &message["content"] {
            Value::String(s) => text.push_str(s),
            Value::Array(parts) => {
                for part in parts {
                    if part["type"] == "output_text"
                        && let Some(s) = part["text"].as_str()
                    {
                        text.push_str(s);
                    }
                }
            }
            _ => {}
        }
    }
    if text.trim().is_empty() {
        return Err(error("empty_response"));
    }
    Ok(text)
}

/// Run with a fixed request prefix. The caller reserves a budget before sending.
/// Here, account for actual usage before dispatching tools or starting another turn.
/// Register only trusted tools. Runtime must supply sandbox-backed implementations
/// for both command names, including logging intent before every dispatch.
pub async fn run(
    provider: &dyn ModelProvider,
    tools: &[Arc<dyn Tool>],
    mut request: ModelRequest,
    mut limits: Limits,
    price: impl Fn(&Usage) -> Result<u64, ModelError> + Send + Sync,
    mut emit: impl FnMut(AgentEvent) -> Result<(), RunError> + Send,
) -> Result<(), RunError> {
    limits.check()?;
    if definitions(tools)?
        .iter()
        .map(|d| d.get())
        .ne(request.tools.iter().map(|d| d.get()))
    {
        return Err(error("tool_mismatch"));
    }
    let mut seen = HashSet::new();
    for item in &request.items {
        if let ItemKind::ToolCall { call_id, .. } = item.kind().map_err(model_error)? {
            seen.insert(call_id);
        }
    }
    loop {
        limits.turns -= 1;
        let reply = receive(provider, &request, &mut emit).await?;
        let cost = price(&reply.usage);
        emit(AgentEvent::Usage {
            tokens: reply.usage,
            usd_micros: cost.as_ref().ok().copied(),
        })?;
        limits.usd_micros = limits
            .usd_micros
            .checked_sub(cost.map_err(model_error)?)
            .ok_or_else(|| error("cost_limit"))?;
        match reply.stop {
            Stop::Filtered => return Err(error("filtered")),
            Stop::OutputLimit => return Err(error("output_limit")),
            Stop::Complete => {}
        }
        let batch = tools::prepare(tools, &reply.items, &mut seen)?;
        if batch.is_empty() {
            if !reply.has_text {
                emit(AgentEvent::Text(answer(&reply.items)?))?;
            }
            return Ok(());
        }
        limits.check()?;
        request.items.extend(reply.items);
        tools::execute(provider, &batch, &mut request.items, &mut emit).await?;
    }
}
