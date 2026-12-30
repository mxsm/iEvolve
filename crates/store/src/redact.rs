use std::sync::LazyLock;

use ievolve_core::{Item, ModelError, ModelRequest};
use regex::Regex;
use secrecy::{ExposeSecret, SecretString};
use serde_json::value::RawValue;

const MASK: &str = "[REDACTED]";
const MAX_JSON_LAYERS: u8 = 8;

static TOKENS: LazyLock<Result<Regex, regex::Error>> =
    LazyLock::new(|| Regex::new(r"(?:sk-|gh[pousr]_|github_pat_)[A-Za-z0-9_-]{16,}"));
static ASCII_ESCAPE: LazyLock<Result<Regex, regex::Error>> =
    LazyLock::new(|| Regex::new(r"\\u00([2-7][A-Fa-f0-9])"));

/// Mask every configured API key and recognizable provider and GitHub tokens.
pub fn redact(text: &str, key: &SecretString) -> String {
    redact_nested(text, key, MAX_JSON_LAYERS)
}

fn redact_nested(text: &str, key: &SecretString, layers: u8) -> String {
    // A tool's arguments or output may themselves contain JSON-escaped strings.
    if text.contains('\\') && serde_json::from_str::<&RawValue>(text).is_ok() {
        if layers == 0 {
            return MASK.into();
        }
        return scrub_json(text, key, layers - 1).unwrap_or_else(|_| MASK.into());
    }
    let (Ok(tokens), Ok(escapes)) = (&*TOKENS, &*ASCII_ESCAPE) else {
        return MASK.into();
    };
    let secret = key.expose_secret();
    // Search a decoded copy, but replace only matching ranges in the original.
    // Each \u00XX escape takes up five more bytes than the ASCII byte it encodes.
    let mut offsets = Vec::new();
    let decoded = escapes.replace_all(text, |parts: &regex::Captures<'_>| {
        if let Some(full) = parts.get(0) {
            offsets.push(full.start() - 5 * offsets.len());
        }
        u8::from_str_radix(&parts[1], 16)
            .map(|byte| char::from(byte).to_string())
            .unwrap_or_else(|_| parts[0].to_owned())
    });
    let original = |i| i + 5 * offsets.partition_point(|pos| *pos < i);
    let mut hits = Vec::new();
    let mut find = |input: &str, position: &dyn Fn(usize) -> usize| {
        for token in tokens.find_iter(input) {
            hits.push((position(token.start()), position(token.end())));
        }
        for secret in secret.split('\0').filter(|s| !s.is_empty()) {
            for (start, _) in input.match_indices(secret) {
                hits.push((position(start), position(start + secret.len())));
            }
        }
    };
    find(text, &std::convert::identity);
    if !offsets.is_empty() {
        find(&decoded, &original);
    }
    hits.sort_unstable();
    let mut safe = String::new();
    let mut cursor = 0;
    for (start, end) in hits {
        if start >= cursor {
            safe.push_str(&text[cursor..start]);
            safe.push_str(MASK);
        }
        cursor = cursor.max(end);
    }
    safe.push_str(&text[cursor..]);
    safe
}

// Decode individual JSON strings, including field names. Copy everything else
// verbatim so retries and replays preserve the provider's original bytes.
fn scrub_json(mut text: &str, key: &SecretString, layers: u8) -> Result<String, ModelError> {
    let mut safe = String::with_capacity(text.len());
    while let Some(start) = text.find('"') {
        safe.push_str(&text[..start]);
        text = &text[start..];
        let mut values = serde_json::Deserializer::from_str(text).into_iter::<String>();
        let value = values
            .next()
            .and_then(Result::ok)
            .ok_or(ModelError::InvalidItem)?;
        let (literal, rest) = text.split_at(values.byte_offset());
        let masked = redact_nested(&value, key, layers);
        if masked == value {
            safe.push_str(literal);
        } else {
            safe.push_str(&serde_json::to_string(&masked).map_err(|_| ModelError::InvalidItem)?);
        }
        text = rest;
    }
    safe.push_str(text);
    Ok(safe)
}

pub fn sanitize_items(items: &[Item], key: &SecretString) -> Result<Vec<Item>, ModelError> {
    items
        .iter()
        .map(|item| {
            let text = scrub_json(item.raw.get(), key, MAX_JSON_LAYERS)?;
            Ok(Item {
                raw: RawValue::from_string(text).map_err(|_| ModelError::InvalidItem)?,
            })
        })
        .collect()
}

/// Return the sanitized copy to use for both transmission and recording.
pub fn sanitize_request(
    request: &ModelRequest,
    key: &SecretString,
) -> Result<ModelRequest, ModelError> {
    let clean = |raw: &RawValue| {
        RawValue::from_string(scrub_json(raw.get(), key, MAX_JSON_LAYERS)?)
            .map_err(|_| ModelError::InvalidItem)
    };
    let items = sanitize_items(&request.items, key)?;
    let mut tools = Vec::with_capacity(request.tools.len());
    for tool in request.tools.iter() {
        tools.push(clean(tool)?);
    }
    Ok(ModelRequest {
        model: redact(&request.model, key),
        effort: redact(&request.effort, key),
        tools: tools.into(),
        items,
        max_output_tokens: request.max_output_tokens,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ievolve_core::ItemKind;

    #[test]
    fn masks_configured_and_other_recognizable_credentials() {
        let key = SecretString::from("fictional-token");
        for prefix in [
            "sk-",
            "sk-proj-",
            "sk-svcacct-",
            "ghp_",
            "gho_",
            "github_pat_",
        ] {
            let token = format!("{prefix}{}", "ABcd09_-".repeat(6));
            let text = format!("fictional-token {token} fictional-token");
            assert_eq!(redact(&text, &key), format!("{MASK} {MASK} {MASK}"));
        }
        let plain = "unchanged: task-status, ghp_example, 你好";
        assert_eq!(redact(plain, &SecretString::from("")), plain);
    }

    #[test]
    fn masks_escaped_tokens_in_plain_command_output() {
        let key = SecretString::from("fictional-token");
        let text = format!(
            r"output: fiction\u0061l-token and gh\u0070_{}",
            "ab9".repeat(12)
        );
        assert_eq!(redact(&text, &key), "output: [REDACTED] and [REDACTED]");
        let unrelated = r"keep unchanged: a\u0062 and C:\users";
        assert_eq!(redact(unrelated, &key), unrelated);
    }

    #[test]
    fn preserves_other_escapes_next_to_escaped_tokens() {
        let key = SecretString::from("fictional-token");
        let text = format!(
            r"a\u0062 + fiction\u0061l-token 汉字 \u0063 gh\u0070_{} \u0064 fictional-token",
            "abc".repeat(12)
        );
        assert_eq!(
            redact(&text, &key),
            r"a\u0062 + [REDACTED] 汉字 \u0063 [REDACTED] \u0064 [REDACTED]"
        );
    }

    #[test]
    fn deeply_encoded_tool_data_fails_closed() -> serde_json::Result<()> {
        let key = SecretString::from("fictional-token");
        let mut text = String::from("omit everything below the depth limit: fictional-token");
        for _ in 0..12 {
            text = serde_json::to_string(&text)?;
        }
        let safe = redact(&text, &key);
        assert!(safe.contains(MASK));
        assert!(!safe.contains("omit everything"));
        assert!(!safe.contains("fictional-token"));
        Ok(())
    }

    #[test]
    fn sanitizes_tool_schemas_arguments_outputs_and_unknown_items()
    -> Result<(), Box<dyn std::error::Error>> {
        let key = SecretString::from("fictional-token");
        let tool =
            r#"{ "name":"fictional-token", "args":{"fiction\u0061l-token": "stay"}, "n": 1.00 }"#;
        let call = r#"{"type":"function_call","name":"one","call_id":"id","arguments":"{\"key\":\"fiction\\u0061l-token\"}"}"#;
        let output = r#"{"type":"function_call_output","call_id":"id","output":"token = fiction\u0061l-token"}"#;
        let unknown = r#"{"type":"future","data":["fictional-token",{"note":"保留"}]}"#;
        let untouched = r#"{ "type" : "message", "content":"\u4f60", "n": 1.00 }"#;
        let mut request = ModelRequest {
            model: "fictional-token".into(),
            effort: "fictional-token".into(),
            max_output_tokens: 42,
            tools: [
                RawValue::from_string(tool.into())?,
                RawValue::from_string(untouched.into())?,
            ]
            .into(),
            items: Vec::new(),
        };
        for raw in [call, output, unknown, untouched] {
            request.items.push(Item {
                raw: RawValue::from_string(raw.into())?,
            });
        }
        let safe = sanitize_request(&request, &key)?;
        assert_eq!(safe.model, MASK);
        assert_eq!(safe.effort, MASK);
        assert_eq!(safe.max_output_tokens, 42);
        assert_eq!(
            safe.tools[0].get(),
            r#"{ "name":"[REDACTED]", "args":{"[REDACTED]": "stay"}, "n": 1.00 }"#
        );
        assert_eq!(safe.tools[1].get(), untouched);
        let ItemKind::ToolCall { arguments, .. } = safe.items[0].kind()? else {
            return Err("expected a tool call".into());
        };
        assert_eq!(arguments, r#"{"key":"[REDACTED]"}"#);
        assert_eq!(
            safe.items[1].raw.get(),
            r#"{"type":"function_call_output","call_id":"id","output":"token = [REDACTED]"}"#
        );
        assert_eq!(
            safe.items[2].raw.get(),
            unknown.replace("fictional-token", MASK)
        );
        assert_eq!(safe.items[3].raw.get(), untouched);
        assert_eq!(request.items[0].raw.get(), call);
        assert_eq!(request.tools[0].get(), tool);
        assert_eq!(
            serde_json::to_vec(&safe)?,
            serde_json::to_vec(&sanitize_request(&safe, &key)?)?
        );
        Ok(())
    }
}
