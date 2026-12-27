use std::collections::HashSet;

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

// Only check the journal representation here. Runtime must still verify the
// exact version and its current approval against the project catalog on resume.
pub(super) fn valid_pins(pins: &[PackPin]) -> bool {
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

    /// Commit the complete selection before running a task. Resumes must reuse it.
    pub fn pin_packs(&mut self, pins: Vec<PackPin>) -> Result<(), RunError> {
        self.append(Record::PacksPinned { pins })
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
