//! Optional example capture. Never serialize transport metadata or raw reasoning.
use ievolve_core::{
    BoxFut, Item, ItemKind, ModelError, ModelEvent, ModelProvider, ModelRequest, ModelStream,
    NewInput, RunError,
};
use ievolve_model::{Recording, Turn};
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

    fn finish(&self, events: Vec<ModelEvent>) -> Result<(), ModelError> {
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
    if let Some(call) = fields.get_mut("call_id") {
        let next = ids.len() + 1;
        let id = ids
            .entry(call.as_str().ok_or(ModelError::InvalidItem)?.into())
            .or_insert_with(|| format!("fixture{next}"))
            .clone();
        if matches!(item.kind()?, ItemKind::ToolResult { .. }) {
            let output = fields
                .get("output")
                .and_then(Value::as_str)
                .ok_or(ModelError::InvalidItem)?
                .into();
            *item = ievolve_model::encode(NewInput::ToolResult {
                call_id: id,
                output,
            })?;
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

pub(crate) struct RecordingProvider<'a>(pub &'a dyn ModelProvider, pub Capture);
struct Stream {
    inner: Box<dyn ModelStream>,
    capture: Capture,
    events: Vec<ModelEvent>,
}

impl ModelProvider for RecordingProvider<'_> {
    fn encode(&self, input: NewInput) -> Result<Item, ModelError> {
        self.0.encode(input)
    }
    fn stream<'a>(
        &'a self,
        request: &'a ModelRequest,
    ) -> BoxFut<'a, Result<Box<dyn ModelStream>, ModelError>> {
        Box::pin(async move {
            let inner = self.0.stream(request).await?;
            Ok(Box::new(Stream {
                inner,
                capture: self.1.clone(),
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
                if matches!(e, ModelEvent::Finished { .. })
                    && let Err(err) = self.capture.finish(std::mem::take(&mut self.events))
                {
                    return Some(Err(err));
                }
            }
            Some(event)
        })
    }
}
