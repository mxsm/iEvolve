//! Offline test doubles and fixtures.

use std::{collections::VecDeque, sync::Mutex, vec};

use ievolve_core::{
    BoxFut, Item, ModelError, ModelEvent, ModelProvider, ModelRequest, ModelStream, NewInput,
};

type Event = Result<ModelEvent, ModelError>;

/// A scripted provider. Each request consumes one turn, even if its stream is dropped.
pub struct FakeModel {
    state: Mutex<State>,
}

struct State {
    turns: VecDeque<Vec<Event>>,
    requests: Vec<ModelRequest>,
}

struct FakeStream(vec::IntoIter<Event>);

impl FakeModel {
    pub fn new(turns: impl IntoIterator<Item = Vec<Event>>) -> Self {
        Self {
            state: Mutex::new(State {
                turns: turns.into_iter().collect(),
                requests: Vec::new(),
            }),
        }
    }

    fn state(&self) -> Result<std::sync::MutexGuard<'_, State>, ModelError> {
        self.state
            .lock()
            .map_err(|_| ModelError::Replay("fake model state poisoned".into()))
    }

    /// All requests in order, including attempts after the script ran out.
    pub fn requests(&self) -> Result<Vec<ModelRequest>, ModelError> {
        Ok(self.state()?.requests.clone())
    }
}

impl ModelProvider for FakeModel {
    fn encode(&self, input: NewInput) -> Result<Item, ModelError> {
        use serde_json::{json, value::to_raw_value};

        let value = match input {
            NewInput::Guidance(text) => {
                json!({"type":"message", "role":"developer", "content":text})
            }
            NewInput::User(text) => json!({"type":"message", "role":"user", "content":text}),
            NewInput::Pictures { text, images } => {
                let mut parts = vec![serde_json::json!({"type":"input_text","text":text})];
                parts.extend(
                    images
                        .into_iter()
                        .map(|url| serde_json::json!({"type":"input_image","image_url":url})),
                );
                serde_json::json!({"type":"message","role":"user","content":parts})
            }
            NewInput::ToolImage {
                call_id,
                output,
                image,
            } => {
                serde_json::json!({"type":"function_call_output","call_id":call_id,"output":[{"type":"input_text","text":output},{"type":"input_image","image_url":image}]})
            }
            NewInput::ToolResult { call_id, output } => {
                json!({"type":"function_call_output","call_id":call_id,"output":output})
            }
        };
        let raw = to_raw_value(&value).map_err(|_| ModelError::InvalidItem)?;
        Ok(Item { raw })
    }

    fn stream<'a>(
        &'a self,
        request: &'a ModelRequest,
    ) -> BoxFut<'a, Result<Box<dyn ModelStream>, ModelError>> {
        Box::pin(async move {
            let mut state = self.state()?;
            state.requests.push(request.clone());
            let turn = state.turns.pop_front().ok_or_else(|| {
                ModelError::Replay(format!(
                    "no scripted events for request {}",
                    state.requests.len()
                ))
            })?;
            Ok(Box::new(FakeStream(turn.into_iter())) as Box<dyn ModelStream>)
        })
    }
}

impl ModelStream for FakeStream {
    fn next(&mut self) -> BoxFut<'_, Option<Event>> {
        Box::pin(async { self.0.next() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_executor::block_on;
    use ievolve_core::{Stop, Usage};
    use serde_json::{Value, value::RawValue};

    #[test]
    fn preserves_raw_requests_and_scripted_events() -> Result<(), ModelError> {
        let bytes = r#"{ "type": "message", "score": 1.00 }"#;
        let item = Item {
            raw: RawValue::from_string(bytes.into()).map_err(|_| ModelError::InvalidItem)?,
        };
        let turns = [
            vec![
                Ok(ModelEvent::Text("partial".into())),
                Err(ModelError::Interrupted),
            ],
            vec![
                Ok(ModelEvent::Item(item.clone())),
                Ok(ModelEvent::Finished {
                    stop: Stop::Complete,
                    usage: Usage::default(),
                }),
            ],
        ];
        let model = FakeModel::new(turns.clone());
        let mut request = ModelRequest {
            model: "test".into(),
            effort: "low".into(),
            tools: [].into(),
            items: vec![item],
            max_output_tokens: 64,
        };
        for turn in turns {
            let mut stream = block_on(model.stream(&request))?;
            for event in turn {
                assert_eq!(block_on(stream.next()), Some(event));
            }
            assert!(block_on(stream.next()).is_none());
            request.items.clear();
        }

        assert!(matches!(
            block_on(model.stream(&request)),
            Err(ModelError::Replay(_))
        ));
        let requests = model.requests()?;
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[0].items[0].raw.get(), bytes);
        assert!(requests[1].items.is_empty());
        Ok(())
    }

    #[test]
    fn encodes_each_input_without_interpreting_its_text() -> Result<(), ModelError> {
        let model = FakeModel::new([]);
        let text = "line\n\"two\"";
        let encode = |input| -> Result<Value, ModelError> {
            serde_json::from_str(model.encode(input)?.raw.get())
                .map_err(|_| ModelError::InvalidItem)
        };
        let guidance = encode(NewInput::Guidance(text.into()))?;
        assert_eq!(guidance["role"], "developer");
        assert_eq!(guidance["content"], text);
        let user = encode(NewInput::User(text.into()))?;
        assert_eq!(user["role"], "user");
        assert_eq!(user["content"], text);
        let result = encode(NewInput::ToolResult {
            call_id: "abc".into(),
            output: text.into(),
        })?;
        assert_eq!(result["type"], "function_call_output");
        assert_eq!(result["call_id"], "abc");
        assert_eq!(result["output"], text);
        assert!(model.requests()?.is_empty());
        Ok(())
    }
}
