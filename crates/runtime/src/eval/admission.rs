//! Admit only tasks whose reference change has an independently observed result.
use super::*;
use ievolve_core::Verdict;
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};

const UNVERIFIED: &str = "Insufficient evidence. The offline evaluation check could not complete.";
const CONFLICT: &str =
    "Cannot save this evaluation. Check the source, earlier use and split assignment.";

fn digest(hash: &mut Sha256, value: &str) {
    hash.update((value.len() as u64).to_le_bytes());
    hash.update(value.as_bytes());
}

// Hash the removed and added lines in sorted path order. Instructions, hidden
// tests, unrelated files and unchanged context must not create a fresh identity.
pub(super) fn change_key(initial: &Files, changes: &Files) -> String {
    let mut hash = Sha256::new();
    hash.update(b"change/v1/");
    for (path, text) in changes {
        let old = initial.get(path).map_or("", String::as_str);
        let before = old.lines().collect::<Vec<_>>();
        let after = text.lines().collect::<Vec<_>>();
        let prefix = before
            .iter()
            .zip(&after)
            .take_while(|(a, b)| a == b)
            .count();
        let (before, after) = (&before[prefix..], &after[prefix..]);
        let suffix = before
            .iter()
            .rev()
            .zip(after.iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        if before.is_empty() && after.is_empty() && initial.contains_key(path) {
            continue;
        }
        digest(&mut hash, path);
        for lines in [before, after] {
            hash.update(((lines.len() - suffix) as u64).to_le_bytes());
            for line in &lines[..lines.len() - suffix] {
                digest(&mut hash, line);
            }
        }
    }
    hex::encode(hash.finalize())
}

/// Each check receives one fresh private tree. Output may contain the hidden
/// tests themselves. Only the observed status can leave the sandbox boundary.
pub(super) fn check(
    files: Files,
    description: &Description,
    tools: &[String],
    deadline: Option<Instant>,
) -> Verdict {
    if description.shell != ievolve_core::CheckShell::native() {
        return Verdict::NotVerified;
    }
    let end = Instant::now() + Duration::from_secs(60);
    let end = deadline.map_or(end, |limit| limit.min(end));
    let expired = || Instant::now() >= end;
    let result = ievolve_sandbox::spawn_cancellable(
        files.into_iter().collect(),
        &description.command,
        false,
        tools,
        expired,
    )
    .and_then(|job| job.wait_cancellable(expired));
    match result {
        Ok(update) if !expired() && !update.unsupported => match update.status {
            Some(0) => Verdict::Passed,
            // Timeouts, interruptions, launch failures and signals are inconclusive.
            Some(1..=123) => Verdict::Failed,
            _ => Verdict::NotVerified,
        },
        _ => Verdict::NotVerified,
    }
}

impl Problem {
    fn qualify(&self, class: Class, tools: &[String]) -> Result<(), String> {
        if self.description.shell != ievolve_core::CheckShell::native() {
            return Err(
                "shell_mismatch. Review this evaluation command for the current platform.".into(),
            );
        }
        let run = |with_reference: bool| {
            let mut files = self.initial.clone();
            if with_reference {
                files.extend(self.reference.clone());
            }
            files.extend(self.hidden.clone());
            check(files, &self.description, tools, None)
        };
        match (class, run(false)) {
            (_, Verdict::NotVerified) => Err(UNVERIFIED.into()),
            (Class::Negative, Verdict::Passed) => Ok(()),
            (Class::Negative, _) => Err("Original tests failed on the negative example.".into()),
            (_, Verdict::Failed) => match run(true) {
                Verdict::Passed => Ok(()),
                Verdict::Failed => {
                    Err("The reference change did not pass the hidden tests.".into())
                }
                _ => Err(UNVERIFIED.into()),
            },
            _ => Err("The hidden tests must fail before applying the reference change.".into()),
        }
    }
}

#[test]
fn hidden_checks_keep_their_original_interpreter() -> Result<(), Box<dyn std::error::Error>> {
    use ievolve_core::CheckShell;
    let legacy = r#"{"goal":"Case","command":"exit 0"}"#;
    let mut description: Description = serde_json::from_str(legacy)?;
    assert_eq!(description.shell, CheckShell::PosixSh);
    assert_eq!(serde_json::to_string(&description)?, legacy);
    description.shell = CheckShell::PowerShell;
    let stored = serde_json::to_string(&description)?;
    assert_eq!(
        serde_json::from_str::<Description>(&stored)?.shell,
        description.shell
    );
    description.shell = match CheckShell::native() {
        CheckShell::PowerShell => CheckShell::PosixSh,
        CheckShell::PosixSh => CheckShell::PowerShell,
    };
    assert_eq!(
        check(Files::new(), &description, &[], None),
        Verdict::NotVerified
    );
    Ok(())
}

impl CloudAccess {
    /// Admission is an explicit controller action. No model can select a split.
    pub fn add_evaluation(
        &self,
        project: &Path,
        split: Split,
        class: Class,
        source: Import<'_>,
    ) -> Result<Entry, String> {
        let _lease = if let Import::Task { session, .. } = &source {
            let root = self
                .consent
                .state_root(project, false)
                .map_err(|_| MISSING)?;
            // Do not use the lease of an active interactive controller for import.
            if self.lease.is_some() {
                return Err(CONFLICT.into());
            }
            Some(self.control_for(&root, session).map_err(|_| CONFLICT)?)
        } else {
            None
        };
        let Candidate(task) = self.prepare_evaluation(project, class, source)?;
        let tools = self.command_tools(project).map_err(|_| UNVERIFIED)?;
        task.qualify(class, &tools)?;
        let change = if task.reference.is_empty() {
            change_key(&Files::new(), &task.initial)
        } else {
            change_key(&task.initial, &task.reference)
        };
        let source = match &task.origin {
            Origin::Folder => hex::encode(Sha256::digest(format!("folder/v1/{change}"))),
            Origin::Commit(id) => ievolve_store::eval::commit_key(id),
            Origin::Task { session, message } => {
                hex::encode(Sha256::digest(format!("task/v1/{session}/{message}")))
            }
        };
        let bytes = serde_json::to_vec(&task).map_err(|_| INVALID)?;
        // Publish between background jobs. An in-flight review cannot adopt
        // evidence between the source check and the split assignment.
        let _worker = self
            .consent
            .worker()
            .map_err(|_| "Background work is active. No evaluation saved.")?;
        let store = self.project_store(project).map_err(|_| MISSING)?;
        match &task.origin {
            Origin::Task { session, .. } => {
                store.save_task_evaluation(split, class, &source, &change, &bytes, session)
            }
            _ => store.save_evaluation(split, class, &source, &change, &bytes),
        }
        .map_err(|_| CONFLICT.into())
    }
}
