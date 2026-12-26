//! A Responses stream has one authoritative output list, in response.completed.
//! Deltas can update the display. They never make a tool call executable.

use ievolve_core::{Item, ModelError, ModelEvent, Stop, Usage};
use serde::Deserialize;
use serde_json::value::RawValue;

const MAX_EVENT: usize = 4 * 1024 * 1024;

#[derive(Debug, PartialEq)]
pub(super) enum Frame {
    Delta(ModelEvent),
    Terminal {
        items: Vec<Item>,
        stop: Stop,
        usage: Usage,
        reason: Option<String>,
    },
    Failed {
        code: String,
    },
}

#[derive(Default)]
pub(super) struct Decoder {
    line: Vec<u8>,
    data: String,
    event: String,
    refusal: Option<String>,
    skip_lf: bool,
    started: bool,
    ended: bool,
}

#[derive(Deserialize)]
struct Response {
    status: Option<String>,
    output: Option<Vec<Item>>,
    incomplete_details: Option<Incomplete>,
    error: Option<Failure>,
    usage: Option<Tokens>,
}

#[derive(Deserialize)]
struct Incomplete {
    reason: String,
}

#[derive(Deserialize)]
struct Failure {
    code: String,
}

#[derive(Deserialize)]
pub(super) struct Tokens {
    input_tokens: u64,
    output_tokens: u64,
    input_tokens_details: Option<InputDetails>,
    output_tokens_details: Option<OutputDetails>,
}

#[derive(Default, Deserialize)]
struct InputDetails {
    cached_tokens: u64,
    #[serde(default)]
    cache_write_tokens: u64,
    cache_write_tokens_details: Option<CacheWrites>,
}

#[derive(Deserialize)]
struct CacheWrites {
    ttl_30m_tokens: u64,
    ttl_12h_tokens: u64,
}

#[derive(Deserialize)]
struct OutputDetails {
    reasoning_tokens: u64,
}

impl Decoder {
    pub(super) fn push(&mut self, bytes: &[u8]) -> Result<Vec<Frame>, ModelError> {
        let mut frames = Vec::new();
        for &byte in bytes {
            if self.ended {
                break;
            }
            let skip = self.skip_lf && byte == b'\n';
            // Handle CR immediately so a bare final CR terminates the line too.
            self.skip_lf = byte == b'\r';
            if skip {
                continue;
            }
            if matches!(byte, b'\r' | b'\n') {
                if let Some(frame) = self.line()? {
                    self.ended = !matches!(frame, Frame::Delta(_));
                    frames.push(frame);
                }
                self.line.clear();
            } else if self.line.len() < MAX_EVENT {
                self.line.push(byte);
            } else {
                return Err(ModelError::InvalidItem);
            }
        }
        Ok(frames)
    }

    pub(super) fn finish(&mut self) -> Result<Vec<Frame>, ModelError> {
        // EOF alone does not dispatch an SSE block, even if its JSON looks complete.
        if !self.ended {
            return Err(ModelError::Interrupted);
        }
        Ok(vec![])
    }

    fn line(&mut self) -> Result<Option<Frame>, ModelError> {
        let mut line = std::str::from_utf8(&self.line).map_err(|_| ModelError::InvalidItem)?;
        if !self.started {
            self.started = true;
            line = line.strip_prefix('\u{feff}').unwrap_or(line);
        }
        if line.is_empty() {
            let result = match self.data.strip_suffix('\n') {
                None => Ok(None),
                Some("[DONE]") => Err(ModelError::Interrupted),
                Some(data) => dispatch(&self.event, data, &mut self.refusal),
            };
            self.event.clear();
            self.data.clear();
            return result;
        }
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "data" => {
                if self.data.len() + value.len() + 1 > MAX_EVENT {
                    return Err(ModelError::InvalidItem);
                }
                self.data.push_str(value);
                self.data.push('\n');
            }
            "event" => value.clone_into(&mut self.event),
            _ => {}
        }
        Ok(None)
    }
}

fn parse<'a, T: Deserialize<'a>>(json: &'a str) -> Result<T, ModelError> {
    serde_json::from_str(json).map_err(|_| ModelError::InvalidItem)
}

fn dispatch(
    header: &str,
    data: &str,
    refusal: &mut Option<String>,
) -> Result<Option<Frame>, ModelError> {
    // Avoid internally tagged enums, which buffer and reserialize nested JSON.
    #[derive(Deserialize)]
    struct Event<'a> {
        r#type: Option<String>,
        #[serde(borrow)]
        response: Option<&'a RawValue>,
        #[serde(borrow)]
        delta: Option<&'a RawValue>,
        refusal: Option<String>,
        code: Option<String>,
        error: Option<Failure>,
    }
    let event: Event<'_> = parse(data)?;
    let kind = event.r#type.as_deref().unwrap_or(header);
    if kind.is_empty() || !matches!(header, "" | "message") && header != kind {
        return Err(ModelError::InvalidItem);
    }
    let delta = || -> Result<String, ModelError> {
        parse(event.delta.ok_or(ModelError::InvalidItem)?.get())
    };
    let response = || -> Result<Response, ModelError> {
        parse(event.response.ok_or(ModelError::InvalidItem)?.get())
    };
    let frame = match kind {
        "response.output_text.delta" => Frame::Delta(ModelEvent::Text(delta()?)),
        "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
            Frame::Delta(ModelEvent::Thinking(delta()?))
        }
        "response.refusal.delta" => {
            let text = delta()?;
            let reason = refusal.get_or_insert_with(String::new);
            if reason.len() + text.len() > MAX_EVENT {
                return Err(ModelError::InvalidItem);
            }
            reason.push_str(&text);
            return Ok(None);
        }
        "response.refusal.done" => {
            *refusal = Some(event.refusal.ok_or(ModelError::InvalidItem)?);
            return Ok(None);
        }
        "error" => Frame::Failed {
            code: event
                .code
                .or_else(|| event.error.map(|e| e.code))
                .ok_or(ModelError::InvalidItem)?,
        },
        "response.failed" => Frame::Failed {
            code: response()?.error.ok_or(ModelError::InvalidItem)?.code,
        },
        "response.completed" | "response.incomplete" => {
            response()?.terminal(kind == "response.completed", refusal.take())?
        }
        // In particular, output_item.done and arguments.done are provisional.
        _ => return Ok(None),
    };
    Ok(Some(frame))
}

impl Tokens {
    pub(super) fn usage(self) -> Result<Usage, ModelError> {
        let tokens = self;
        let details = tokens.input_tokens_details.unwrap_or_default();
        // The client requests only default retention. Never price extended writes as 30m.
        if details.cache_write_tokens_details.is_some_and(|writes| {
            writes.ttl_12h_tokens != 0 || writes.ttl_30m_tokens != details.cache_write_tokens
        }) {
            return Err(ModelError::InvalidItem);
        }
        let usage = Usage {
            input: tokens.input_tokens,
            cached: details.cached_tokens,
            cache_write: details.cache_write_tokens,
            output: tokens.output_tokens,
            reasoning: tokens
                .output_tokens_details
                .map_or(0, |d| d.reasoning_tokens),
        };
        if super::pricing::ordinary_input(&usage).is_none() || usage.reasoning > usage.output {
            return Err(ModelError::InvalidItem);
        }
        Ok(usage)
    }
}

impl Response {
    fn terminal(self, completed: bool, mut refusal: Option<String>) -> Result<Frame, ModelError> {
        let expected = if completed { "completed" } else { "incomplete" };
        if self.status.as_deref().is_some_and(|s| s != expected) || self.error.is_some() {
            return Err(ModelError::InvalidItem);
        }
        let tokens = self.usage.ok_or(ModelError::InvalidItem)?;
        let usage = tokens.usage()?;
        if completed && self.incomplete_details.is_some() {
            return Err(ModelError::InvalidItem);
        }
        if completed {
            let items = self.output.ok_or(ModelError::InvalidItem)?;
            for item in &items {
                if let Some(reason) = refusal_text(item)? {
                    refusal = Some(reason);
                    break;
                }
            }
            if refusal.is_none() {
                return Ok(Frame::Terminal {
                    items,
                    stop: Stop::Complete,
                    usage,
                    reason: None,
                });
            }
        }
        let (stop, reason) = if let Some(reason) = refusal {
            (Stop::Filtered, reason)
        } else {
            let reason = self
                .incomplete_details
                .ok_or(ModelError::InvalidItem)?
                .reason;
            let stop = match reason.as_str() {
                "max_output_tokens" => Stop::OutputLimit,
                "content_filter" => Stop::Filtered,
                _ => return Err(ModelError::InvalidItem),
            };
            (stop, reason)
        };
        Ok(Frame::Terminal {
            items: vec![],
            stop,
            usage,
            reason: Some(reason),
        })
    }
}

fn refusal_text(item: &Item) -> Result<Option<String>, ModelError> {
    #[derive(Deserialize)]
    struct Message {
        content: Vec<Part>,
    }
    #[derive(Deserialize)]
    struct Part {
        r#type: String,
        refusal: Option<String>,
    }
    if matches!(item.kind()?, ievolve_core::ItemKind::Message) {
        let message: Message = parse(item.raw.get())?;
        for part in message.content {
            if part.r#type == "refusal" {
                return Ok(Some(part.refusal.ok_or(ModelError::InvalidItem)?));
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    const REASONING: &str = r#"{ "type":"reasoning", "encrypted_content": "fixed", "x":1.20 }"#;
    const CALL: &str = r#"{"type":"function_call","call_id":"c","name":"read","arguments":"{}"}"#;
    const TOKENS: &str = r#"{"input_tokens":8,"input_tokens_details":{"cached_tokens":2},"output_tokens":5,"output_tokens_details":{"reasoning_tokens":3}}"#;

    fn decode<'a>(chunks: impl IntoIterator<Item = &'a [u8]>) -> Result<Vec<Frame>, ModelError> {
        let mut decoder = Decoder::default();
        let mut frames = vec![];
        for chunk in chunks {
            frames.extend(decoder.push(chunk)?);
        }
        frames.extend(decoder.finish()?);
        Ok(frames)
    }

    #[test]
    fn all_byte_boundaries_preserve_deltas_output_and_usage() -> Result<(), ModelError> {
        let stream = format!(
            "\u{feff}: heartbeat\r\n\r\nevent: response.output_text.delta\r\ndata: {{\"type\":\"response.output_text.delta\",\r\ndata:\"delta\":\"你好\"}}\r\n\r\n\
             data:{{\"type\":\"response.reasoning_summary_text.delta\",\"delta\":\"…\"}}\n\n\
             data: {{\"type\":\"response.output_item.done\",\"item\":{CALL}}}\r\r\
             data: {{\"type\":\"response.completed\",\"response\":{{\"output\":[{REASONING},{CALL}],\"usage\":{TOKENS}}}}}\r\r"
        );
        let bytes = stream.as_bytes();
        let frames = decode(bytes.chunks(1))?;
        let [
            Frame::Delta(ModelEvent::Text(text)),
            Frame::Delta(ModelEvent::Thinking(thinking)),
            Frame::Terminal {
                items,
                stop: Stop::Complete,
                usage,
                reason: None,
            },
        ] = frames.as_slice()
        else {
            panic!("expected two deltas and the authoritative output")
        };
        assert_eq!(text, "你好");
        assert_eq!(thinking, "…");
        assert_eq!(
            items.iter().map(|i| i.raw.get()).collect::<Vec<_>>(),
            [REASONING, CALL]
        );
        assert_eq!(
            *usage,
            Usage {
                input: 8,
                cached: 2,
                cache_write: 0,
                output: 5,
                reasoning: 3
            }
        );
        for split in 0..=bytes.len() {
            let (a, b) = bytes.split_at(split);
            assert_eq!(decode([a, b])?, frames, "split at byte {split}");
            if !b.is_empty() {
                let mut truncated = Decoder::default();
                assert!(
                    truncated
                        .push(a)?
                        .iter()
                        .all(|f| matches!(f, Frame::Delta(_)))
                );
                assert_eq!(truncated.finish(), Err(ModelError::Interrupted));
            }
        }
        Ok(())
    }

    #[test]
    fn cache_write_counts_survive_streaming_with_or_without_a_ttl_breakdown()
    -> Result<(), ModelError> {
        for details in [
            serde_json::json!({"cached_tokens":2, "cache_write_tokens":5}),
            serde_json::json!({"cached_tokens":2, "cache_write_tokens":5,
                "cache_write_tokens_details":{"ttl_30m_tokens":5, "ttl_12h_tokens":0}}),
        ] {
            let data = cache_event(8, details);
            let frames = decode(data.as_bytes().chunks(1))?;
            assert!(matches!(
                frames.as_slice(),
                [Frame::Terminal {
                    usage: Usage {
                        input: 8,
                        cached: 2,
                        cache_write: 5,
                        ..
                    },
                    ..
                }]
            ));
        }
        Ok(())
    }

    fn cache_event(input: u64, details: serde_json::Value) -> String {
        let event = serde_json::json!({
            "type":"response.completed",
            "response":{"output":[], "usage":{
                "input_tokens":input,
                "input_tokens_details":details,
                "output_tokens":1
            }}
        });
        format!("data: {event}\n\n")
    }

    #[test]
    fn cache_write_counts_reject_long_retention_and_inconsistent_totals() {
        for (input, details) in [
            (
                8,
                serde_json::json!({"cached_tokens":2, "cache_write_tokens":5,
                "cache_write_tokens_details":{"ttl_30m_tokens":4, "ttl_12h_tokens":1}}),
            ),
            (
                8,
                serde_json::json!({"cached_tokens":2, "cache_write_tokens":5,
                "cache_write_tokens_details":{"ttl_30m_tokens":4, "ttl_12h_tokens":0}}),
            ),
            (
                8,
                serde_json::json!({"cached_tokens":4, "cache_write_tokens":5}),
            ),
            (
                u64::MAX,
                serde_json::json!({"cached_tokens":u64::MAX, "cache_write_tokens":1}),
            ),
        ] {
            let data = cache_event(input, details);
            assert_eq!(decode([data.as_bytes()]), Err(ModelError::InvalidItem));
        }
    }

    #[test]
    fn incomplete_stream_never_releases_items() -> Result<(), ModelError> {
        let mut decoder = Decoder::default();
        let delta = b"data: {\"type\":\"response.output_text.delta\",\"delta\":\"ok\"}\n\n";
        assert_eq!(
            decoder.push(delta)?,
            [Frame::Delta(ModelEvent::Text("ok".into()))]
        );
        let partial = format!(
            "data: {{\"type\":\"response.output_item.done\",\"item\":{CALL}}}\n\n\
             data: {{\"type\":\"response.completed\",\"response\":{{\"output\":[{CALL}],\"usage\":{TOKENS}}}}}\n"
        );
        assert!(decoder.push(partial.as_bytes())?.is_empty());
        assert_eq!(decoder.finish(), Err(ModelError::Interrupted));
        assert_eq!(
            decode([b"data: [DONE]\n\n".as_slice()]),
            Err(ModelError::Interrupted)
        );
        Ok(())
    }

    #[test]
    fn limited_or_refused_replies_never_release_calls() -> Result<(), ModelError> {
        for (cause, stop) in [
            ("max_output_tokens", Stop::OutputLimit),
            ("content_filter", Stop::Filtered),
        ] {
            let data = format!(
                "data: {{\"type\":\"response.incomplete\",\"response\":{{\"output\":[{CALL}],\"usage\":{TOKENS},\"incomplete_details\":{{\"reason\":\"{cause}\"}}}}}}\n\n"
            );
            let frames = decode([data.as_bytes()])?;
            assert!(matches!(
                frames.as_slice(),
                [Frame::Terminal { items, stop: s, reason: Some(reason), .. }]
                    if items.is_empty() && *s == stop && reason == cause
            ));
        }
        let refusal = r#"{"type":"message","content":[{"type":"refusal","refusal":"blocked"}]}"#;
        let data = format!(
            "data: {{\"type\":\"response.completed\",\"response\":{{\"output\":[{CALL},{refusal}],\"usage\":{TOKENS}}}}}\n\n"
        );
        let streamed = format!(
            "event: response.refusal.delta\ndata: {{\"delta\":\"block\"}}\n\n\
             data: {{\"type\":\"response.refusal.delta\",\"delta\":\"ed\"}}\n\n\
             data: {{\"type\":\"response.completed\",\"response\":{{\"output\":[{CALL}],\"usage\":{TOKENS}}}}}\n\n"
        );
        for stream in [data, streamed] {
            let frames = decode([stream.as_bytes()])?;
            assert!(matches!(
                frames.as_slice(),
                [Frame::Terminal { items, stop: Stop::Filtered, reason: Some(reason), .. }]
                    if items.is_empty() && reason == "blocked"
            ));
        }
        Ok(())
    }

    #[test]
    fn malformed_or_oversize_events_fail_closed() {
        for data in [
            "data: {]\n\n",
            "data: {\"type\":\"response.completed\",\"response\":{}}\n\n",
            "data: {\"type\":\"response.incomplete\",\"response\":{\"incomplete_details\":{\"reason\":\"other\"}}}\n\n",
            "data: {\"type\":\"response.output_text.delta\",\"delta\":5}\n\n",
            "event: response.completed\ndata: {\"type\":\"response.created\"}\n\n",
        ] {
            assert_eq!(decode([data.as_bytes()]), Err(ModelError::InvalidItem));
        }
        assert_eq!(
            Decoder::default().push(b"data: \xff\n\n"),
            Err(ModelError::InvalidItem)
        );
        assert_eq!(
            Decoder::default().push(&vec![b'x'; MAX_EVENT + 1]),
            Err(ModelError::InvalidItem)
        );
    }

    #[test]
    fn errors_report_only_codes() -> Result<(), ModelError> {
        for data in [
            r#"{"type":"error","code":"server_error","message":"hidden"}"#,
            r#"{"type":"response.failed","response":{"error":{"code":"server_error","message":"hidden"}}}"#,
        ] {
            let data = format!("data: {data}\n\n");
            assert_eq!(
                decode([data.as_bytes()])?,
                [Frame::Failed {
                    code: "server_error".into()
                }]
            );
        }
        Ok(())
    }
}
