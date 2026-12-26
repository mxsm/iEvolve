use ievolve_core::{Item, ModelError, NewInput};
mod file;
pub mod openai;

mod replay;
pub use replay::*;

/// Only newly authored input is serialized. Returned items retain the provider's bytes.
pub fn encode(input: NewInput) -> Result<Item, ModelError> {
    #[derive(serde::Serialize)]
    struct Message {
        r#type: &'static str,
        role: &'static str,
        content: String,
    }
    #[derive(serde::Serialize)]
    struct Output {
        r#type: &'static str,
        call_id: String,
        output: String,
    }
    let message = |role, content| {
        serde_json::value::to_raw_value(&Message {
            r#type: "message",
            role,
            content,
        })
    };
    let raw = match input {
        NewInput::Guidance(text) => message("developer", text),
        NewInput::User(text) => message("user", text),
        NewInput::ToolResult { call_id, output } => serde_json::value::to_raw_value(&Output {
            r#type: "function_call_output",
            call_id,
            output,
        }),
    }
    .map_err(|_| ModelError::InvalidItem)?;
    Ok(Item { raw })
}
