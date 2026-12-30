//! Conversation loop for reads, edits, sandboxed commands and user interaction.

pub mod context;
mod control;
mod pause;
pub mod timing;
mod tools;

use std::{collections::HashSet, sync::Arc, time::Duration};

use ievolve_core::{
    AgentEvent, Item, ItemKind, ModelError, ModelEvent, ModelProvider, ModelRequest, NewInput,
    RunError, Stop, Tool, Usage,
};
use serde_json::Value;
use tokio::time::{Instant, timeout_at};

pub use control::Control;
pub use pause::PauseState;
pub use tools::definitions;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub turns: u32,
    pub tokens: u64,
    pub seconds: u64,
    pub usd_micros: u64,
}

fn error(code: &str) -> RunError {
    RunError { code: code.into() }
}

fn model_error(err: ModelError) -> RunError {
    // Provider errors can carry untrusted text, including the code itself.
    error(match &err {
        ModelError::NeedsUser { code }
            if matches!(
                code.as_str(),
                "credit_balance_exhausted"
                    | "billing_hard_limit_reached"
                    | "spending_limit_reached"
                    | "usage_limit_reached"
                    | "organization_spend_limit_exceeded"
                    | "project_spend_limit_exceeded"
                    | "api_key_spend_limit_exceeded"
                    | "organization_usage_limit_exceeded"
            ) =>
        {
            "insufficient_quota"
        }
        ModelError::NeedsUser { code } | ModelError::Rejected { code, .. }
            if matches!(
                code.as_str(),
                "cost_limit"
                    | "turn_limit"
                    | "token_limit"
                    | "time_limit"
                    | "project_consent_required"
                    | "credential_unavailable"
                    | "session_failed"
                    | "invalid_api_key"
                    | "ollama_unavailable"
                    | "model_unavailable"
                    | "model_not_found"
                    | "connection_log_failed"
                    | "unknown_price"
                    | "context_limit"
                    | "invalid_usage"
                    | "insufficient_quota"
                    | "rate_limit"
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
    fn deadline(self) -> Result<Instant, RunError> {
        Instant::now()
            .checked_add(Duration::from_secs(self.seconds))
            .ok_or_else(|| error("time_limit"))
    }

    /// All four budgets must have capacity before another model request.
    pub fn check(self) -> Result<(), RunError> {
        if self.seconds == 0 {
            return Err(error("time_limit"));
        }
        if self.usd_micros == 0 {
            return Err(error("cost_limit"));
        }
        if self.tokens == 0 {
            return Err(error("token_limit"));
        }
        if self.turns == 0 {
            return Err(error("turn_limit"));
        }
        Ok(())
    }
}

fn check_time(deadline: Instant) -> Result<(), RunError> {
    if Instant::now() >= deadline {
        return Err(error("time_limit"));
    }
    Ok(())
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
    deadline: Instant,
    control: &Control,
    emit: &mut (impl FnMut(AgentEvent) -> Result<(), RunError> + Send),
) -> Result<Reply, RunError> {
    let mut stream = provider.stream(request).await.map_err(model_error)?;
    let mut items = Vec::new();
    let mut has_text = false;
    loop {
        // An always-ready stream may never yield to the timeout or cancellation.
        control.check()?;
        check_time(deadline)?;
        let event = stream.next().await.ok_or_else(|| error("interrupted"))?;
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
    request: ModelRequest,
    limits: Limits,
    price: impl Fn(&Usage) -> Result<u64, ModelError> + Send + Sync,
    emit: impl FnMut(AgentEvent) -> Result<(), RunError> + Send,
) -> Result<(), RunError> {
    run_until(
        provider,
        tools,
        request,
        limits,
        price,
        emit,
        limits.deadline()?.into_std(),
    )
    .await
}

/// Continue a run without extending the original deadline as the remaining
/// time is rounded to whole seconds for the next verification or repair pass.
pub async fn run_until(
    provider: &dyn ModelProvider,
    tools: &[Arc<dyn Tool>],
    request: ModelRequest,
    limits: Limits,
    price: impl Fn(&Usage) -> Result<u64, ModelError> + Send + Sync,
    emit: impl FnMut(AgentEvent) -> Result<(), RunError> + Send,
    deadline: std::time::Instant,
) -> Result<(), RunError> {
    run_controlled(
        provider,
        tools,
        request,
        limits,
        price,
        emit,
        (deadline, &Control::default()),
    )
    .await
}

/// Accept new user instructions between tool batches, keeping the original
/// deadline, budget and tool definitions for all subsequent model requests.
pub async fn run_controlled(
    provider: &dyn ModelProvider,
    tools: &[Arc<dyn Tool>],
    mut request: ModelRequest,
    mut limits: Limits,
    price: impl Fn(&Usage) -> Result<u64, ModelError> + Send + Sync,
    mut emit: impl FnMut(AgentEvent) -> Result<(), RunError> + Send,
    (deadline, control): (std::time::Instant, &Control),
) -> Result<(), RunError> {
    control.check()?;
    limits.check()?;
    let deadline = Instant::from_std(deadline).min(limits.deadline()?);
    check_time(deadline)?;
    if definitions(tools)?
        .iter()
        .map(|d| d.get())
        .ne(request.tools.iter().map(|d| d.get()))
    {
        return Err(error("tool_mismatch"));
    }
    let mut active = control.enter_run()?;
    let mut seen = HashSet::new();
    for item in &request.items {
        if let ItemKind::ToolCall { call_id, .. } = item.kind().map_err(model_error)? {
            seen.insert(call_id);
        }
    }
    loop {
        control.check()?;
        limits.check()?;
        check_time(deadline)?;
        control.pause_boundary(deadline, &mut emit).await?;
        for text in control.take_pending() {
            request
                .items
                .push(provider.encode(NewInput::User(text)).map_err(model_error)?);
        }
        if let Some(boundary) = &control.boundary
            && let Some(summary) = boundary(provider, &mut request)?
        {
            emit(AgentEvent::Compacted { summary })?;
        }
        // Compaction can take time. Do not open a new provider stream if
        // the user paused while preparing this request.
        if control.pause_pending() {
            control.pause_boundary(deadline, &mut emit).await?;
            if control.has_pending() {
                continue;
            }
        }
        limits.turns -= 1;
        // Only the provider stream is safe to cancel. Let any mutation
        // already in progress settle and report its result.
        if let Some(clock) = &control.timeline {
            clock.advance();
        }
        let started = Instant::now();
        let reply = tokio::select! {
            biased;
            () = control.wait_cancelled() => Err(error("interrupted")),
            result = timeout_at(deadline, receive(provider, &request, deadline, control, &mut emit)) => {
                result.unwrap_or_else(|_| Err(error("time_limit")))
            }
        };
        if let Some(clock) = &control.timeline
            && clock.model
        {
            emit(clock.event(
                started,
                started.elapsed(),
                timing::outcome(&reply),
                ievolve_core::Work::Model,
            ))?;
        }
        let reply = reply?;
        let cost = price(&reply.usage);
        emit(AgentEvent::Usage {
            tokens: reply.usage,
            usd_micros: cost.as_ref().ok().copied(),
        })?;
        limits.usd_micros = limits
            .usd_micros
            .checked_sub(cost.map_err(model_error)?)
            .ok_or_else(|| error("cost_limit"))?;
        // Cached input and reasoning are already part of the two totals.
        limits.tokens = limits
            .tokens
            .checked_sub(reply.usage.input)
            .and_then(|left| left.checked_sub(reply.usage.output))
            .ok_or_else(|| error("token_limit"))?;
        control.check()?;
        check_time(deadline)?;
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
            loop {
                control.check()?;
                control.pause_boundary(deadline, &mut emit).await?;
                if control.has_pending() {
                    break;
                }
                if active.finish() {
                    return Ok(());
                }
            }
        }
        limits.check()?;
        request.items.extend(reply.items);
        tools::execute(
            provider,
            &batch,
            &mut request.items,
            deadline,
            control,
            &mut emit,
        )
        .await?;
    }
}
