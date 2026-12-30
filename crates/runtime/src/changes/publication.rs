//! One sequence of per-file compare-and-replace operations for every producer.
//! The caller owns the project lock and has already approved the entire batch.
use super::*;
use ievolve_core::Publication;
use ievolve_supervisor::{ProposalChange, PublicationIntent};

/// A callback error after a replacement deliberately leaves the durable
/// intent open. Recovery checks disk, including the unacknowledged file.
pub(crate) fn apply_files<E>(
    workspace: &Workspace,
    changes: &[ProposalChange<'_>],
    mut ready: impl FnMut(usize) -> std::result::Result<bool, E>,
    mut recorded: impl FnMut(usize) -> std::result::Result<(), E>,
) -> std::result::Result<usize, E> {
    for (index, &(path, before, after)) in changes.iter().enumerate() {
        if !ready(index)? || workspace.replace(Path::new(path), before, after).is_err() {
            return Ok(index);
        }
        recorded(index)?;
    }
    Ok(changes.len())
}

pub(crate) fn inspect(project: &Path, plan: &PublicationIntent) -> Publication {
    let project = ievolve_tools::Project::open(project);
    plan.inspect(|name| project.as_ref().map_err(Clone::clone)?.current(name))
}

pub(crate) fn decode(project: &Path, id: &str, bytes: &[u8]) -> Result<Publication> {
    let plan: PublicationIntent = serde_json::from_slice(bytes).map_err(invalid)?;
    plan.validate(id)?;
    Ok(inspect(project, &plan))
}

impl Changes {
    pub(crate) fn publication(&self, changed: &[String]) -> Result<Publication> {
        let plan = self.session()?.pending_publication().cloned();
        let mut status = plan
            .as_ref()
            .map(|p| inspect(&self.project, p))
            .or(self.stopped.lock().map_err(unavailable)?.clone())
            .unwrap_or_default();
        let known: BTreeSet<_> = status
            .applied
            .iter()
            .chain(&status.pending)
            .chain(&status.conflicts)
            .cloned()
            .collect();
        status
            .applied
            .extend(changed.iter().filter(|p| !known.contains(*p)).cloned());
        Ok(status)
    }

    pub(super) fn apply_approved(&self, call: &ToolCall, changes: &[Replacement]) -> Result<usize> {
        if changes.is_empty() || self.gate.commands.control.pause_pending() {
            return Ok(0);
        }
        let files = self.files.lock().map_err(unavailable)?;
        let workspace = files.workspace()?;
        let replacements = changes
            .iter()
            .map(|c| (c.path.as_str(), c.before.as_deref(), c.after.as_slice()))
            .collect::<Vec<_>>();
        let batch = matches!(call.name.as_str(), "shell" | "delegate_edit");
        if batch {
            let plan = PublicationIntent::new(&call.call_id, &replacements, false)?;
            self.session()?.begin_publication(plan)?;
        }
        let paths = changes
            .iter()
            .filter(|c| c.before.as_deref() != Some(c.after.as_slice()))
            .map(|c| slashes(&c.path))
            .collect::<Vec<_>>();
        if let Some(tracker) = self.tracker.as_ref().filter(|_| !paths.is_empty()) {
            tracker
                .store(&self.project)?
                .hold_agent_files(&paths)
                .map_err(|_| error("project_store_unavailable"))?;
        }
        apply_files(
            &workspace,
            &replacements,
            |index| {
                if self.gate.commands.control.cancelled()
                    || self.gate.commands.control.pause_pending()
                    || Instant::now() >= self.deadline
                {
                    return Ok(false);
                }
                self.reads
                    .lock()
                    .map_err(unavailable)?
                    .0
                    .remove(&comparison_key(&changes[index].path));
                Ok(true)
            },
            |index| {
                let change = &changes[index];
                if change.before.as_deref() != Some(change.after.as_slice()) {
                    let mut state = self.modified.lock().map_err(unavailable)?;
                    state.0 += 1;
                    state.1.insert(change.path.clone());
                    self.written
                        .lock()
                        .map_err(unavailable)?
                        .insert(slashes(&change.path), Sha256::digest(&change.after).into());
                }
                if batch {
                    self.session()?.file_published(&call.call_id, index)?;
                }
                Ok(())
            },
        )
    }
}
