//! UI operations. Session event cursors belong to one project and session.
use crate::{CloudAccess, SessionOptions};
use ievolve_core::{AgentEvent, RunError};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

pub enum Action<'a> {
    Review {
        target: crate::ReviewTarget,
        limits: crate::Limits,
        record: Option<&'a Path>,
    },
    Run {
        goal: &'a str,
        options: SessionOptions<'a>,
    },
    Undo {
        id: &'a str,
        message: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Update {
    pub sequence: u64,
    pub event: AgentEvent,
}

pub struct Follow {
    client: CloudAccess,
    project: std::path::PathBuf,
    id: String,
    after: u64,
    pending: std::collections::VecDeque<Update>,
}

impl Follow {
    pub async fn next(&mut self) -> Result<Update, Refusal> {
        loop {
            if let Some(update) = self.pending.pop_front() {
                self.after = update.sequence;
                return Ok(update);
            }
            let client = self.client.clone();
            let project = self.project.clone();
            let id = self.id.clone();
            let after = self.after;
            let changes = tokio::task::spawn_blocking(move || client.events(&project, &id, after))
                .await
                .map_err(|_| {
                    Refusal::new(
                        RunError {
                            code: "session_failed".into(),
                        },
                        "follow",
                    )
                })??;
            if changes.is_empty() {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            } else {
                self.pending = changes.into();
            }
        }
    }
}

#[derive(Debug, thiserror::Error, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[error("execution failed: {code}")]
pub struct Refusal {
    pub code: String,
    pub details: BTreeMap<String, String>,
}

impl Refusal {
    fn new(error: RunError, action: &str) -> Self {
        let mut details = BTreeMap::from([("action".into(), action.into())]);
        if matches!(
            error.code.as_str(),
            "project_consent_required" | "provider_unavailable" | "credential_unavailable"
        ) {
            details.insert("provider".into(), crate::access::NAME.into());
        }
        Self {
            code: error.code,
            details,
        }
    }
    fn with(mut self, name: &str, value: impl ToString) -> Self {
        self.details.insert(name.into(), value.to_string());
        self
    }
}

impl CloudAccess {
    pub fn follow(&self, project: &Path, id: &str, after: u64) -> Follow {
        Follow {
            client: self.clone(),
            project: project.to_owned(),
            id: id.into(),
            after,
            pending: Default::default(),
        }
    }
    /// The observer receives only committed updates. Returning an error
    /// disconnects the controller, never grants permission.
    pub async fn act(
        &self,
        project: &Path,
        action: Action<'_>,
        emit: impl FnMut(Update) -> Result<(), RunError> + Send,
    ) -> Result<(), Refusal> {
        self.act_controlled(project, action, Default::default(), emit)
            .await
    }

    pub async fn act_controlled(
        &self,
        project: &Path,
        action: Action<'_>,
        control: crate::Control,
        emit: impl FnMut(Update) -> Result<(), RunError> + Send,
    ) -> Result<(), Refusal> {
        match action {
            Action::Review {
                target,
                limits,
                record,
            } => self
                .review(project, target, limits, record, control, emit)
                .await
                .map_err(|e| Refusal::new(e, "review")),
            Action::Run { goal, options } => {
                let kind = if options.id.is_some() {
                    "resume"
                } else {
                    "run"
                };
                let prompt = self.prompt_user(project, &options);
                let options = SessionOptions {
                    user: prompt
                        .as_ref()
                        .map(|p| p as &dyn crate::User)
                        .or(options.user),
                    ..options
                };
                self.run_numbered(project, goal, options, control, emit)
                    .await
                    .map_err(|e| Refusal::new(e, kind))
            }
            Action::Undo { id, message } => self
                .undo(project, id, message)
                .map_err(|e| Refusal::new(e, "undo").with("message", message)),
        }
    }

    /// Get a snapshot after an exclusive cursor. Pass zero to read everything
    /// and poll with the last acknowledged sequence to follow another writer.
    pub fn events(&self, project: &Path, id: &str, after: u64) -> Result<Vec<Update>, Refusal> {
        let refused = |e| Refusal::new(e, "events").with("after", after);
        let root = self.consent.state_root(project, false).map_err(|_| {
            refused(RunError {
                code: "session_missing".into(),
            })
        })?;
        let events = ievolve_supervisor::Session::events(&root, &*self.credentials, id, after)
            .map_err(refused)?;
        Ok(events
            .into_iter()
            .map(|(sequence, event)| Update { sequence, event })
            .collect())
    }
}

// Mask before either the encrypted journal or a UI sees a frame. Keep a
// bounded suffix of each output channel to catch secrets split across frames.
pub(crate) struct Feed {
    key: secrecy::SecretString,
    tails: [String; 2],
}

impl Feed {
    pub fn new(key: secrecy::SecretString) -> Self {
        Self {
            key,
            tails: Default::default(),
        }
    }

    pub(crate) fn mask(&mut self, mut event: AgentEvent) -> Result<AgentEvent, RunError> {
        use ievolve_store::redact::redact;
        use secrecy::ExposeSecret;
        let invalid = || RunError {
            code: "sensitive_event".into(),
        };
        let channel = usize::from(matches!(event, AgentEvent::Thinking(_)));
        if let AgentEvent::Text(ref mut text) | AgentEvent::Thinking(ref mut text) = event {
            let tail = &mut self.tails[channel];
            *text = redact(text, &self.key);
            let combined = format!("{tail}{text}");
            if redact(&combined, &self.key) != combined {
                *text = "[REDACTED]".into();
            }
            tail.push_str(text);
            let start = tail
                .len()
                .saturating_sub(self.key.expose_secret().len().max(64) * 6);
            tail.drain(..tail.ceil_char_boundary(start));
            return Ok(event);
        }
        let wire = serde_json::to_string(&event).map_err(|_| invalid())?;
        let safe = redact(&wire, &self.key);
        if safe == wire {
            return Ok(event);
        }
        // A different prompt would misrepresent the action being approved.
        if matches!(
            event,
            AgentEvent::ApprovalRequested { .. }
                | AgentEvent::Question { .. }
                | AgentEvent::PlanUpdated(_)
        ) {
            return Err(invalid());
        }
        serde_json::from_str(&safe).map_err(|_| invalid())
    }
    pub fn record(
        &mut self,
        session: &mut ievolve_supervisor::Session,
        event: AgentEvent,
    ) -> Result<Update, RunError> {
        let event = self.mask(event)?;
        let sequence = session.record_event(&event)?;
        Ok(Update { sequence, event })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_batches_cannot_reassemble_a_credential() -> Result<(), RunError> {
        let mut feed = Feed::new("synthetic-credential".into());
        let mut text = String::new();
        for piece in ["synthetic-", "cred", "ential"] {
            if let AgentEvent::Text(t) = feed.mask(AgentEvent::Text(piece.into()))? {
                text.push_str(&t);
            }
        }
        assert!(!text.contains("synthetic-credential"));
        assert!(
            feed.mask(AgentEvent::ApprovalRequested {
                request: "synthetic-credential".into(),
                effects: vec![]
            })
            .is_err()
        );
        Ok(())
    }
}
