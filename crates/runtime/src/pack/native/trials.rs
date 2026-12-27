use super::{CloudAccess, PackPin, Path, Pinned, Result, invalid, same_approval};
use ievolve_core::PackEvent;

struct Trial {
    pin: PackPin,
    approval: String,
    applied: bool,
}

pub(crate) struct TrialUses(Vec<Trial>);

impl TrialUses {
    pub(crate) fn new(pins: &[Pinned]) -> Self {
        Self(
            pins.iter()
                .filter_map(|p| {
                    let approval = p.approval.as_ref().filter(|a| a.canary)?;
                    Some(Trial {
                        approval: approval.id.clone(),
                        pin: p.pin.clone(),
                        applied: false,
                    })
                })
                .collect(),
        )
    }

    /// Observe only decisions emitted by the host, never worker transcripts.
    pub(crate) fn observe(&mut self, event: &PackEvent) {
        if event.action == "match"
            && event.result == "apply"
            && let Some(trial) = self.0.iter_mut().find(|t| {
                t.pin.id == event.id
                    && t.pin.version == event.version
                    && t.pin.content_sha == event.content_sha
            })
        {
            trial.applied = true;
        }
    }

    pub(crate) fn record(self, access: &CloudAccess, project: &Path, task: &str) -> Result<()> {
        if !self.0.iter().any(|t| t.applied) {
            return Ok(());
        }
        // Recheck the approval and write under the same exclusive catalog lock.
        // A new decision for identical bytes starts an independent trial.
        let store = access.project_store(project)?;
        for trial in self.0.into_iter().filter(|t| t.applied) {
            let pin = trial.pin;
            if same_approval(&store, &pin, &trial.approval)? {
                store
                    .record_pack_trial(&pin.id, pin.version, &pin.content_sha, task)
                    .map_err(invalid)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
