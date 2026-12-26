use std::{collections::HashSet, sync::Arc};

use ievolve_core::{
    AgentEvent, Effect, Item, ItemKind, ModelProvider, NewInput, RunError, Tool, ToolCall,
};
use serde::{Deserialize, Serialize};
use serde_json::value::{RawValue, to_raw_value};
use tokio::task::JoinSet;

use crate::{error, model_error};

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

pub(super) struct Read {
    tool: Arc<dyn Tool>,
    call: ToolCall,
    effects: Vec<Effect>,
}

/// Validate the whole batch before starting even the first read.
pub(super) fn prepare(
    tools: &[Arc<dyn Tool>],
    items: &[Item],
    seen: &mut HashSet<String>,
) -> Result<Vec<Read>, RunError> {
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
        if effects.is_empty()
            || !effects
                .iter()
                .all(|effect| matches!(effect, Effect::Read(_)))
        {
            return Err(error("not_read_only"));
        }
        batch.push(Read {
            tool: tool.clone(),
            call,
            effects,
        });
    }
    Ok(batch)
}

pub(super) async fn execute(
    provider: &dyn ModelProvider,
    batch: &[Read],
    items: &mut Vec<Item>,
    emit: &mut (impl FnMut(AgentEvent) -> Result<(), RunError> + Send),
) -> Result<(), RunError> {
    for chunk in batch.chunks(MAX_PARALLEL_READS) {
        let mut tasks = JoinSet::new();
        for (index, read) in chunk.iter().enumerate() {
            let tool = read.tool.clone();
            let call = read.call.clone();
            emit(AgentEvent::ToolStarted {
                id: call.call_id.clone(),
                name: call.name.clone(),
                effects: read.effects.clone(),
            })?;
            tasks.spawn(async move { (index, tool.run(&call).await) });
        }
        // Preserve the provider's call order regardless of completion order.
        let mut results = Vec::with_capacity(chunk.len());
        while let Some(result) = tasks.join_next().await {
            results.push(result.map_err(|_| error("tool_failed"))?);
        }
        results.sort_unstable_by_key(|(index, _)| *index);
        for (index, result) in &results {
            emit(AgentEvent::ToolFinished {
                id: chunk[*index].call.call_id.clone(),
                ok: result.as_ref().is_ok_and(|out| out.ok),
            })?;
        }
        for (index, result) in results {
            items.push(
                provider
                    .encode(NewInput::ToolResult {
                        call_id: chunk[index].call.call_id.clone(),
                        output: result?.output,
                    })
                    .map_err(model_error)?,
            );
        }
    }
    Ok(())
}
