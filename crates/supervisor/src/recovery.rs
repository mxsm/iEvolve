use std::collections::HashSet;

use ievolve_core::{AgentEvent, RunError, ToolCall, ToolOutput, Verdict};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{History, Record, Session, failed};
mod publication;
pub use publication::PublicationIntent;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileState {
    Applied,
    Unchanged,
    Conflict,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Digests {
    pub(super) before: Option<[u8; 32]>,
    pub(super) after: [u8; 32],
}

/// An intended file replacement, borrowed until the intent is journaled.
pub type ProposalChange<'a> = (&'a str, Option<&'a [u8]>, &'a [u8]);

/// Only the relative path and hashes are needed to inspect a stalled proposal.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProposalFile {
    path: String,
    digests: Digests,
}

impl Digests {
    fn state(&self, current: Option<&[u8]>) -> FileState {
        let actual = current.map(digest);
        if actual == Some(self.after) {
            FileState::Applied
        } else if actual == self.before {
            FileState::Unchanged
        } else {
            FileState::Conflict
        }
    }
}

impl ProposalFile {
    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn state(&self, current: Option<&[u8]>) -> FileState {
        self.digests.state(current)
    }
}

pub(super) enum Intent {
    Command,
    File(Digests),
    Proposal(Vec<ProposalFile>),
    Batch(PublicationIntent),
}

pub(super) struct Pending {
    pub(super) call: ToolCall,
    baseline: Option<String>,
    intent: Intent,
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

// The runtime still has to resolve and authorize the target when recovering.
// Reject paths that are not portable relative names before journaling them.
fn valid_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or_default().trim_end();
    !name.is_empty()
        && !name.ends_with([' ', '.'])
        && !name
            .chars()
            .any(|c| c.is_control() || r#"\\:*?"<>|"#.contains(c))
        && !matches!(lower.as_str(), ".git" | ".gitignore" | ".env")
        && !lower.starts_with(".env.")
        && !matches!(stem, "con" | "nul" | "aux" | "prn" | "conin$" | "conout$")
        && !stem
            .strip_prefix("com")
            .or_else(|| stem.strip_prefix("lpt"))
            .is_some_and(|n| {
                matches!(
                    n,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
}

fn validate_path(path: &str) -> Result<(), RunError> {
    if path.len() > 1024
        || path.contains("[REDACTED]")
        || path.split('/').count() > 32
        || !path.split('/').all(valid_name)
    {
        return Err(failed());
    }
    Ok(())
}

pub(super) fn validate_proposal(files: &[ProposalFile]) -> Result<(), RunError> {
    if files.is_empty() {
        return Err(failed());
    }
    let mut destinations = HashSet::new();
    for file in files {
        validate_path(&file.path)?;
        #[cfg(windows)]
        let name = file.path.to_lowercase();
        #[cfg(not(windows))]
        let name = &file.path;
        if !destinations.insert(name) || file.digests.before == Some(file.digests.after) {
            return Err(failed());
        }
    }
    Ok(())
}

pub(super) fn retain_path(call: &mut ToolCall) -> Result<(), RunError> {
    #[derive(Deserialize, Serialize)]
    struct Target {
        path: String,
    }
    let Target { path } = serde_json::from_str(call.arguments.get()).map_err(|_| failed())?;
    #[cfg(windows)]
    let path = path.replace('\\', "/");
    validate_path(&path)?;
    call.arguments = serde_json::value::to_raw_value(&Target { path }).map_err(|_| failed())?;
    Ok(())
}

impl History {
    pub(super) fn validate_call(&self, call: &ToolCall, allowed: &[&str]) -> Result<(), RunError> {
        if self.pending.is_some()
            || !allowed.contains(&call.name.as_str())
            || call.call_id.trim().is_empty()
            || !call.arguments.get().trim_start().starts_with('{')
            || self.call_ids.contains(&call.call_id)
        {
            return Err(failed());
        }
        Ok(())
    }

    pub(super) fn read_index(&self, id: &str) -> Result<usize, RunError> {
        self.reads
            .iter()
            .position(|c| c.call_id == id)
            .ok_or_else(failed)
    }

    pub(super) fn start_command(&mut self, call: ToolCall, intent: Intent) {
        #[derive(Deserialize)]
        struct Shell {
            background: bool,
        }
        self.had_background |= call.name == "shell"
            && serde_json::from_str::<Shell>(call.arguments.get()).is_ok_and(|s| s.background);
        self.call_ids.insert(call.call_id.clone());
        self.pending = Some(Pending {
            call,
            baseline: self.timeline.latest.clone(),
            intent,
        });
    }

    pub(super) fn validate_published(&self, count: usize, ok: bool) -> Result<(), RunError> {
        match self.pending.as_ref().map(|pending| &pending.intent) {
            Some(Intent::Batch(batch))
                if count == batch.completed && count == batch.files.len() =>
            {
                Ok(())
            }
            Some(Intent::Proposal(files))
                if count <= files.len() && ok == (count == files.len()) =>
            {
                Ok(())
            }
            _ => Err(failed()),
        }
    }

    pub(super) fn finish_command(
        &mut self,
        result: ToolOutput,
        uncertain: bool,
        published: Option<usize>,
    ) -> Result<(), RunError> {
        let pending = self.pending.take().ok_or_else(failed)?;
        let call = pending.call;
        if let Intent::Batch(batch) = &pending.intent
            && call.name == "delegate_edit"
        {
            self.unverified_proposals.extend(
                batch
                    .files
                    .iter()
                    .take(batch.completed)
                    .map(|f| f.path.clone()),
            );
        }
        if let Intent::Proposal(files) = pending.intent {
            // Recovery may lack a completion record. In that case only a
            // confirmed unchanged batch can safely omit verification.
            let changed = result.ok || uncertain || self.timeline.latest != pending.baseline;
            let count = published.unwrap_or(if changed { files.len() } else { 0 });
            self.unverified_proposals
                .extend(files.into_iter().take(count).map(|file| file.path));
        }
        if uncertain {
            self.uncertain.push(call.clone());
        }
        self.unreported.push((call, result));
        Ok(())
    }

    pub(super) fn observe_verification(&mut self, event: &AgentEvent) {
        // A single check, an interrupted suite, or an unrelated summary
        // cannot settle a proposal. Only the parent's complete report can.
        if let AgentEvent::Summary {
            changed,
            checks,
            verdict,
        } = event
            && self.pending.is_none()
            && *verdict != Verdict::NotVerified
            && checks.len() == self.checks.required.len()
            && crate::verdict(&self.checks.required, checks) == *verdict
        {
            self.unverified_proposals
                .retain(|path| !changed.contains(path));
        }
    }
}

impl Session {
    /// Record the intended file change without copying the proposed content
    /// or the previous contents into the recovery record.
    pub fn file_started(
        &mut self,
        call: &ToolCall,
        before: Option<&[u8]>,
        after: &[u8],
    ) -> Result<(), RunError> {
        self.append(Record::FileStarted {
            call: call.clone(),
            before: before.map(digest),
            after: digest(after),
        })
    }

    /// Missing and empty files are distinct. A legacy intent has no evidence.
    pub fn file_state(&self, current: Option<&[u8]>) -> Option<FileState> {
        match &self.history.pending.as_ref()?.intent {
            Intent::File(digests) => Some(digests.state(current)),
            _ => None,
        }
    }

    /// Reserve a single parent call ID for the entire batch before any write.
    /// The latest parent snapshot is the baseline even if a newer snapshot
    /// is recorded before the interrupted command can finish.
    pub fn proposal_started(
        &mut self,
        call: &ToolCall,
        files: &[ProposalChange<'_>],
    ) -> Result<(), RunError> {
        let files = files
            .iter()
            .map(|&(path, before, after)| ProposalFile {
                #[cfg(windows)]
                path: path.replace('\\', "/"),
                #[cfg(not(windows))]
                path: path.to_owned(),
                digests: Digests {
                    before: before.map(digest),
                    after: digest(after),
                },
            })
            .collect();
        self.append(Record::ProposalStarted {
            call: call.clone(),
            files,
        })
    }

    pub fn proposal_finished(
        &mut self,
        id: &str,
        result: &ToolOutput,
        published: usize,
    ) -> Result<(), RunError> {
        self.append(Record::CommandFinished {
            id: id.into(),
            result: result.clone(),
            published: Some(published),
        })
    }

    pub fn pending_proposal(&self) -> Option<&[ProposalFile]> {
        match &self.history.pending.as_ref()?.intent {
            Intent::Proposal(files) => Some(files),
            Intent::Batch(batch) => Some(&batch.files),
            _ => None,
        }
    }

    /// Changes that must still go through the parent's verification loop.
    pub fn unverified_proposal_paths(&self) -> Vec<String> {
        self.history.unverified_proposals.iter().cloned().collect()
    }

    pub fn pending_baseline(&self) -> Option<&str> {
        self.history.pending.as_ref()?.baseline.as_deref()
    }

    pub fn read_started(&mut self, call: &ToolCall) -> Result<(), RunError> {
        self.append(Record::ReadStarted { call: call.clone() })
    }

    pub fn read_finished(&mut self, id: &str, result: &ToolOutput) -> Result<(), RunError> {
        self.append(Record::ReadFinished {
            id: id.into(),
            result: result.clone(),
        })
    }

    /// Outstanding reads in journal start order, including parallel calls.
    pub fn pending_reads(&self) -> Vec<ToolCall> {
        self.history.reads.clone()
    }

    /// Completions in journal order since the most recent send or rewind.
    pub fn unreported(&self) -> &[(ToolCall, ToolOutput)] {
        &self.history.unreported
    }

    pub fn had_background(&self) -> bool {
        self.history.had_background
    }

    /// Resolve the pending intent without treating the action as safe to retry.
    pub fn accept_unknown(&mut self, id: &str, result: &ToolOutput) -> Result<(), RunError> {
        self.append(Record::CommandUncertain {
            id: id.into(),
            result: result.clone(),
        })
    }

    /// These actions need fresh approval even after a conversation rewind.
    pub fn uncertain_commands(&self) -> &[ToolCall] {
        &self.history.uncertain
    }
}
