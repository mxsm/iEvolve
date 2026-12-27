//! Find out whether an entry is still true.
use super::{MemoryView, Result, invalid, store_error};
use crate::{CloudAccess, terminal, verification::check_verdict};
use ievolve_core::{RunError, Verdict};
use ievolve_store::{
    Store,
    memory::{Entry, Proof},
    redact::redact,
};
use ievolve_tools::Project;
use std::{path::Path, time::Duration};

const TIME_LIMIT: Duration = Duration::from_secs(60);

/// A command that the user has to approve before it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryCheck {
    pub id: i64,
    pub command: String,
}

/// Whether the text contains this exact name, not only a part of a longer one.
fn mentions(text: &str, name: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(name).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + name.len()..].chars().next();
        !(before.is_some_and(word) && name.starts_with(word)
            || after.is_some_and(word) && name.ends_with(word))
    })
}

/// Whether the file or symbol exists. A question or command has no answer here.
pub(crate) fn present(project: &Project, proof: &Proof) -> Option<bool> {
    let read = |path: &str| project.current(path).ok().flatten();
    match proof {
        Proof::File(path) => Some(read(path).is_some()),
        Proof::Symbol { name, path } => {
            Some(read(path).is_some_and(|b| mentions(&String::from_utf8_lossy(&b), name)))
        }
        Proof::Command(_) | Proof::Question(_) => None,
    }
}

/// Refuse a new check that would fail at once, which is often a typing error.
pub(super) fn validate(project: &Path, proof: &Proof) -> Result<()> {
    match present(&Project::open(project)?, proof) {
        Some(false) => Err(RunError {
            code: "memory_check_not_found".into(),
        }),
        _ => Ok(()),
    }
}

/// Mark entries whose file or symbol is gone, and clear the mark when it is
/// back. Return the entries that changed and whether they are marked now.
pub(crate) fn recheck(
    project: &Path,
    store: &Store,
    entries: &[Entry],
) -> Result<Vec<(i64, bool)>> {
    let mut root = None;
    let mut changed = vec![];
    for entry in entries.iter().filter(|e| e.status != "retired") {
        let Some(proof @ (Proof::File(_) | Proof::Symbol { .. })) = &entry.details.check else {
            continue;
        };
        let root = match &mut root {
            Some(root) => root,
            none => none.insert(Project::open(project)?),
        };
        let gone = present(root, proof) == Some(false);
        if store.set_gone(entry.id, gone).map_err(store_error)? {
            changed.push((entry.id, gone));
        }
    }
    Ok(changed)
}

impl CloudAccess {
    /// Run the command of an entry on a copy of the project, without network
    /// access. Call this only after the user approved this exact command.
    pub fn run_memory_check(&self, p: &Path, check: &MemoryCheck) -> Result<MemoryView> {
        let store = self.project_store(p)?;
        let current = super::find(&store, check.id)?.details.check;
        if current != Some(Proof::Command(check.command.clone())) {
            return Err(invalid());
        }
        let key = self.memory_key(&store)?;
        let files = terminal::stage(&Project::open(p)?, &terminal::policy(p)?, &key)?;
        let tools = self.sandbox_tools(p).map_err(|_| RunError {
            code: "sandbox_tools_unavailable".into(),
        })?;
        let (result, _) = ievolve_sandbox::run_cancellable(
            files,
            &check.command,
            false,
            TIME_LIMIT,
            &tools,
            || false,
        )
        .map_err(|_| RunError {
            code: "sandbox_unavailable".into(),
        })?;
        let status = result.status.map(i64::from);
        let verdict = check_verdict(status, status == Some(0));
        let mut view = MemoryView::default();
        if verdict != Verdict::Passed {
            // Show the end of the output without control characters.
            let output = redact(&result.output, &key);
            let lines = output.lines().collect::<Vec<_>>();
            for line in &lines[lines.len().saturating_sub(20)..] {
                view.lines
                    .push(line.chars().filter(|c| !c.is_control()).collect());
            }
        }
        if verdict == Verdict::NotVerified {
            view.lines
                .push("The command could not run to its end, so the entry did not change.".into());
        } else {
            store
                .record_check(check.id, &check.command, verdict == Verdict::Passed)
                .map_err(store_error)?;
        }
        let shown = MemoryView::show(&store, &super::find(&store, check.id)?)?;
        view.lines.extend(shown.lines);
        Ok(view)
    }
}

#[cfg(test)]
mod tests {
    use super::mentions;

    #[test]
    fn a_symbol_is_a_whole_name() {
        let text = "fn readV1() {} // 旧readV1x, impl Cart::total";
        for name in ["readV1", "Cart::total", "total", "()"] {
            assert!(mentions(text, name), "{name}");
        }
        for name in ["readV", "eadV1", "otal", "readV2"] {
            assert!(!mentions(text, name), "{name}");
        }
    }
}
