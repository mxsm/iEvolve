//! Tool-free requests for memory, review and single-file practice.
use crate::{CloudAccess, LOCAL_MODEL, capture::Capture};
use ievolve_core::{
    Item, ItemKind, ModelError, ModelEvent, ModelProvider, ModelRequest, NewInput, Stop, Usage,
};
use ievolve_evolve::{CLOUD_MODEL, DAILY_MICROS, Job, Provider, Reason};
use ievolve_model::openai::{OpenAi, PriceTable};
use ievolve_store::{
    Store, StoreError,
    consent::Level,
    redact::{redact, sanitize_items, sanitize_request},
};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// Leave a cloud model room for several suggestions with quotes.
fn output_limit(local: bool) -> u32 {
    if local { 1024 } else { 4096 }
}

fn invalid<T>(_: T) -> StoreError {
    StoreError::InvalidQueue
}

/// The host's own problems leave the job alone. The rest count against it.
#[derive(Debug)]
pub(crate) enum Stopped {
    Host(StoreError),
    Job(Reason),
}

impl<E: Into<StoreError>> From<E> for Stopped {
    fn from(error: E) -> Self {
        Self::Host(error.into())
    }
}

/// `sent` is false when the host refused the request itself. A second attempt
/// with the same limit means that the first one never got a reply.
fn judge(error: &ModelError, sent: bool, retried: bool) -> Stopped {
    match error {
        _ if !sent => Stopped::Host(StoreError::InvalidQueue),
        _ if retried => Stopped::Job(Reason::NoReply),
        ModelError::InvalidItem | ModelError::Replay(_) | ModelError::Rejected { .. } => {
            Stopped::Job(Reason::UnusableReply)
        }
        ModelError::Busy { .. } | ModelError::Interrupted | ModelError::NeedsUser { .. } => {
            Stopped::Job(Reason::NoReply)
        }
    }
}

pub(crate) fn active(
    access: &CloudAccess,
    project: &Path,
    job: &Job,
    local: bool,
) -> Result<ievolve_store::queue::Settings, StoreError> {
    let root = access.consent.state_root(project, false).map_err(invalid)?;
    let (settings, next) = {
        let store = Store::wait_in(&root, &*access.credentials)?;
        if !store.collecting()? {
            return Err(StoreError::InvalidQueue);
        }
        (store.queue_settings()?, store.next_job()?)
    };
    if !settings.enabled || settings.paused || next.as_ref() != Some(job) {
        return Err(StoreError::InvalidQueue);
    }
    if !local {
        let grant = access.consent.settings(project).map_err(invalid)?;
        if !settings.cloud
            || !grant.openai
            || grant.level == Level::Local
            || !access.consent.memory_allowed(project).map_err(invalid)?
        {
            return Err(StoreError::InvalidQueue);
        }
    }
    if access.consent.foreground_active()? {
        return Err(StoreError::Busy);
    }
    Ok(settings)
}

fn bound(request: &ModelRequest, ceiling: u64) -> Result<(), ModelError> {
    // Count escaped bytes, provider framing and a full cache write before dispatch.
    let input = crate::switching::wire_body(request)?.len() as u64 + 1024;
    let worst = Usage {
        input,
        cache_write: input,
        output: u64::from(request.max_output_tokens),
        ..Usage::default()
    };
    if (request.model == LOCAL_MODEL && input + worst.output > 8192)
        || PriceTable::default().estimate(&request.model, &worst)? > ceiling
    {
        return Err(ModelError::InvalidItem);
    }
    Ok(())
}

pub(crate) async fn complete(
    client: &impl ModelProvider,
    request: &ModelRequest,
) -> Result<(Item, Usage), ModelError> {
    let mut stream = client.stream(request).await?;
    let mut message = None;
    while let Some(event) = stream.next().await {
        match event? {
            ModelEvent::Text(_) | ModelEvent::Thinking(_) => {}
            ModelEvent::Item(item) => match item.kind()? {
                ItemKind::Reasoning => {}
                ItemKind::Message if message.is_none() => message = Some(item),
                _ => return Err(ModelError::InvalidItem),
            },
            ModelEvent::Finished {
                stop: Stop::Complete,
                usage,
            } => {
                return Ok((message.ok_or(ModelError::InvalidItem)?, usage));
            }
            _ => return Err(ModelError::InvalidItem),
        }
    }
    Err(ModelError::Interrupted)
}

pub(crate) fn output(item: &Item) -> Result<String, StoreError> {
    let value: serde_json::Value = serde_json::from_str(item.raw.get()).map_err(invalid)?;
    if value["role"] != "assistant" {
        return Err(StoreError::InvalidQueue);
    }
    let mut text = String::new();
    for part in value["content"]
        .as_array()
        .ok_or(StoreError::InvalidQueue)?
    {
        if part["type"] != "output_text" {
            return Err(StoreError::InvalidQueue);
        }
        text.push_str(part["text"].as_str().ok_or(StoreError::InvalidQueue)?);
    }
    if text.trim().is_empty()
        || text.len() > 65536
        || text.contains('\0')
        || ievolve_tools::sensitive_snapshot_file(Path::new(""), text.as_bytes())
    {
        return Err(StoreError::InvalidQueue);
    }
    Ok(text)
}

type Check = dyn Fn(&Store, &Job, bool, &str) -> Result<bool, StoreError> + Send + Sync;

/// Bind the caller's source data and queue to the same catalog at dispatch.
pub(crate) struct Guard {
    pub root: std::path::PathBuf,
    pub authorized: Arc<AtomicBool>,
    pub matches: Box<Check>,
}

pub(crate) async fn generate(
    access: &CloudAccess,
    project: &Path,
    job: &Job,
    provider: Provider,
    prompt: &str,
    record: Option<&Path>,
    source: Guard,
) -> Result<(String, u64), Stopped> {
    let unsuitable = || Stopped::Job(Reason::UnsuitableInput);
    let unusable = || Stopped::Job(Reason::UnusableReply);
    let (model, ceiling) = match provider {
        Provider::Local if prompt.len() < 4096 => (LOCAL_MODEL, 0),
        Provider::Local => return Err(unsuitable()),
        Provider::Cloud {
            model: CLOUD_MODEL,
            max_micros: n @ 1..=DAILY_MICROS,
        } => (CLOUD_MODEL, n),
        _ => return Err(StoreError::InvalidQueue.into()),
    };
    if prompt.trim().is_empty()
        || prompt.len() > 65536
        || ievolve_tools::sensitive_snapshot_file(Path::new(""), prompt.as_bytes())
    {
        return Err(unsuitable());
    }
    let local = provider == Provider::Local;
    let limit = output_limit(local);
    let project = project.canonicalize()?;
    active(access, &project, job, local)?;
    let record = record
        .map(|p| crate::review::recording(&project, p))
        .transpose()
        .map_err(invalid)?;
    let capture = record.as_ref().map(|_| Capture::default());
    let example = capture.clone();
    let request = ModelRequest {
        model: model.into(),
        effort: "none".into(),
        tools: [].into(),
        items: vec![ievolve_model::encode(NewInput::User(prompt.into())).map_err(invalid)?],
        max_output_tokens: limit,
    };
    bound(&request, ceiling).map_err(|_| unsuitable())?;
    let guard = access.clone();
    let original = prompt.to_owned();
    let work = project.clone();
    let expected = job.clone();
    let used = AtomicBool::new(false);
    let sent = source.authorized.clone();
    let retried = Arc::new(AtomicBool::new(false));
    let again = retried.clone();
    let before = move |safe: &ModelRequest| -> Result<(), ModelError> {
        // The adapter reauthorizes every attempt, including output-limit retries.
        let second = used.swap(true, Ordering::AcqRel);
        if second && safe.max_output_tokens == limit {
            again.store(true, Ordering::Release);
        }
        if second || safe.model != model || safe.max_output_tokens != limit {
            return Err(ModelError::InvalidItem);
        }
        bound(safe, ceiling)?;
        active(&guard, &work, &expected, local).map_err(|_| ModelError::InvalidItem)?;
        let root = guard
            .consent
            .state_root(&work, false)
            .map_err(|_| ModelError::InvalidItem)?;
        if root != source.root
            || !Store::wait_in(&root, &*guard.credentials)
                .and_then(|store| (source.matches)(&store, &expected, !local, &original))
                .map_err(|_| ModelError::InvalidItem)?
        {
            return Err(ModelError::InvalidItem);
        }
        if let Some(capture) = &example {
            capture.sent(safe)?;
        }
        source.authorized.store(true, Ordering::Release);
        Ok(())
    };
    let client = if local {
        OpenAi::ollama(
            move |raw| {
                let safe = sanitize_request(raw, &"".into())?;
                before(&safe)?;
                Ok(safe)
            },
            |_| {},
        )
        .map_err(invalid)?
        .with_audit(access.model_audit(project.clone(), None))
    } else {
        access
            .checked_provider(project.clone(), PriceTable::default(), before, |_| {})
            .map_err(invalid)?
    };
    let (message, usage) =
        tokio::time::timeout(Duration::from_secs(120), complete(&client, &request))
            .await
            .map_err(|_| Stopped::Job(Reason::NoReply))?
            .map_err(|e| {
                judge(
                    &e,
                    sent.load(Ordering::Acquire),
                    retried.load(Ordering::Acquire),
                )
            })?;
    let cost = PriceTable::default()
        .estimate(model, &usage)
        .map_err(invalid)?;
    if cost > ceiling {
        return Err(unusable());
    }
    let key = if local {
        "".into()
    } else {
        access
            .credentials
            .get(crate::access::NAME)
            .map_err(|_| StoreError::Credential)?
    };
    let message = sanitize_items(&[message], &key)
        .map_err(invalid)?
        .pop()
        .ok_or(StoreError::InvalidQueue)?;
    let text = output(&message).map_err(|_| unusable())?;
    if redact(&text, &key) != text {
        return Err(unusable());
    }
    if let (Some(capture), Some(path)) = (capture, record) {
        let path = crate::review::recording(&project, &path).map_err(invalid)?;
        capture
            .finish(vec![
                ModelEvent::Item(message),
                ModelEvent::Finished {
                    stop: Stop::Complete,
                    usage,
                },
            ])
            .map_err(invalid)?;
        capture.save(&path).map_err(invalid)?;
    }
    Ok((text, cost))
}
