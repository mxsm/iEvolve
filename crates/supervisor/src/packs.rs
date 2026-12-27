use std::collections::{BTreeMap, HashSet};

use ievolve_core::RunError;
use serde::{Deserialize, Serialize};

use crate::{Record, Session};

/// The identity of one version selected for a task. A pin grants no authority.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackPin {
    pub id: String,
    pub version: u32,
    pub content_sha: String,
}

/// Context of the last task's sole blocking pack check. A continuation
/// still needs fresh acceptance receipts and a live project approval.
#[cfg(feature = "learning")]
pub struct PackFailure {
    pub pin: PackPin,
    pub approval: String,
    pub snapshot: String,
    pub checks: Vec<ievolve_core::Check>,
    pub tools: [u8; 32],
}

// Only check the journal representation here. Runtime must still verify the
// exact version and its current approval against the project catalog on resume.
pub(super) fn valid_pins(pins: &[PackPin], approvals: &BTreeMap<String, String>) -> bool {
    if !approvals.is_empty() && pins.len() != approvals.len() {
        return false;
    }
    let mut ids = HashSet::new();
    pins.iter().all(|pin| {
        (1..=64).contains(&pin.id.len())
            && pin
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            && ids.insert(&pin.id)
            && pin.version > 0
            && pin.content_sha.len() == 64
            && pin
                .content_sha
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    }) && approvals.iter().all(|(id, approval)| {
        ids.contains(id)
            && approval.len() == 32
            && approval
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

pub(super) fn valid_note(note: &str) -> bool {
    note.len() <= 4096 && !note.trim().is_empty() && !note.chars().any(char::is_control)
}

impl Session {
    /// An unfinished task retains its original selection, including an empty list.
    pub fn pack_pins(&self) -> Option<&[PackPin]> {
        self.history.pack_pins.as_deref()
    }

    /// The session event sequence at which the current nonempty selection began.
    #[cfg(feature = "learning")]
    pub fn pack_task_sequence(&self) -> Option<u64> {
        self.pack_pins()
            .filter(|pins| !pins.is_empty())
            .map(|_| self.history.pack_task_sequence)
    }

    /// An old journal with no recorded approval cannot adopt a new one.
    #[cfg(feature = "learning")]
    pub fn pack_approval(&self, id: &str) -> Option<&str> {
        self.pack_task_sequence()?;
        self.history.pack_approvals.get(id).map(String::as_str)
    }

    /// Bind a conclusive failure to the unfinished task. Its encrypted journal
    /// already contains the exact pin, approval, checkpoint and required checks.
    #[cfg(feature = "learning")]
    pub fn record_pack_failure(
        &mut self,
        pack: &str,
        message: usize,
        snapshot: &str,
        tools: [u8; 32],
    ) -> Result<(), RunError> {
        if self.pack_approval(pack).is_none()
            || self.checks().is_empty()
            || !self.history.owns_pack_snapshot(message, snapshot)
        {
            return Ok(());
        }
        self.append(Record::PackFailure {
            pack: pack.into(),
            tools,
        })
    }

    /// Read before recording the next session event or dropping task pins.
    #[cfg(feature = "learning")]
    pub fn pack_failure(&self) -> Option<PackFailure> {
        let (id, tools) = self.history.pack_failure.as_ref()?;
        Some(PackFailure {
            pin: self.pack_pins()?.iter().find(|p| &p.id == id)?.clone(),
            approval: self.pack_approval(id)?.into(),
            snapshot: self.latest_snapshot()?.into(),
            checks: self.checks().to_vec(),
            tools: *tools,
        })
    }

    /// Bind approvals atomically with the task's complete pack selection.
    #[cfg(feature = "learning")]
    pub fn pin_approved_packs(
        &mut self,
        pins: Vec<PackPin>,
        approvals: BTreeMap<String, String>,
    ) -> Result<(), RunError> {
        self.append(Record::PacksPinned { pins, approvals })
    }

    /// Commit the complete selection before running a task. Resumes must reuse it.
    pub fn pin_packs(&mut self, pins: Vec<PackPin>) -> Result<(), RunError> {
        self.append(Record::PacksPinned {
            pins,
            approvals: BTreeMap::new(),
        })
    }

    /// Start without packs or narrow an interrupted task to an empty selection.
    /// A single record prevents a crash from reopening selection on resume.
    pub fn skip_packs(&mut self) -> Result<(), RunError> {
        self.append(Record::PacksSkipped)
    }

    /// Record a sanitized, single-line decision of up to 4,096 bytes privately.
    pub fn pack_note(&mut self, note: &str) -> Result<(), RunError> {
        self.append(Record::PackNote { note: note.into() })
    }

    /// End the task after its last attempt. Leave interrupted tasks pinned.
    pub fn finish_packs(&mut self) -> Result<(), RunError> {
        self.append(Record::PacksFinished)
    }
}

#[cfg(test)]
mod tests;
