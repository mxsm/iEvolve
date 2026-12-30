use std::{collections::HashSet, sync::Arc};

use ievolve_core::{
    AgentEvent, Effect, Item, ItemKind, ModelProvider, NewInput, RetrySafety, RunError, Tool,
    ToolCall, ToolOutput,
};
use serde::{Deserialize, Serialize};
use serde_json::value::{RawValue, to_raw_value};
use tokio::{task::JoinSet, time::Instant};

use crate::{Control, check_time, error, model_error};

#[cfg(test)]
mod tests;

const MAX_PARALLEL_READS: usize = 4;

/// Freeze the tools in registration order for the entire conversation.
pub fn definitions(tools: &[Arc<dyn Tool>]) -> Result<Arc<[Box<RawValue>]>, RunError> {
    #[derive(Serialize)]
    struct Definition<'a> {
        r#type: &'static str,
        name: &'a str,
        description: &'a str,
        parameters: &'a RawValue,
        strict: bool,
    }
    let mut names = HashSet::new();
    let mut definitions = Vec::with_capacity(tools.len());
    for tool in tools {
        let spec = tool.spec();
        if spec.name.is_empty()
            || !spec
                .name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            || !names.insert(&spec.name)
            || !spec.parameters.get().trim_start().starts_with('{')
        {
            return Err(error("invalid_tool"));
        }
        definitions.push(
            to_raw_value(&Definition {
                r#type: "function",
                name: &spec.name,
                description: &spec.description,
                parameters: &spec.parameters,
                strict: true,
            })
            .map_err(|_| error("invalid_tool"))?,
        );
    }
    Ok(definitions.into())
}

enum Dispatch {
    Read,
    Serial,
}

pub(super) struct PreparedCall {
    tool: Arc<dyn Tool>,
    call: ToolCall,
    effects: Vec<Effect>,
    dispatch: Dispatch,
}

/// Validate the whole batch before starting any tool.
pub(super) fn prepare(
    tools: &[Arc<dyn Tool>],
    items: &[Item],
    seen: &mut HashSet<String>,
) -> Result<Vec<PreparedCall>, RunError> {
    #[derive(Deserialize)]
    struct Status {
        status: Option<String>,
    }
    let mut batch = Vec::new();
    for item in items {
        let ItemKind::ToolCall {
            call_id,
            name,
            arguments,
        } = item.kind().map_err(model_error)?
        else {
            continue;
        };
        let invalid = || error("invalid_tool_call");
        let Status { status } = serde_json::from_str(item.raw.get()).map_err(|_| invalid())?;
        if status.is_some_and(|s| s != "completed")
            || call_id.trim().is_empty()
            || !seen.insert(call_id.clone())
            || !arguments.trim_start().starts_with('{')
        {
            return Err(invalid());
        }
        let tool = tools
            .iter()
            .find(|t| t.spec().name == name)
            .ok_or_else(|| error("unknown_tool"))?;
        let call = ToolCall {
            call_id,
            name,
            arguments: RawValue::from_string(arguments).map_err(|_| invalid())?,
        };
        let effects = tool.effects(&call)?;
        let dispatch = match call.name.as_str() {
            // Only runtime can register the sandbox-backed command tools. A
            // command cannot claim to be a read or request automatic retries.
            "shell" | "process" | "run_check" => {
                if effects != [Effect::Unknown] || tool.spec().retry != RetrySafety::CheckFirst {
                    return Err(error("invalid_command"));
                }
                Dispatch::Serial
            }
            "delegate_edit" => {
                if effects != [Effect::Read(".".into()), Effect::Write(".".into())]
                    || tool.spec().retry != RetrySafety::CheckFirst
                {
                    return Err(error("invalid_delegation"));
                }
                Dispatch::Serial
            }
            "edit" | "write" => {
                #[derive(Deserialize)]
                struct Target {
                    path: std::path::PathBuf,
                }
                let target: Target =
                    serde_json::from_str(call.arguments.get()).map_err(|_| invalid())?;
                if effects != [Effect::Write(target.path)]
                    || tool.spec().retry != RetrySafety::CheckFirst
                {
                    return Err(error("invalid_write"));
                }
                Dispatch::Serial
            }
            "web_search" | "web_fetch" => {
                if !matches!(effects.as_slice(), [Effect::Connect { port: 443, .. }])
                    || tool.spec().retry != RetrySafety::CheckFirst
                {
                    return Err(error("invalid_web_call"));
                }
                Dispatch::Serial
            }
            "mcp_call" => {
                if effects != [Effect::Unknown] || tool.spec().retry != RetrySafety::CheckFirst {
                    return Err(error("invalid_mcp_call"));
                }
                Dispatch::Serial
            }
            "memory_note" => {
                if effects != [Effect::Unknown] || tool.spec().retry != RetrySafety::CheckFirst {
                    return Err(error("invalid_memory_note"));
                }
                Dispatch::Serial
            }
            "record_evidence" => {
                // Recording changes task state even when it only rechecks a file.
                #[derive(Deserialize)]
                struct Citation {
                    source: String,
                    reference: String,
                }
                let Citation { source, reference } =
                    serde_json::from_str(call.arguments.get()).map_err(|_| invalid())?;
                let valid = match (source.as_str(), effects.as_slice()) {
                    ("file", [Effect::Read(path)]) => {
                        path.to_str() == Some(reference.as_str())
                            && !reference.contains(['\\', ':'])
                            && reference
                                .split('/')
                                .all(|part| !matches!(part, "" | "." | ".."))
                    }
                    ("tool", []) => !reference.trim().is_empty(),
                    ("unavailable", []) => reference.is_empty(),
                    _ => false,
                };
                if !valid || tool.spec().retry != RetrySafety::CheckFirst {
                    return Err(error("invalid_evidence"));
                }
                Dispatch::Serial
            }
            "ask_user" | "update_plan" | "plan_status" | "memory_search" | "memory_read" => {
                if !effects.is_empty() || tool.spec().retry != RetrySafety::Repeatable {
                    return Err(error("invalid_interaction"));
                }
                Dispatch::Serial
            }
            _ if !effects.is_empty() && effects.iter().all(|e| matches!(e, Effect::Read(_))) => {
                Dispatch::Read
            }
            _ => return Err(error("not_read_only")),
        };
        batch.push(PreparedCall {
            tool: tool.clone(),
            call,
            effects,
            dispatch,
        });
    }
    Ok(batch)
}

pub(super) async fn execute(
    provider: &dyn ModelProvider,
    batch: &[PreparedCall],
    items: &mut Vec<Item>,
    deadline: Instant,
    control: &Control,
    emit: &mut (impl FnMut(AgentEvent) -> Result<(), RunError> + Send),
) -> Result<(), RunError> {
    // Only consecutive reads can share a group. Each edit, command or user
    // interaction finishes before the next call in model order starts.
    let queued = Instant::now();
    let mut ordinal = 0;
    let groups = batch.chunk_by(|left, right| {
        matches!(left.dispatch, Dispatch::Read) && matches!(right.dispatch, Dispatch::Read)
    });
    for chunk in groups.flat_map(|group| group.chunks(MAX_PARALLEL_READS)) {
        let mut tasks = JoinSet::new();
        let mut results = Vec::with_capacity(chunk.len());
        for (index, action) in chunk.iter().enumerate() {
            if control.cancelled() {
                break;
            }
            check_time(deadline)?;
            ordinal += 1;
            if control.pause_pending() {
                // Pause stays set until every pending result has been encoded.
                // This chunk may also have reads already in flight.
                results.push((index, Ok(ToolOutput::skipped_for_pause()), None, true));
                continue;
            }
            let tool = action.tool.clone();
            let call = action.call.clone();
            emit(AgentEvent::ToolStarted {
                id: call.call_id.clone(),
                name: call.name.clone(),
                effects: action.effects.clone(),
            })?;
            let control = control.clone();
            tasks.spawn(async move {
                let started = Instant::now();
                let scope = ievolve_core::CallMetrics::default();
                let result = match control.check().and_then(|()| check_time(deadline)) {
                    Ok(()) if control.pause_pending() => Ok(ToolOutput::skipped_for_pause()),
                    Ok(()) => crate::timing::measure(&scope, tool.run(&call)).await,
                    Err(error) => Err(error),
                };
                let elapsed = started.elapsed();
                let timing = control.timeline.as_ref().map(|clock| {
                    use crate::timing::{millis, outcome};
                    use ievolve_core::{TimingOutcome, Work};
                    let (wait, child) = scope.measured();
                    let approval_ms = millis(wait.min(elapsed));
                    let status = if result.as_ref().is_ok_and(|out| !out.ok) {
                        TimingOutcome::Failed
                    } else {
                        outcome(&result)
                    };
                    clock.event(
                        started,
                        elapsed,
                        status,
                        Work::Tool {
                            call: ordinal,
                            queued_ms: millis(started.saturating_duration_since(queued)),
                            running_ms: millis(elapsed) - approval_ms,
                            approval_ms,
                            child,
                        },
                    )
                });
                (index, result, timing, false)
            });
        }
        // Preserve the provider's call order regardless of completion order.
        while let Some(result) = tasks.join_next().await {
            results.push(result.map_err(|_| error("tool_failed"))?);
        }
        results.sort_unstable_by_key(|(index, _, _, _)| *index);
        for (index, result, timing, skipped) in &mut results {
            if *skipped {
                let call = &chunk[*index].call;
                emit(AgentEvent::ToolSkipped {
                    id: call.call_id.clone(),
                    name: call.name.clone(),
                })?;
                continue;
            }
            if let Some(event) = timing.take() {
                emit(event)?;
            }
            emit(AgentEvent::ToolFinished {
                id: chunk[*index].call.call_id.clone(),
                ok: result.as_ref().is_ok_and(|out| out.ok),
            })?;
        }
        control.check()?;
        for (index, result, _, _) in results {
            let result = result?;
            let call = &chunk[index].call;
            let call_id = call.call_id.clone();
            let output = result.output;
            let input = match result.image {
                Some(image) if result.ok && call.name == "read" => NewInput::ToolImage {
                    call_id,
                    output,
                    image,
                },
                Some(_) => return Err(error("invalid_image_result")),
                None => NewInput::ToolResult { call_id, output },
            };
            items.push(provider.encode(input).map_err(model_error)?);
        }
    }
    Ok(())
}
