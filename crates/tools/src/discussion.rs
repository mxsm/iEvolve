use super::invalid;
use ievolve_core::{BoxFut, Effect, RetrySafety, RunError, Tool, ToolCall, ToolOutput, ToolSpec};
use serde::Deserialize;
use serde_json::{Value, json, value::to_raw_value};
use std::sync::Arc;

pub trait Discussion: Send + Sync {
    fn ask(&self, question: &str, options: &[String]) -> Result<Option<String>, RunError>;
    fn update(&self, steps: &[String]) -> Result<(), RunError>;
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Action {
    Ask {
        question: String,
        options: Vec<String>,
    },
    Update {
        steps: Vec<String>,
    },
}

struct DiscussionTool {
    spec: ToolSpec,
    service: Arc<dyn Discussion>,
}

fn single_line(text: &str, limit: usize) -> bool {
    !text.trim().is_empty()
        && text.len() <= limit
        && !text.chars().any(|c| {
            c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

impl DiscussionTool {
    fn parse(&self, call: &ToolCall) -> Result<Action, RunError> {
        let raw = call.arguments.get();
        if call.name != self.spec.name
            || !single_line(&call.call_id, 256)
            || raw.len() > 32768
            || !raw.trim_start().starts_with('{')
        {
            return Err(invalid());
        }
        let action: Action = serde_json::from_str(raw).map_err(|_| invalid())?;
        let valid = match (&action, call.name.as_str()) {
            (Action::Ask { question, options }, "ask_user") => {
                single_line(question, 1024)
                    && options.len() <= 8
                    && options.iter().all(|s| single_line(s, 256))
            }
            (Action::Update { steps }, "update_plan") => {
                (1..=16).contains(&steps.len()) && steps.iter().all(|s| single_line(s, 256))
            }
            _ => false,
        };
        valid.then_some(action).ok_or_else(invalid)
    }
}

impl Tool for DiscussionTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn effects(&self, call: &ToolCall) -> Result<Vec<Effect>, RunError> {
        self.parse(call)?;
        Ok(vec![])
    }

    fn run<'a>(&'a self, call: &'a ToolCall) -> BoxFut<'a, Result<ToolOutput, RunError>> {
        Box::pin(async move {
            let action = self.parse(call)?;
            let service = self.service.clone();
            let failed = || RunError {
                code: "tool_worker_failed".into(),
            };
            let runtime = tokio::runtime::Handle::try_current().map_err(|_| failed())?;
            runtime
                .spawn_blocking(move || {
                    let output = match action {
                        Action::Ask { question, options } => service.ask(&question, &options)?,
                        Action::Update { steps } => {
                            service.update(&steps)?;
                            Some("Plan updated.".into())
                        }
                    };
                    Ok(ToolOutput {
                        image: None,
                        ok: output.is_some(),
                        output: output.unwrap_or_else(|| "No user is available to answer.".into()),
                    })
                })
                .await
                .map_err(|_| failed())?
        })
    }
}

pub fn discussion(service: Arc<dyn Discussion>) -> Result<Vec<Arc<dyn Tool>>, RunError> {
    let tool = |name: &str,
                description: &str,
                properties: Value,
                required: &[&str]|
     -> Result<Arc<dyn Tool>, RunError> {
        let parameters = to_raw_value(&json!({
            "type":"object",
            "properties":properties,
            "required":required,
            "additionalProperties":false,
        }))
        .map_err(|_| invalid())?;
        Ok(Arc::new(DiscussionTool {
            service: service.clone(),
            spec: ToolSpec {
                name: name.into(),
                description: description.into(),
                parameters,
                retry: RetrySafety::Repeatable,
            },
        }))
    };
    let list = json!({"type":"array","items":{"type":"string"}});
    Ok(vec![
        tool(
            "ask_user",
            "Ask a single-line question with up to 8 short options. Use an empty list for free text. An answer never grants permission.",
            json!({"question":{"type":"string"},"options":list}),
            &["question", "options"],
        )?,
        tool(
            "update_plan",
            "Replace the task list with 1 to 16 short, single-line steps. Updating a plan does not approve it.",
            json!({"steps":list}),
            &["steps"],
        )?,
    ])
}
