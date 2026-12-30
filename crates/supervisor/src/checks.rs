use std::collections::{HashMap, HashSet};

use ievolve_core::{Check, CheckResult, RunError, Verdict};

use crate::{Record, Session};

pub const MAX_CHECKS: usize = 64;
pub const MAX_REQUIREMENT_BYTES: usize = 512;
pub const MAX_COMMAND_BYTES: usize = 4096;

fn valid_text(text: &str, max_bytes: usize) -> bool {
    text.len() <= max_bytes && !text.trim().is_empty() && !text.chars().any(char::is_control)
}

pub fn valid_check(check: &Check) -> bool {
    valid_text(&check.requirement, MAX_REQUIREMENT_BYTES)
        && valid_text(&check.command, MAX_COMMAND_BYTES)
        && !check.command.contains("[REDACTED]")
}

fn invalid() -> RunError {
    RunError {
        code: "invalid_check".into(),
    }
}

/// Compare a single verification attempt against its exact requirements.
/// A failure is conclusive even when other checks could not run.
pub fn verdict(required: &[Check], results: &[CheckResult]) -> Verdict {
    if results.iter().any(|r| r.verdict == Verdict::Failed) {
        return Verdict::Failed;
    }
    if required.is_empty() || required.len() > MAX_CHECKS || required.len() != results.len() {
        return Verdict::NotVerified;
    }
    let mut expected = HashMap::new();
    for check in required {
        if !valid_check(check) || expected.insert(&check.requirement, check).is_some() {
            return Verdict::NotVerified;
        }
    }
    let identity = |result: &CheckResult| {
        result.evidence.as_ref().map(|proof| {
            (
                proof.baseline.clone(),
                proof.snapshot.clone(),
                proof.inputs_sha256.clone(),
                proof.original.is_some(),
            )
        })
    };
    let attempt = results.first().and_then(identity);
    for result in results {
        if identity(result) != attempt
            || result
                .evidence
                .as_ref()
                .is_some_and(|e| e.verdict() != result.verdict)
        {
            return Verdict::NotVerified;
        }
        if result.verdict != Verdict::Passed
            || expected.remove(&result.check.requirement) != Some(&result.check)
        {
            return Verdict::NotVerified;
        }
    }
    Verdict::Passed
}

#[derive(Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Checks {
    pub(super) required: Vec<Check>,
    // Explicit user overrides continue to take precedence on future project loads.
    removed: HashSet<String>,
}

impl Checks {
    pub(super) fn updated(&self, add: &[Check], remove: &[String]) -> Result<Self, RunError> {
        if remove.len() > MAX_CHECKS
            || remove
                .iter()
                .any(|name| !valid_text(name, MAX_REQUIREMENT_BYTES))
        {
            return Err(invalid());
        }
        let mut next = self.clone();
        next.required.retain(|c| !remove.contains(&c.requirement));
        next.removed.extend(remove.iter().cloned());
        for check in add {
            if !valid_check(check) {
                return Err(invalid());
            }
            match next
                .required
                .iter()
                .find(|c| c.requirement == check.requirement)
            {
                Some(existing) if existing != check => {
                    return Err(RunError {
                        code: "check_conflict".into(),
                    });
                }
                Some(_) => {}
                None if next.required.len() >= MAX_CHECKS => return Err(invalid()),
                None => next.required.push(check.clone()),
            }
        }
        Ok(next)
    }
}

/// Validate a fresh, immutable set of checks without opening a conversation.
pub fn fresh_checks(project: &[Check], extra: &[Check]) -> Result<Vec<Check>, RunError> {
    let mut all = project.to_vec();
    all.extend_from_slice(extra);
    Ok(Checks::default().updated(&all, &[])?.required)
}

impl Session {
    pub fn checks(&self) -> &[Check] {
        &self.history.checks.required
    }

    pub fn add_project_checks(&mut self, checks: &[Check]) -> Result<(), RunError> {
        self.configure_checks(checks, &[], &[])
    }

    /// Apply only explicit user edits, including re-adding a removed check.
    pub fn update_checks(&mut self, add: &[Check], remove: &[String]) -> Result<(), RunError> {
        self.configure_checks(&[], add, remove)
    }

    /// Merge project checks and user edits atomically. A project change alone
    /// cannot remove a requirement or replace its command.
    pub fn configure_checks(
        &mut self,
        project: &[Check],
        add: &[Check],
        remove: &[String],
    ) -> Result<(), RunError> {
        if remove.len() > MAX_CHECKS
            || remove.iter().any(|name| {
                !self
                    .checks()
                    .iter()
                    .chain(project)
                    .any(|check| check.requirement == *name)
            })
        {
            return Err(invalid());
        }
        let additions: Vec<_> = project
            .iter()
            .filter(|c| {
                !self.history.checks.removed.contains(&c.requirement)
                    && !remove.contains(&c.requirement)
            })
            .chain(add)
            .cloned()
            .collect();
        self.append(Record::ChecksUpdated {
            project_count: Some(additions.len() - add.len()),
            add: additions,
            remove: remove.to_vec(),
        })
    }

    /// Store sanitized evidence for auditing. Results do not change the
    /// conversation or count toward any future verification attempt.
    pub fn record_check(&mut self, result: &CheckResult) -> Result<(), RunError> {
        self.append(Record::CheckRecorded {
            result: result.clone(),
        })
    }
}
