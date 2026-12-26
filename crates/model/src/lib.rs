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
        NewInput::Pictures {text, images} => {
            let mut parts=vec![serde_json::json!({"type":"input_text","text":text})];
            parts.extend(images.into_iter().map(|url|serde_json::json!({"type":"input_image","image_url":url})));
            serde_json::value::to_raw_value(&serde_json::json!({"type":"message","role":"user","content":parts}))
        }
        NewInput::ToolImage {call_id,output,image} => serde_json::value::to_raw_value(&serde_json::json!({"type":"function_call_output","call_id":call_id,"output":[{"type":"input_text","text":output},{"type":"input_image","image_url":image}]})),
        NewInput::ToolResult { call_id, output } => serde_json::value::to_raw_value(&Output {
            r#type: "function_call_output",
            call_id,
            output,
        }),
    }
    .map_err(|_| ModelError::InvalidItem)?;
    Ok(Item { raw })
}
#[test]
fn image_messages_and_read_results_use_typed_parts() -> Result<(), ModelError> {
    let url = "data:image/jpeg;base64,QUJD";
    for (key, input) in [
        (
            "content",
            NewInput::Pictures {
                text: "goal".into(),
                images: vec![url.into()],
            },
        ),
        (
            "output",
            NewInput::ToolImage {
                call_id: "test".into(),
                output: "outside".into(),
                image: url.into(),
            },
        ),
    ] {
        let item = encode(input)?;
        let data: serde_json::Value =
            serde_json::from_str(item.raw.get()).map_err(|_| ModelError::InvalidItem)?;
        assert_eq!(data[key][0]["type"], "input_text");
        assert_eq!(data[key][1]["type"], "input_image");
        assert_eq!(data[key][1]["image_url"], url);
    }
    Ok(())
}
