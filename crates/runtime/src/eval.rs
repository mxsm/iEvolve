//! Project-private evaluation catalog.
use crate::{CloudAccess, pack::inputs};
pub use ievolve_store::eval::{Class, Entry, Split};
use ievolve_tools::evaluation::Files;
use serde::{Deserialize, Serialize};
use std::path::Path;

mod environment;
pub(crate) mod intervention;
mod memory;
mod run;
pub use ievolve_evolve::{schedule::StoppingRule, verdict::Pairing};
#[cfg(test)]
pub(crate) use run::approval_fixture;
pub use run::{Behavior, Benefit, Category, Decision, Report};
pub use run::{Plan, RunPreview, RunRequest, RunSummary, pairing_notice};
mod trial;
pub use ievolve_evolve::trial::{Arm, Missing, Outcome, Receipt};
pub use trial::{Comparison, Trial};

mod admission;
#[cfg(test)]
mod commit_tests;
#[cfg(test)]
mod qualification;
mod task;
#[cfg(test)]
mod tests;

const INVALID: &str = "Invalid evaluation source. Check the task, files and hidden test paths.";
const MISSING: &str = "Cannot read this evaluation in the current project.";

pub enum Import<'a> {
    Folder(&'a Path),
    Commit {
        commit: &'a str,
        goal: &'a str,
        command: &'a str,
        hidden: &'a [String],
    },
    Task {
        session: &'a str,
        message: usize,
        requirement: Option<&'a str>,
        hidden: &'a [String],
    },
}

#[derive(Serialize, Deserialize)]
enum Origin {
    Folder,
    Commit(String),
    Task { session: String, message: usize },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Description {
    goal: String,
    command: String,
    #[serde(default, skip_serializing_if = "ievolve_core::CheckShell::is_posix")]
    shell: ievolve_core::CheckShell,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Problem {
    origin: Origin,
    description: Description,
    initial: Files,
    reference: Files,
    hidden: Files,
}

/// The caller supplies a positive task from Store::practice_input. Check only
/// reference edits, keeping the paths and the answer inside the evaluator.
pub(crate) fn matches_practice(body: &[u8], pattern: &str) -> bool {
    serde_json::from_slice::<Problem>(body).is_ok_and(|problem| {
        problem.validate(Class::Positive).is_ok()
            && problem.reference.keys().any(|path| {
                crate::pack::proposal::related_pattern(path).is_ok_and(|derived| {
                    derived == pattern || (cfg!(windows) && derived.eq_ignore_ascii_case(pattern))
                })
            })
    })
}

/// Only the evaluator may access input files, tests and answers.
pub struct Candidate(Problem);

#[derive(Serialize)]
pub struct Details {
    #[serde(flatten)]
    pub entry: Entry,
    #[serde(flatten)]
    pub preview: Preview,
}

#[derive(Serialize)]
pub struct Preview {
    pub origin: &'static str,
    pub initial_files: usize,
    pub changed_files: usize,
    pub hidden_files: usize,
}

fn permitted(path: &Path, bytes: &[u8]) -> bool {
    let Some(name) = path.to_str() else {
        return false;
    };
    !name.contains('\\')
        && !name.eq_ignore_ascii_case(crate::verification::CONFIG)
        && inputs::allowed(name)
        && bytes.len() <= 1024 * 1024
        && !ievolve_tools::sensitive_snapshot_file(path, bytes)
        && std::str::from_utf8(bytes).is_ok_and(inputs::safe)
}

impl Problem {
    fn validate(&self, class: Class) -> Result<(), String> {
        let Description { goal, command, .. } = &self.description;
        if goal.trim().is_empty()
            || goal.len() > 16 * 1024
            || !inputs::safe(goal)
            || command.trim().is_empty()
            || command.len() > 4096
            || command.contains(char::is_control)
            || !inputs::safe(command)
            || self.initial.is_empty()
            || self.hidden.is_empty() != (class == Class::Negative)
            || (class != Class::Negative && self.reference.is_empty())
        {
            return Err(INVALID.into());
        }
        // Each file must remain distinct on a case-insensitive filesystem.
        // Only a reference edit may replace an existing path, with exact case.
        let mut paths = std::collections::BTreeSet::new();
        for (files, is_patch) in [
            (&self.initial, false),
            (&self.reference, true),
            (&self.hidden, false),
        ] {
            if files.len() > 1024
                || files.values().map(String::len).sum::<usize>() > 4 * 1024 * 1024
            {
                return Err(INVALID.into());
            }
            for (name, text) in files {
                if !permitted(Path::new(name), text.as_bytes()) {
                    return Err(INVALID.into());
                }
                if is_patch && let Some(original) = self.initial.get(name) {
                    if original == text {
                        return Err(INVALID.into());
                    }
                    continue;
                }
                if !paths.insert(name.to_lowercase()) {
                    return Err(INVALID.into());
                }
            }
        }
        for path in &paths {
            if path
                .match_indices('/')
                .any(|(i, _)| paths.contains(&path[..i]))
            {
                return Err(INVALID.into());
            }
        }
        Ok(())
    }

    fn from_change(
        origin: Origin,
        description: Description,
        initial: Files,
        mut reference: Files,
        paths: &[String],
    ) -> Result<Self, String> {
        let mut hidden = Files::new();
        for path in paths {
            hidden.insert(path.clone(), reference.remove(path).ok_or(INVALID)?);
        }
        Ok(Self {
            origin,
            description,
            initial,
            reference,
            hidden,
        })
    }
}

impl Candidate {
    pub fn preview(&self) -> Preview {
        Preview {
            origin: match &self.0.origin {
                Origin::Folder => "folder",
                Origin::Commit(_) => "commit",
                Origin::Task { .. } => "task",
            },
            initial_files: self.0.initial.len(),
            changed_files: self.0.reference.len(),
            hidden_files: self.0.hidden.len(),
        }
    }
}

impl CloudAccess {
    /// Parse a source once. This neither runs its command nor admits it to the catalog.
    pub fn prepare_evaluation(
        &self,
        project: &Path,
        class: Class,
        source: Import<'_>,
    ) -> Result<Candidate, String> {
        let problem = match source {
            Import::Folder(folder) => {
                let files = ievolve_tools::evaluation::read(project, folder).map_err(
                    |_| "Cannot read a standalone evaluation folder outside the project.",
                )?;
                Problem {
                    origin: Origin::Folder,
                    description: serde_json::from_str(&files.task).map_err(|_| INVALID)?,
                    initial: files.initial,
                    reference: files.reference,
                    hidden: files.hidden,
                }
            }
            Import::Commit {
                commit,
                goal,
                command,
                hidden,
            } => {
                let pair = ievolve_workspace::review::evaluation_commit(project, commit, permitted)
                    .map_err(|_| "Cannot import this commit and its parent.")?;
                Problem::from_change(
                    Origin::Commit(commit.into()),
                    Description {
                        goal: goal.into(),
                        command: command.into(),
                        shell: ievolve_core::CheckShell::native(),
                    },
                    pair.parent,
                    pair.changed,
                    hidden,
                )?
            }
            Import::Task {
                session,
                message,
                requirement,
                hidden,
            } => {
                let verified = task::verified(self, project, session, message)?;
                let mut checks = verified
                    .checks
                    .into_iter()
                    .filter(|check| requirement.is_none_or(|name| name == check.requirement));
                let error = "Select exactly one verified requirement.";
                let check = checks.next().ok_or(error)?;
                if checks.next().is_some() {
                    return Err(error.into());
                }
                Problem::from_change(
                    Origin::Task {
                        session: session.into(),
                        message,
                    },
                    Description {
                        goal: verified.goal,
                        command: check.command,
                        shell: check.shell,
                    },
                    verified.initial,
                    verified.changed,
                    hidden,
                )?
            }
        };
        problem.validate(class)?;
        Ok(Candidate(problem))
    }

    pub fn evaluations(&self, project: &Path) -> Result<Vec<Entry>, String> {
        self.project_store(project)
            .map_err(|_| MISSING)?
            .evaluations()
            .map_err(|_| MISSING.into())
    }
    pub fn show_evaluation(&self, project: &Path, id: i64) -> Result<Details, String> {
        let (entry, bytes) = self
            .project_store(project)
            .map_err(|_| MISSING)?
            .evaluation(id)
            .map_err(|_| MISSING)?;
        let problem: Problem = serde_json::from_slice(&bytes).map_err(|_| MISSING)?;
        problem.validate(entry.class).map_err(|_| MISSING)?;
        Ok(Details {
            entry,
            preview: Candidate(problem).preview(),
        })
    }
    pub fn remove_evaluation(&self, project: &Path, id: i64) -> Result<(), String> {
        let root = self
            .consent
            .state_root(project, false)
            .map_err(|_| MISSING)?;
        let _lease=ievolve_store::eval::runs::lease(&root)
            .map_err(|_| "Cannot remove tasks while an evaluation is in progress or its lock is unavailable.")?;
        self.project_store(project)
            .map_err(|_| MISSING)?
            .remove_evaluation(id)
            .map_err(|_| MISSING.into())
    }
}
