use std::{fmt::Display, sync::Mutex};

use ievolve_core::{
    BoxFut, ModelError, ModelEvent, ModelProvider, ModelRequest, ModelStream, NewInput,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recording {
    pub model: String,
    pub effort: String,
    pub date: String,
    pub turns: Vec<Turn>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Turn {
    pub request: ModelRequest,
    pub events: Vec<ModelEvent>,
}

impl Recording {
    /// Check that the recording is complete and consistent before it is replayed.
    ///
    /// `model`, `effort` and `date` must not be empty, and there must be at least one turn.
    /// Each request must have the same model and effort as the recording. Each turn must
    /// contain exactly one [`ModelEvent::Finished`], as its last event.
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::Replay`] with a description of the first check that fails.
    pub fn validate(&self) -> Result<(), ModelError> {
        if self.model.is_empty()
            || self.effort.is_empty()
            || self.date.is_empty()
            || self.turns.is_empty()
        {
            return Err(ModelError::Replay(
                "missing recording metadata or turns".into(),
            ));
        }
        for (i, turn) in self.turns.iter().enumerate() {
            self.check_header(i + 1, &turn.request)?;
            let Some((ModelEvent::Finished { .. }, events)) = turn.events.split_last() else {
                return Err(ModelError::Replay(format!(
                    "turn {}: missing final Finished event",
                    i + 1
                )));
            };
            if events
                .iter()
                .any(|event| matches!(event, ModelEvent::Finished { .. }))
            {
                return Err(ModelError::Replay(format!(
                    "turn {}: multiple Finished events",
                    i + 1
                )));
            }
        }
        Ok(())
    }

    fn check_header(&self, turn: usize, request: &ModelRequest) -> Result<(), ModelError> {
        compare_text(turn, "model", &self.model, &request.model)?;
        compare_text(turn, "effort", &self.effort, &request.effort)
    }

    /// Replace all requests together without changing recorded output or its provenance.
    pub fn accept(&mut self, requests: Vec<ModelRequest>) -> Result<(), ModelError> {
        self.validate()?;
        if requests.len() != self.turns.len() {
            return Err(ModelError::Replay(format!(
                "expected {} requests, got {}",
                self.turns.len(),
                requests.len()
            )));
        }
        for (i, request) in requests.iter().enumerate() {
            self.check_header(i + 1, request)?;
        }
        for (turn, request) in self.turns.iter_mut().zip(requests) {
            turn.request = request;
        }
        Ok(())
    }
}

pub struct Replay {
    total: usize,
    turns: Mutex<std::vec::IntoIter<Turn>>,
}

impl Replay {
    pub fn new(recording: Recording) -> Result<Self, ModelError> {
        recording.validate()?;
        Ok(Self {
            total: recording.turns.len(),
            turns: Mutex::new(recording.turns.into_iter()),
        })
    }

    fn cursor(&self) -> Result<std::sync::MutexGuard<'_, std::vec::IntoIter<Turn>>, ModelError> {
        self.turns
            .lock()
            .map_err(|_| ModelError::Replay("replay cursor unavailable".into()))
    }

    pub fn native_tools(&self) -> Result<ievolve_core::NativeTools, ModelError> {
        self.cursor()?
            .as_slice()
            .first()
            .map(|turn| turn.request.native_tools())
            .ok_or_else(|| ModelError::Replay("no recorded turn".into()))
    }

    pub fn remaining(&self) -> Result<usize, ModelError> {
        Ok(self.cursor()?.len())
    }
}

impl ModelProvider for Replay {
    fn encode(&self, input: NewInput) -> Result<ievolve_core::Item, ModelError> {
        crate::encode(input)
    }

    fn stream<'a>(
        &'a self,
        request: &'a ModelRequest,
    ) -> BoxFut<'a, Result<Box<dyn ModelStream>, ModelError>> {
        Box::pin(async move {
            let mut turns = self.cursor()?;
            let n = self.total - turns.len() + 1;
            let exhausted = || ModelError::Replay(format!("turn {n}: recording exhausted"));
            let expected = turns.as_slice().first().ok_or_else(exhausted)?;
            compare_request(n, &expected.request, request)?;
            let events = turns.next().ok_or_else(exhausted)?.events;
            Ok(Box::new(ReplayStream(events.into_iter())) as Box<dyn ModelStream>)
        })
    }
}

struct ReplayStream(std::vec::IntoIter<ModelEvent>);

impl ModelStream for ReplayStream {
    fn next(&mut self) -> BoxFut<'_, Option<Result<ModelEvent, ModelError>>> {
        Box::pin(async { self.0.next().map(Ok) })
    }
}

fn compare_request(
    n: usize,
    expected: &ModelRequest,
    actual: &ModelRequest,
) -> Result<(), ModelError> {
    // Exhaustive so new request fields require an explicit replay decision.
    let ModelRequest {
        model,
        effort,
        tools,
        items,
        max_output_tokens,
    } = expected;
    compare_text(n, "model", model, &actual.model)?;
    compare_text(n, "effort", effort, &actual.effort)?;
    compare_raw(n, "tools", tools, &actual.tools, |tool| tool.get())?;
    compare_raw(n, "items", items, &actual.items, |item| item.raw.get())?;
    if *max_output_tokens != actual.max_output_tokens {
        return compare_text(
            n,
            "max_output_tokens",
            &max_output_tokens.to_string(),
            &actual.max_output_tokens.to_string(),
        );
    }
    Ok(())
}

fn compare_raw<T>(
    n: usize,
    field: &str,
    expected: &[T],
    actual: &[T],
    raw: fn(&T) -> &str,
) -> Result<(), ModelError> {
    for (i, (left, right)) in expected.iter().zip(actual).enumerate() {
        compare_text(n, format_args!("{field}[{i}]"), raw(left), raw(right))?;
    }
    if expected.len() != actual.len() {
        return Err(ModelError::Replay(format!(
            "turn {n}: {field}[{}] length mismatch (expected {} entries, got {})",
            expected.len().min(actual.len()),
            expected.len(),
            actual.len()
        )));
    }
    Ok(())
}

// Report zero-based byte offsets, never the recorded or incoming content.
fn compare_text(n: usize, field: impl Display, left: &str, right: &str) -> Result<(), ModelError> {
    if left == right {
        return Ok(());
    }
    let offset = left
        .bytes()
        .zip(right.bytes())
        .position(|(a, b)| a != b)
        .unwrap_or_else(|| left.len().min(right.len()));
    Err(ModelError::Replay(format!(
        "turn {n}: {field} differs at byte {offset}"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_executor::block_on;
    use ievolve_core::{Item, Stop, Usage};

    type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

    fn recording() -> Result<Recording> {
        let request = ModelRequest {
            model: "test".into(),
            effort: "low".into(),
            tools: vec![serde_json::from_str(r#"{"name":"read"}"#)?].into(),
            items: vec![
                Item {
                    raw: serde_json::from_str(r#"{"role":"user"}"#)?,
                },
                Item {
                    raw: serde_json::from_str(r#"{"text":"private"}"#)?,
                },
            ],
            max_output_tokens: 16,
        };
        let turn = Turn {
            request,
            events: vec![
                ModelEvent::Text("reply".into()),
                ModelEvent::Finished {
                    stop: Stop::Complete,
                    usage: Usage::default(),
                },
            ],
        };
        Ok(Recording {
            model: "test".into(),
            effort: "low".into(),
            date: "2026-12-26".into(),
            turns: vec![turn.clone(), turn],
        })
    }

    #[test]
    fn mismatch_is_precise_private_and_does_not_consume_the_turn() -> Result<()> {
        let data = recording()?;
        let request = data.turns[0].request.clone();
        let replay = Replay::new(data)?;
        let _first = block_on(replay.stream(&request))?;
        let mut changed = request.clone();
        changed.items[1].raw = serde_json::from_str(r#"{"text": "private"}"#)?;
        changed.max_output_tokens += 1;
        let Err(ModelError::Replay(message)) = block_on(replay.stream(&changed)) else {
            panic!("changed raw bytes must fail")
        };
        assert!(message.contains("turn 2"));
        assert!(message.contains("items[1]"));
        assert!(message.contains("byte 8"));
        assert!(!message.contains("private"));
        assert!(!message.contains("max_output_tokens"));
        assert_eq!(replay.remaining()?, 1);
        let mut stream = block_on(replay.stream(&request))?;
        assert_eq!(
            block_on(stream.next()).transpose()?,
            Some(ModelEvent::Text("reply".into()))
        );
        assert_eq!(replay.remaining()?, 0);
        assert!(block_on(replay.stream(&request)).is_err());
        Ok(())
    }

    #[test]
    fn every_request_field_participates_in_order() -> Result<()> {
        let data = recording()?;
        let request = data.turns[0].request.clone();
        let replay = Replay::new(data)?;
        let mut changed = request.clone();
        changed.model.push('x');
        changed.effort.push('x');
        changed.tools = vec![serde_json::from_str(r#"{ "name":"read"}"#)?].into();
        changed.items.clear();
        changed.max_output_tokens += 1;
        for field in ["model", "effort", "tools[0]", "items", "max_output_tokens"] {
            let Err(ModelError::Replay(message)) = block_on(replay.stream(&changed)) else {
                panic!("missing mismatch for {field}")
            };
            assert!(message.contains(field), "{message}");
            if field == "max_output_tokens" {
                assert!(message.contains("byte 1"));
            }
            match field {
                "model" => changed.model.clone_from(&request.model),
                "effort" => changed.effort.clone_from(&request.effort),
                "tools[0]" => changed.tools.clone_from(&request.tools),
                "items" => changed.items.clone_from(&request.items),
                _ => {}
            }
        }
        assert_eq!(replay.remaining()?, 2);
        Ok(())
    }

    #[test]
    fn reject_incomplete_extra_or_mislabelled_turns() -> Result<()> {
        let mut data = recording()?;
        let events = data.turns[0].events.clone();
        data.turns[0].events.pop();
        assert!(Replay::new(data.clone()).is_err());
        data.turns[0].events = [events.clone(), events.clone()].concat();
        assert!(Replay::new(data.clone()).is_err());
        data.turns[0].events = events;
        data.turns[1].request.effort = "high".into();
        assert!(Replay::new(data).is_err());
        Ok(())
    }

    #[test]
    fn accepting_checks_all_requests_before_replacing_any() -> Result<()> {
        let mut data = recording()?;
        let original = serde_json::to_vec(&data)?;
        let mut changed = data.turns[0].request.clone();
        changed.max_output_tokens += 1;
        assert!(data.accept(vec![changed.clone()]).is_err());
        let mut wrong = changed.clone();
        wrong.model = "other".into();
        assert!(data.accept(vec![changed.clone(), wrong]).is_err());
        assert_eq!(serde_json::to_vec(&data)?, original);
        let old_events = data.turns[1].events.clone();
        data.accept(vec![changed.clone(), changed.clone()])?;
        assert_eq!(data.turns[1].events, old_events);
        for turn in data.turns {
            assert_eq!(turn.request.max_output_tokens, changed.max_output_tokens);
        }
        Ok(())
    }
}
