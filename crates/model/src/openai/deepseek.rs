//! DeepSeek's stateless Responses dialect.
//! https://api-docs.deepseek.com/guides/responses_api/ (2026-12-30).
use ievolve_core::{Item, ModelError, ModelRequest};
use serde::{Deserialize, Serialize};
use serde_json::{Value, value::RawValue};
use std::borrow::Cow;

pub const FLASH: &str = "deepseek-flash";
pub const PRO: &str = "deepseek-v4-pro";
pub const EFFORTS: &[&str] = &["none", "low", "high", "max"];

pub(super) fn validate(request: &ModelRequest) -> Result<(), ModelError> {
    if !matches!(request.model.as_str(), FLASH | PRO) || !EFFORTS.contains(&request.effort.as_str())
    {
        return Err(ModelError::InvalidItem);
    }
    Ok(())
}

#[derive(Deserialize)]
struct Kind<'a> {
    #[serde(rename = "type")]
    tag: &'a str,
    role: Option<&'a str>,
    #[serde(borrow)]
    encrypted_content: Option<&'a RawValue>,
}

fn kind(item: &RawValue) -> Result<Kind<'_>, ModelError> {
    serde_json::from_str(item.get()).map_err(|_| ModelError::InvalidItem)
}

fn wire_item(item: &Item, images: bool) -> Result<Cow<'_, RawValue>, ModelError> {
    let meta = kind(&item.raw)?;
    if meta.tag == "reasoning" {
        // Both models can return an opaque field alongside plaintext content.
        // Replay only the documented text parts. Never send encrypted-only history.
        #[derive(Deserialize, Serialize)]
        struct Reasoning {
            #[serde(rename = "type")]
            tag: String,
            content: Vec<Part>,
        }
        #[derive(Deserialize, Serialize)]
        struct Part {
            #[serde(rename = "type")]
            tag: String,
            text: String,
        }
        let reasoning: Reasoning =
            serde_json::from_str(item.raw.get()).map_err(|_| ModelError::InvalidItem)?;
        if reasoning
            .content
            .iter()
            .any(|part| part.tag != "reasoning_text")
        {
            return Err(ModelError::InvalidItem);
        }
        return serde_json::value::to_raw_value(&reasoning)
            .map(Cow::Owned)
            .map_err(|_| ModelError::InvalidItem);
    }
    if !matches!(
        meta.tag,
        "message" | "function_call" | "function_call_output"
    ) || meta.encrypted_content.is_some()
    {
        return Err(ModelError::InvalidItem);
    }
    if matches!(meta.tag, "function_call_output" | "message") {
        let mut data: Value =
            serde_json::from_str(item.raw.get()).map_err(|_| ModelError::InvalidItem)?;
        for part in data["content"]
            .as_array()
            .or_else(|| data["output"].as_array())
            .into_iter()
            .flatten()
        {
            if part["type"] == "input_image" {
                if !images {
                    return Err(ModelError::NeedsUser {
                        code: "images_unsupported".into(),
                    });
                }
                if !part["image_url"].as_str().is_some_and(|url| {
                    url.starts_with("data:image/png;base64,")
                        || url.starts_with("data:image/jpeg;base64,")
                }) {
                    return Err(ModelError::InvalidItem);
                }
            }
        }
        // V4 Pro treats developer messages as user input. Preserve instruction priority.
        if meta.role == Some("developer") {
            data["role"] = "system".into();
            return RawValue::from_string(data.to_string())
                .map(Cow::Owned)
                .map_err(|_| ModelError::InvalidItem);
        }
    }
    // Keep original call IDs and argument strings for tool continuation.
    Ok(Cow::Borrowed(item.raw.as_ref()))
}

pub fn body(request: &ModelRequest) -> Result<Vec<u8>, ModelError> {
    validate(request)?;
    #[derive(Serialize)]
    struct Body<'a> {
        model: &'a str,
        reasoning: Reasoning<'a>,
        input: Vec<Cow<'a, RawValue>>,
        tools: &'a [Box<RawValue>],
        stream: bool,
        max_output_tokens: u32,
    }
    #[derive(Serialize)]
    struct Reasoning<'a> {
        effort: &'a str,
    }

    for tool in request.tools.iter() {
        if kind(tool)?.tag != "function" {
            return Err(ModelError::InvalidItem);
        }
    }
    let input = request
        .items
        .iter()
        .map(|item| wire_item(item, request.model == FLASH))
        .collect::<Result<_, _>>()?;
    serde_json::to_vec(&Body {
        model: &request.model,
        reasoning: Reasoning {
            effort: &request.effort,
        },
        input,
        tools: &request.tools,
        stream: true,
        max_output_tokens: request.max_output_tokens,
    })
    .map_err(|_| ModelError::InvalidItem)
}
