//! Private session logging and opt-in, sanitized example capture.
use ievolve_core::{
    BoxFut, Item, ItemKind, ModelError, ModelEvent, ModelProvider, ModelRequest, ModelStream,
    NewInput, RunError,
};
use ievolve_model::{Recording, Turn};
use ievolve_store::credentials::Credentials;
use ievolve_supervisor::Session;
use serde_json::{Value, value::to_raw_value};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex},
};
use time::OffsetDateTime;

#[derive(Default, Clone)]
pub(crate) struct Capture(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    request: Option<ModelRequest>,
    turns: Vec<Turn>,
}

impl Capture {
    pub fn sent(&self, request: &ModelRequest) -> Result<(), ModelError> {
        self.0.lock().map_err(|_| ModelError::InvalidItem)?.request = Some(request.clone());
        Ok(())
    }

    pub(crate) fn finish(&self, events: Vec<ModelEvent>) -> Result<(), ModelError> {
        let mut state = self.0.lock().map_err(|_| ModelError::InvalidItem)?;
        let request = state.request.take().ok_or(ModelError::InvalidItem)?;
        state.turns.push(Turn { request, events });
        Ok(())
    }

    pub fn save(&self, path: &Path) -> Result<(), RunError> {
        self.export(path).map_err(|_| RunError {
            code: "recording_failed".into(),
        })
    }

    /// Keep a completed, sanitized prefix of a stopped example. An unfinished
    /// stream has not passed RunLog's assembled-text redaction check.
    #[cfg(all(test, feature = "learning"))]
    pub(crate) fn save_completed(&self, path: &Path) -> Result<(), RunError> {
        {
            let mut state = self.0.lock().map_err(|_| RunError {
                code: "recording_failed".into(),
            })?;
            let count = state
                .turns
                .iter()
                .take_while(|turn| {
                    matches!(
                        turn.events.last(),
                        Some(ModelEvent::Finished {
                            stop: ievolve_core::Stop::Complete,
                            ..
                        })
                    )
                })
                .count();
            if count == 0 {
                return Ok(());
            }
            state.turns.truncate(count);
        }
        self.save(path)
    }

    fn export(&self, path: &Path) -> Result<(), ModelError> {
        let mut turns =
            std::mem::take(&mut self.0.lock().map_err(|_| ModelError::InvalidItem)?.turns);
        let mut ids = BTreeMap::new();
        for turn in &mut turns {
            for item in &mut turn.request.items {
                scrub(item, &mut ids)?;
            }
            for event in &mut turn.events {
                if let ModelEvent::Item(item) = event {
                    scrub(item, &mut ids)?;
                }
            }
        }
        let first = &turns.first().ok_or(ModelError::InvalidItem)?.request;
        Recording {
            model: first.model.clone(),
            effort: first.effort.clone(),
            date: OffsetDateTime::now_utc().date().to_string(),
            turns,
        }
        .save_new(path)
    }
}

fn scrub(item: &mut Item, ids: &mut BTreeMap<String, String>) -> Result<(), ModelError> {
    let mut value: Value =
        serde_json::from_str(item.raw.get()).map_err(|_| ModelError::InvalidItem)?;
    let fields = value.as_object_mut().ok_or(ModelError::InvalidItem)?;
    let mut changed = fields.remove("id").is_some();
    if let Some(encrypted) = fields.get_mut("encrypted_content") {
        *encrypted = Value::String("[redacted]".into());
        changed = true;
    }
    if fields.get("type").and_then(Value::as_str) == Some("reasoning")
        && let Some(content) = fields.get_mut("content")
    {
        *content = Value::Array(Vec::new());
        changed = true;
    }
    if let Some(call) = fields.get_mut("call_id") {
        let next = ids.len() + 1;
        let id = ids
            .entry(call.as_str().ok_or(ModelError::InvalidItem)?.into())
            .or_insert_with(|| format!("fixture{next}"))
            .clone();
        if matches!(item.kind()?, ItemKind::ToolResult { .. }) {
            let output = fields.get("output").ok_or(ModelError::InvalidItem)?;
            let input = if let Some(text) = output.as_str() {
                NewInput::ToolResult {
                    call_id: id,
                    output: text.into(),
                }
            } else {
                let output_text = output[0]["text"].as_str().ok_or(ModelError::InvalidItem)?;
                let image = output[1]["image_url"]
                    .as_str()
                    .ok_or(ModelError::InvalidItem)?;
                NewInput::ToolImage {
                    call_id: id,
                    output: output_text.into(),
                    image: image.into(),
                }
            };
            *item = ievolve_model::encode(input)?;
            return Ok(());
        }
        *call = Value::String(id);
        changed = true;
    }
    if changed {
        item.raw = to_raw_value(&value).map_err(|_| ModelError::InvalidItem)?;
    }
    Ok(())
}

#[derive(Clone)]
pub(crate) struct RunLog {
    pub session: Arc<Mutex<Session>>,
    pub vault: Arc<dyn Credentials>,
    pub example: Option<Capture>,
}

fn failed() -> ModelError {
    ModelError::NeedsUser {
        code: "session_failed".into(),
    }
}

impl RunLog {
    /// Called in the blocking authorization worker, after credential masking.
    pub fn sent(&self, request: &ModelRequest) -> Result<(), ModelError> {
        let bytes = crate::switching::wire_body(request)?;
        self.session
            .lock()
            .map_err(|_| failed())?
            .sent(request, &bytes)
            .map_err(|_| failed())?;
        if let Some(example) = &self.example {
            example.sent(request)?;
        }
        Ok(())
    }

    fn finish(&self, mut events: Vec<ModelEvent>) -> Result<(), ModelError> {
        if matches!(
            events.last(),
            Some(ModelEvent::Finished {
                stop: ievolve_core::Stop::Complete,
                ..
            })
        ) {
            let items: Vec<_> = events
                .iter()
                .filter_map(|e| match e {
                    ModelEvent::Item(item) => Some(item.clone()),
                    _ => None,
                })
                .collect();
            let key = self.vault.redaction_key().map_err(|_| failed())?;
            let items = ievolve_store::redact::sanitize_items(&items, &key)?;
            self.session
                .lock()
                .map_err(|_| failed())?
                .completed(&items)
                .map_err(|_| failed())?;
            if self.example.is_some() {
                let mut safe = items.into_iter();
                for event in &mut events {
                    if let ModelEvent::Item(item) = event {
                        *item = safe.next().ok_or_else(failed)?;
                    }
                }
                // Deltas can split a credential. Refuse the entire example if
                // displaying either assembled stream would need redaction.
                for thinking in [true, false] {
                    let combined = events
                        .iter()
                        .filter_map(|e| match e {
                            ModelEvent::Text(text) if !thinking => Some(text.as_str()),
                            ModelEvent::Thinking(text) if thinking => Some(text.as_str()),
                            _ => None,
                        })
                        .collect::<String>();
                    if ievolve_store::redact::redact(&combined, &key) != combined {
                        return Err(failed());
                    }
                }
            }
        }
        if let Some(example) = &self.example {
            example.finish(events)?;
        }
        Ok(())
    }
}

pub(crate) struct RecordingProvider<'a> {
    pub provider: &'a dyn ModelProvider,
    pub log: RunLog,
    pub progress: Option<(&'a dyn crate::User, crate::Phase)>,
}
struct Stream {
    inner: Box<dyn ModelStream>,
    capture: RunLog,
    events: Vec<ModelEvent>,
}

impl ModelProvider for RecordingProvider<'_> {
    fn encode(&self, input: NewInput) -> Result<Item, ModelError> {
        self.provider.encode(input)
    }
    fn stream<'a>(
        &'a self,
        request: &'a ModelRequest,
    ) -> BoxFut<'a, Result<Box<dyn ModelStream>, ModelError>> {
        Box::pin(async move {
            let inner = self.provider.stream(request).await?;
            if let Some((user, phase)) = self.progress {
                user.phase(phase);
            }
            Ok(Box::new(Stream {
                inner,
                capture: self.log.clone(),
                events: Vec::new(),
            }) as Box<dyn ModelStream>)
        })
    }
}

impl ModelStream for Stream {
    fn next(&mut self) -> BoxFut<'_, Option<Result<ModelEvent, ModelError>>> {
        Box::pin(async move {
            let event = self.inner.next().await?;
            if let Ok(e) = &event {
                if matches!(e, ModelEvent::Discarded) {
                    self.events.clear();
                } else {
                    self.events.push(e.clone());
                }
                if matches!(e, ModelEvent::Finished { .. }) {
                    let log = self.capture.clone();
                    let events = std::mem::take(&mut self.events);
                    let saved = tokio::task::spawn_blocking(move || log.finish(events)).await;
                    if !matches!(saved, Ok(Ok(()))) {
                        return Some(Err(failed()));
                    }
                }
            }
            Some(event)
        })
    }
}

#[cfg(test)]
mod private_output {
    use super::*;

    #[test]
    fn exports_remove_private_reasoning_and_response_ids() -> Result<(), Box<dyn std::error::Error>>
    {
        let mut item: Item = serde_json::from_str(
            r#"{"type":"reasoning","id":"provider-id","content":[{"type":"reasoning_text","text":"private fixture"}]}"#,
        )?;
        scrub(&mut item, &mut BTreeMap::new())?;
        assert!(!item.raw.get().contains("private fixture"));
        assert!(!item.raw.get().contains("provider-id"));
        assert_eq!(item.kind()?, ItemKind::Reasoning);
        Ok(())
    }
}
