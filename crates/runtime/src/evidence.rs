use crate::{CloudAccess, User};
use ievolve_core::{AgentEvent, CheckResult, RunError, Verdict};
use ievolve_store::Store;
pub use ievolve_store::evidence::{Evidence, Kind};
use secrecy::SecretString;
use std::{
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

pub const EVIDENCE_NOTICE: &str = "Save redacted goals, corrections, pasted content, refusals and checks locally for this project? Excerpts and search terms are readable in private storage. Key detection is incomplete. Retention is 30 days or while memory needs them. Use 'ievolve evidence off' to stop. Only yes opts in.";

pub(crate) struct Collector<'a> {
    pub access: &'a CloudAccess,
    pub project: &'a Path,
    pub session: String,
    pub key: SecretString,
    pub user: Option<&'a dyn User>,
    pub sequence: AtomicU64,
}

fn unavailable() -> RunError {
    RunError {
        code: "project_store_unavailable".into(),
    }
}

impl CloudAccess {
    pub(crate) fn project_store(&self, project: &Path) -> Result<Store, RunError> {
        let root = self
            .consent
            .state_root(project, true)
            .map_err(|_| unavailable())?;
        let store = Store::wait_in(&root, &*self.credentials).map_err(|_| unavailable())?;
        let share = self
            .consent
            .memory_allowed(project)
            .map_err(|_| unavailable())?;
        if store.sharing_enabled().map_err(|_| unavailable())? != share {
            store.allow_new_memory(share).map_err(|_| unavailable())?;
        }
        Ok(store)
    }

    pub fn set_collection(&self, project: &Path, enabled: bool) -> Result<(), RunError> {
        self.project_store(project)?
            .set_collection(enabled)
            .map_err(|_| unavailable())
    }

    pub fn collecting(&self, project: &Path) -> Result<bool, RunError> {
        self.project_store(project)?
            .collecting()
            .map_err(|_| unavailable())
    }

    pub fn evidence(&self, project: &Path, query: Option<&str>) -> Result<Vec<Evidence>, RunError> {
        self.project_store(project)?
            .evidence(query)
            .map_err(|_| unavailable())
    }

    pub fn record_steering(
        &self,
        project: &Path,
        id: &str,
        text: &str,
        pasted: bool,
    ) -> Result<(), RunError> {
        if !self.collecting(project)? {
            return Ok(());
        }
        let selection = self.session_model(project, id)?;
        let key = self
            .redaction(&selection)
            .get(crate::access::NAME)
            .map_err(|_| unavailable())?;
        let last = self
            .events(project, id, 0)
            .map_err(|_| unavailable())?
            .last()
            .map_or(0, |e| e.sequence);
        Collector {
            access: self,
            project,
            session: id.into(),
            user: None,
            sequence: last.into(),
            key,
        }
        .input(
            text,
            if pasted {
                Kind::Paste
            } else {
                Kind::Correction
            },
        )
    }
}

impl Collector<'_> {
    pub fn setup(
        &self,
        emit: &mut impl FnMut(AgentEvent) -> Result<(), RunError>,
    ) -> Result<(), RunError> {
        if self.user.is_some_and(User::interactive)
            && self
                .access
                .project_store(self.project)?
                .claim_evidence_prompt()
                .map_err(|_| unavailable())?
        {
            let event = AgentEvent::ApprovalRequested {
                request: EVIDENCE_NOTICE.into(),
                effects: vec![],
            };
            if crate::interaction::present(event, self.user, emit)?.as_deref() == Some("yes") {
                self.access.set_collection(self.project, true)?;
            }
        }
        Ok(())
    }

    fn save(&self, kind: Kind, text: &str) -> Result<bool, RunError> {
        self.access
            .project_store(self.project)?
            .collect(
                &self.session,
                self.sequence.load(Ordering::Relaxed),
                kind,
                text,
                &self.key,
            )
            .map(|id| id.is_some())
            .map_err(|_| unavailable())
    }

    pub fn input(&self, text: &str, default: Kind) -> Result<(), RunError> {
        let kind = if self.user.is_some_and(User::pasted)
            || text.contains(['\r', '\n'])
            || text.chars().count() >= 1024
        {
            Kind::Paste
        } else if default != Kind::Paste
            && ["correction:", "actually,", "no,", "纠正", "更正", "不对"]
                .iter()
                .any(|p| text.trim_start().to_lowercase().starts_with(p))
        {
            Kind::Correction
        } else {
            default
        };
        self.save(kind, text)?;
        Ok(())
    }

    pub fn check(
        &self,
        check: &CheckResult,
        failed: &mut Vec<CheckResult>,
    ) -> Result<(), RunError> {
        let previous = failed.iter().position(|r| r.check == check.check);
        if check.verdict == Verdict::Passed
            && let Some(i) = previous
        {
            let original = failed.remove(i);
            let both = serde_json::to_string(&[&original, check]).map_err(|_| unavailable())?;
            self.save(Kind::Repair, &both)?;
        } else {
            let body = serde_json::to_string(check).map_err(|_| unavailable())?;
            if self.save(Kind::Check, &body)? && check.verdict == Verdict::Failed {
                if let Some(i) = previous {
                    failed.remove(i);
                }
                failed.push(check.clone());
            }
        }
        Ok(())
    }
}

impl User for Collector<'_> {
    fn interactive(&self) -> bool {
        self.user.is_some_and(User::interactive)
    }

    fn answer(&self, event: &AgentEvent) -> Result<Option<String>, RunError> {
        let Some(user) = self.user else {
            return Ok(None);
        };
        let answer = user.answer(event)?;
        match (event, answer.as_deref()) {
            (AgentEvent::ApprovalRequested { request, .. }, Some(reason)) if reason != "yes" => {
                let body =
                    serde_json::to_string(&serde_json::json!({"request":request,"reason":reason}))
                        .map_err(|_| unavailable())?;
                self.save(Kind::Refusal, &body)?;
                return Ok(Some("no".into()));
            }
            (AgentEvent::Question { .. }, Some(text)) => self.input(text, Kind::Requirement)?,
            _ => {}
        }
        Ok(answer)
    }
}
