use crate::{CloudAccess, User, changes::Files};
use ievolve_core::{AgentEvent, Check, CheckResult, RunError, Verdict};
pub use ievolve_store::evidence::{Evidence, Kind};
use ievolve_store::{Store, redact::redact};
use ievolve_workspace::{Snapshot, Workspace};
use secrecy::SecretString;
use std::{
    collections::BTreeMap,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

pub const EVIDENCE_NOTICE: &str = "Save redacted goals, corrections, pasted content, refusals, checks and later edits to files that the agent changed locally for this project? Excerpts and search terms are readable in private storage. Key detection is incomplete. Retention is 30 days or while memory or a saved pack version needs them. Use 'ievolve evidence off' to stop. Only yes opts in.";

const EDITS_NOTICE: &str = "This project saves evidence. It can now also save later edits to files that the agent changed, with recognized keys removed. The same storage and retention apply. Include these edits? Only yes includes them.";

/// Limits for the edits saved together for one session.
const FILE_LIMIT: usize = 1024 * 1024;
const TEXT_LIMIT: usize = 256 * 1024;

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
        .map(|_| ())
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
        } else if self.user.is_some_and(User::interactive)
            && self
                .access
                .project_store(self.project)?
                .claim_edit_prompt()
                .map_err(|_| unavailable())?
        {
            let event = AgentEvent::ApprovalRequested {
                request: EDITS_NOTICE.into(),
                effects: vec![],
            };
            if crate::interaction::present(event, self.user, emit)?.as_deref() == Some("yes") {
                let store = self.access.project_store(self.project)?;
                store.allow_edits().map_err(|_| unavailable())?;
            }
        }
        Ok(())
    }

    /// Save what changed since the agent left its files. Return whether files
    /// of this run have to be remembered for the next comparison.
    pub fn edits(&self, files: &Files, now: Option<&str>) -> Result<bool, RunError> {
        let store = self.access.project_store(self.project)?;
        if !store.watching_edits().map_err(|_| unavailable())? {
            return Ok(false);
        }
        let known = store.agent_files().map_err(|_| unavailable())?;
        let Some(now) = now.filter(|_| !known.is_empty()) else {
            return Ok(true);
        };
        let current: Snapshot = now.parse().map_err(|_| unavailable())?;
        let workspace = files.workspace()?;
        let mut edits: BTreeMap<String, (u64, String, usize)> = BTreeMap::new();
        let (mut seen, mut ignored) = (vec![], vec![]);
        for file in known {
            let path = Path::new(&file.path);
            if workspace.ignores(path).map_err(|_| unavailable())? {
                ignored.push(file.path);
                continue;
            }
            let left = file.snapshot.parse().map_err(|_| unavailable())?;
            let read = |snapshot| workspace.read(snapshot, path).map_err(|_| unavailable());
            let (before, after) = (read(left)?, read(current)?);
            let Some(text) = self.describe(&file.path, before, after)? else {
                continue;
            };
            seen.push(file.path);
            let entry = edits.entry(file.session).or_default();
            entry.0 = entry.0.max(file.sequence);
            if entry.1.len() + text.len() > TEXT_LIMIT {
                entry.2 += 1;
            } else {
                entry.1.push_str(&text);
            }
        }
        // First move on, so that an interruption cannot save an edit twice.
        store
            .renew_agent_files(&seen, now)
            .and_then(|()| store.forget_agent_files(&ignored))
            .map_err(|_| unavailable())?;
        for (session, (sequence, mut text, more)) in edits {
            if more > 0 {
                text.push_str(&format!(
                    "{more} more changed files are too large to show\n"
                ));
            }
            store
                .collect(&session, sequence, Kind::Edit, &text, &self.key)
                .map_err(|_| unavailable())?;
        }
        Ok(true)
    }

    fn describe(
        &self,
        path: &str,
        before: Option<Vec<u8>>,
        after: Option<Vec<u8>>,
    ) -> Result<Option<String>, RunError> {
        if before == after {
            return Ok(None);
        }
        let note = |text: &str| Ok(Some(format!("{path} {text}\n")));
        let deleted = after.is_none();
        let (before, after) = (before.unwrap_or_default(), after.unwrap_or_default());
        if before.len().max(after.len()) > FILE_LIMIT {
            return note("changed and is too large to compare");
        }
        let (Ok(before), Ok(after)) = (String::from_utf8(before), String::from_utf8(after)) else {
            return note("is no longer UTF-8 text");
        };
        if [&before, &after]
            .iter()
            .any(|s| s.contains("PRIVATE KEY-----"))
        {
            return note("changed and contains a private key");
        }
        // Remove keys before the comparison splits the text into lines.
        let clean = |text: String| redact(&text.replace("\r\n", "\n"), &self.key);
        let (before, after) = (clean(before), clean(after));
        if deleted {
            let patch =
                Workspace::patch(Path::new(path), &before, "").map_err(|_| unavailable())?;
            return Ok(Some(format!("{path} was deleted\n{patch}")));
        }
        if before == after {
            return Ok(None);
        }
        let patch =
            Workspace::patch(Path::new(path), &before, &after).map_err(|_| unavailable())?;
        Ok(Some(patch))
    }

    fn save(&self, kind: Kind, text: &str) -> Result<Option<i64>, RunError> {
        self.access
            .project_store(self.project)?
            .collect(
                &self.session,
                self.sequence.load(Ordering::Relaxed),
                kind,
                text,
                &self.key,
            )
            .map_err(|_| unavailable())
    }

    pub fn input(&self, text: &str, default: Kind) -> Result<Option<i64>, RunError> {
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
        let id = self.save(kind, text)?;
        // Only an exact user input can identify a future evaluation task.
        #[cfg(feature = "learning")]
        let id = id.filter(|_| {
            kind != Kind::Paste
                && !text.trim().is_empty()
                && text.len() <= 16_384
                && crate::pack::inputs::safe(text)
                && redact(text, &self.key) == text
        });
        Ok(id)
    }

    pub fn check(
        &self,
        check: &CheckResult,
        explicit: &[Check],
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
            let saved = self
                .access
                .project_store(self.project)?
                .collect_check(
                    &self.session,
                    self.sequence.load(Ordering::Relaxed),
                    check,
                    explicit,
                    &self.key,
                )
                .map_err(|_| unavailable())?;
            if saved.is_some() && check.verdict == Verdict::Failed {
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

    fn phase(&self, phase: crate::Phase) {
        if let Some(user) = self.user {
            user.phase(phase);
        }
    }

    fn wants_line_stats(&self) -> bool {
        self.user.is_some_and(User::wants_line_stats)
    }

    fn line_stats(&self, message: usize, mut stats: Vec<crate::LineStats>) {
        // A path redacted in the event must not reappear via this callback.
        stats.retain(|file| redact(&file.path, &self.key) == file.path);
        if let Some(user) = self.user
            && !stats.is_empty()
        {
            user.line_stats(message, stats);
        }
    }

    fn answer(&self, event: &AgentEvent) -> Result<Option<String>, RunError> {
        self.collect_answer(event, None)
    }

    fn answer_with_preview(
        &self,
        event: &AgentEvent,
        preview: &crate::ReplacementPreview,
    ) -> Result<Option<String>, RunError> {
        self.collect_answer(event, Some(preview))
    }
}

impl Collector<'_> {
    fn collect_answer(
        &self,
        event: &AgentEvent,
        preview: Option<&crate::ReplacementPreview>,
    ) -> Result<Option<String>, RunError> {
        let Some(user) = self.user else {
            return Ok(None);
        };
        let answer = match preview {
            Some(preview) => user.answer_with_preview(event, preview)?,
            None => user.answer(event)?,
        };
        match (event, answer.as_deref()) {
            (AgentEvent::ApprovalRequested { request, .. }, Some(reason)) if reason != "yes" => {
                let body =
                    serde_json::to_string(&serde_json::json!({"request":request,"reason":reason}))
                        .map_err(|_| unavailable())?;
                self.save(Kind::Refusal, &body)?;
                return Ok(Some("no".into()));
            }
            (AgentEvent::Question { .. }, Some(text)) => {
                self.input(text, Kind::Requirement)?;
            }
            _ => {}
        }
        Ok(answer)
    }
}
