//! A standalone, tool-free reviewer. Only the host chooses the input and renders citations.
mod context;
mod findings;
#[cfg(all(test, feature = "learning"))]
pub(crate) mod holdout;

use crate::{
    CloudAccess, Control, Limits, Update,
    capture::{Capture, RecordingProvider, RunLog},
    interface::Feed,
    meter::Meter,
};
use ievolve_core::{AgentEvent, ModelError, ModelRequest, NewInput, RunError};
use ievolve_model::openai::PriceTable;
use ievolve_store::{memory::Audience, redact::redact};
use ievolve_supervisor::Session;
use ievolve_workspace::review::{self, ReviewDiff, Target};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

fn error(code: &str) -> RunError {
    RunError { code: code.into() }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReviewTarget {
    Working,
    Branch { branch: String, base: String },
    Commit(String),
}

impl ReviewTarget {
    pub fn parse(command: &str) -> Result<Self, RunError> {
        if command.chars().any(char::is_control) {
            return Err(error("invalid_review"));
        }
        match command.split_whitespace().collect::<Vec<_>>().as_slice() {
            ["/review"] => Ok(Self::Working),
            ["/review", "branch", branch, base]
                if review::valid_branch(branch) && review::valid_branch(base) =>
            {
                Ok(Self::Branch {
                    branch: (*branch).into(),
                    base: (*base).into(),
                })
            }
            ["/review", "commit", id] if review::valid_commit(id) => Ok(Self::Commit((*id).into())),
            _ => Err(error("invalid_review")),
        }
    }

    fn target(&self) -> Target<'_> {
        match self {
            Self::Working => Target::Working,
            Self::Branch { branch, base } => Target::Branch { branch, base },
            Self::Commit(id) => Target::Commit(id),
        }
    }
}

pub(crate) fn recording(project: &Path, path: &Path) -> Result<PathBuf, RunError> {
    let invalid = || error("invalid_recording");
    let parent = path
        .parent()
        .ok_or_else(invalid)?
        .canonicalize()
        .map_err(|_| invalid())?;
    if !path.is_absolute() || parent.starts_with(project) || path.try_exists().unwrap_or(true) {
        return Err(invalid());
    }
    Ok(parent.join(path.file_name().ok_or_else(invalid)?))
}

fn request(
    selection: crate::Selection,
    diff: &mut ReviewDiff,
) -> Result<(ModelRequest, u64), RunError> {
    let encode = |input| ievolve_model::encode(input).map_err(|_| error("invalid_input"));
    let instructions = encode(NewInput::Guidance(
        findings::INSTRUCTIONS.replace("\r\n", "\n"),
    ))?;
    let context = encode(NewInput::User(
        serde_json::json!({
            "project_instructions":diff.context,
        })
        .to_string(),
    ))?;
    let max_output_tokens = 2048;
    // Count the encoded bytes, including JSON escaping. Leave room for the
    // response, the message envelope and provider framing.
    let mut remaining = crate::profile(&selection.model)?
        .context
        .min(ievolve_kernel::context::THRESHOLD)
        .saturating_sub(u64::from(max_output_tokens) + 1024)
        .saturating_sub((instructions.raw.get().len() + context.raw.get().len()) as u64);
    let mut items = vec![instructions, context];
    for patch in std::mem::take(&mut diff.patches) {
        let item = encode(NewInput::User(
            serde_json::json!({
                "path":patch.path,"patch":patch.text,
            })
            .to_string(),
        ))?;
        if let Some(left) = remaining.checked_sub(item.raw.get().len() as u64 + 16) {
            items.push(item);
            diff.patches.push(patch);
            remaining = left;
        } else {
            diff.omitted.push(patch.path);
        }
    }
    Ok((
        ModelRequest {
            model: selection.model,
            effort: selection.effort,
            tools: [].into(),
            items,
            max_output_tokens,
        },
        remaining,
    ))
}

impl CloudAccess {
    pub(crate) async fn review(
        &self,
        project: &Path,
        target: ReviewTarget,
        limits: Limits,
        record: Option<&Path>,
        control: Control,
        mut send: impl FnMut(Update) -> Result<(), RunError> + Send,
    ) -> Result<(), RunError> {
        let control = control.child();
        if control.cancelled() {
            return Err(error("interrupted"));
        }
        let project = project
            .canonicalize()
            .map_err(|_| error("invalid_project"))?;
        #[cfg(feature = "learning")]
        let _foreground = self
            .foreground(&project)
            .map_err(|_| error("session_failed"))?;
        let record = record.map(|p| recording(&project, p)).transpose()?;
        let selection = self.selection.clone().unwrap_or_default();
        self.authorize_model(&project, &selection)?;
        let account = Meter::limited(limits);
        let deadline = account.deadline();
        let vault = self.redaction(&selection);
        let key = vault
            .redaction_key()
            .map_err(|_| error("credential_unavailable"))?;
        let root = self
            .consent
            .state_root(&project, true)
            .map_err(|_| error("session_failed"))?;
        let mut session = Session::open(&root, &*self.credentials, None)?;
        let id = session.id().to_owned();
        let _lease = self.control_for(&root, &id)?;
        session.select_model(&selection.model, &selection.effort)?;
        let mut feed = Feed::new(key.clone());
        send(feed.record(
            &mut session,
            AgentEvent::Notice(format!("Review session {id}")),
        )?)?;
        let work = project.clone();
        let folder = self.folder.clone();
        let mask = key.clone();
        let stop = control.clone();
        let access = self.clone();
        let (mut diff, revisions) = tokio::task::spawn_blocking(move || {
            let notes = ievolve_tools::instructions(&work, folder.as_deref().unwrap_or(&work))?;
            let permitted = |path: &Path, bytes: &[u8]| {
                let safe = |s: &str| redact(s, &mask) == s;
                !stop.cancelled()
                    && !ievolve_tools::sensitive_snapshot_file(path, bytes)
                    && path.to_str().is_some_and(safe)
                    && std::str::from_utf8(bytes).is_ok_and(safe)
            };
            let store = match target {
                ReviewTarget::Working => None,
                _ => Some(access.project_store(&work)?),
            };
            let mut revisions = Vec::new();
            let revision = |id: &str| {
                if !store
                    .as_ref()
                    .is_some_and(|s| matches!(s.is_holdout_commit(id), Ok(false)))
                {
                    return false;
                }
                revisions.push(id.to_owned());
                true
            };
            let diff = review::read_with_context_filtered(
                &work,
                target.target(),
                permitted,
                notes,
                revision,
            )
            .map_err(|_| error("review_unavailable"))?;
            Ok::<_, RunError>((diff, revisions))
        })
        .await
        .map_err(|_| error("review_unavailable"))??;
        if control.cancelled() {
            return Err(error("interrupted"));
        }
        let audience = if selection.local() {
            Audience::Local
        } else {
            Audience::Cloud
        };
        let model = selection.model.clone();
        let route = crate::switching::Route::new(&selection, &key)?;
        let allow_memory = !selection.deepseek();
        let (mut input, mut remaining) = request(selection, &mut diff)?;
        let query = diff
            .patches
            .iter()
            .flat_map(|p| [p.path.as_str(), p.text.as_str()])
            .collect::<Vec<_>>()
            .join("\n");
        let mut used = vec![];
        let mut missing = false;
        if allow_memory && !query.is_empty() {
            for entry in self.review_memory(&project, &query, audience)? {
                let rule = context::data(&entry);
                // A confirmed rule can quote sensitive material from an old file.
                if ievolve_tools::sensitive_snapshot_file(Path::new(""), rule.as_bytes())
                    || redact(&rule, &key) != rule
                {
                    continue;
                }
                let item = ievolve_model::encode(NewInput::User(rule))
                    .map_err(|_| error("invalid_input"))?;
                if let Some(left) = remaining.checked_sub(item.raw.get().len() as u64 + 16) {
                    remaining = left;
                    input.items.push(item);
                    used.push(entry);
                } else {
                    missing = true;
                }
            }
        }
        let capture = record.as_ref().map(|_| Capture::default());
        let log = RunLog {
            session: Arc::new(Mutex::new(session)),
            vault,
            example: capture.clone(),
        };
        let mut emit = |event| {
            let update = {
                let mut session = log.session.lock().map_err(|_| error("session_failed"))?;
                feed.record(&mut session, event)?
            };
            send(update)
        };
        let access = self.clone();
        let work = project.clone();
        let stop = control.clone();
        let limits = account.remaining_limits()?;
        let meter = Arc::new(Mutex::new(account));
        if missing {
            emit(AgentEvent::Notice(
                "Some matching memories did not fit in the review.".into(),
            ))?;
        }
        let provider =
            self.metered_provider(&project, route, meter.clone(), log.clone(), move || {
                if stop.cancelled() {
                    return Err(ModelError::Interrupted);
                }
                let changed = || ModelError::NeedsUser {
                    code: "memory_scope_changed".into(),
                };
                let store = access.project_store(&work).map_err(|_| changed())?;
                // A holdout may have been registered since the diff was read.
                if revisions
                    .iter()
                    .any(|id| !matches!(store.is_holdout_commit(id), Ok(false)))
                {
                    return Err(ModelError::NeedsUser {
                        code: "review_unavailable".into(),
                    });
                }
                let mut ids = Vec::new();
                for entry in &used {
                    if store
                        .usable_memory(entry.id, audience)
                        .map_err(|_| changed())?
                        .as_ref()
                        != Some(entry)
                    {
                        return Err(changed());
                    }
                    ids.push(entry.id);
                }
                if !ids.is_empty() {
                    store.record_load(&id, 1, &ids).map_err(|_| changed())?;
                }
                if !store
                    .history_allowed(&id, audience)
                    .map_err(|_| changed())?
                {
                    return Err(changed());
                }
                Ok(())
            })?;
        for name in &diff.omitted {
            emit(AgentEvent::Notice(format!("Omitted from review: {name}")))?;
        }
        for name in &diff.withheld {
            // The name itself can contain the match.
            let name = if redact(name, &key) == *name {
                name
            } else {
                "a file with a protected name"
            };
            emit(AgentEvent::Notice(format!(
                "Not reviewed, may contain secrets: {name}"
            )))?;
        }
        let skipped = match diff.omitted.len() + diff.withheld.len() {
            0 => String::new(),
            1 => "\n1 changed file was not reviewed. The notices name it.".into(),
            n => format!("\n{n} changed files were not reviewed. The notices name them."),
        };
        if diff.patches.is_empty() {
            return emit(AgentEvent::Text(format!("No reviewable changes.{skipped}")));
        }
        let mut reply = String::new();
        let prices = PriceTable::default();
        let result = ievolve_kernel::run_controlled(
            &RecordingProvider {
                provider: &provider,
                log: log.clone(),
                progress: None,
            },
            &[],
            input,
            limits,
            |tokens| prices.estimate(&model, tokens),
            |event| {
                match event {
                    AgentEvent::Text(text) => reply.push_str(&text),
                    AgentEvent::Discarded => reply.clear(),
                    _ => {}
                }
                Ok(())
            },
            (deadline, &control.kernel),
        )
        .await;
        let receipts = meter
            .lock()
            .map_err(|_| error("meter_unavailable"))?
            .receipts();
        for receipt in receipts {
            emit(receipt)?;
        }
        result?;
        if let (Some(c), Some(path)) = (capture, record) {
            if recording(&project, &path)? != path {
                return Err(error("invalid_recording"));
            }
            c.save(&path)?;
        }
        let report = findings::render(&reply, &diff.patches)
            .ok_or_else(|| error("invalid_review_response"))?;
        emit(AgentEvent::Text(report + &skipped))
    }
}
