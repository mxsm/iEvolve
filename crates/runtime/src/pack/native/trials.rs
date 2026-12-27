use super::{CloudAccess, Metrics, PackPin, Path, Pinned, Result, invalid};
use ievolve_core::PackEvent;
use ievolve_store::packs::Measurements;

struct Trial {
    pin: PackPin,
    approval: String,
    canary: bool,
    measured: Measurements,
}

pub(crate) struct TrialUses(Vec<Trial>);

impl TrialUses {
    pub(crate) fn new(pins: &[Pinned]) -> Self {
        Self(
            pins.iter()
                .filter_map(|p| {
                    let approval = p.approval.as_ref()?;
                    Some(Trial {
                        approval: approval.id.clone(),
                        pin: p.pin.clone(),
                        canary: approval.canary,
                        measured: Measurements::default(),
                    })
                })
                .collect(),
        )
    }

    /// Observe only decisions emitted by the host, never worker transcripts.
    pub(crate) fn observe(&mut self, event: &PackEvent) {
        let Some(trial) = self.0.iter_mut().find(|t| {
            t.pin.id == event.id
                && t.pin.version == event.version
                && t.pin.content_sha == event.content_sha
        }) else {
            return;
        };
        let m = &mut trial.measured;
        match (event.action.as_str(), event.result.as_str()) {
            ("match", "apply") => m.triggered = true,
            ("match", "skip") => m.skips = m.skips.saturating_add(1),
            (action, "failed") if m.triggered && action.starts_with("run_check ") => {
                m.findings = m.findings.saturating_add(1);
            }
            _ => {}
        }
    }

    #[cfg(test)]
    pub(crate) fn record(self, access: &CloudAccess, project: &Path, task: &str) -> Result<()> {
        self.record_with(access, project, task, &Metrics::default(), None)
    }

    pub(crate) fn record_with(
        self,
        access: &CloudAccess,
        project: &Path,
        task: &str,
        metrics: &Metrics,
        changed: Option<&[String]>,
    ) -> Result<()> {
        let mut records = self
            .0
            .into_iter()
            .filter(|t| t.measured.triggered || t.measured.skips > 0)
            .peekable();
        if records.peek().is_none() {
            return Ok(());
        }
        // Recheck the approval and write under the same exclusive catalog lock.
        // A new decision for identical bytes starts an independent trial.
        let store = access.project_store(project)?;
        for trial in records {
            let pin = trial.pin;
            let Some((version, approval)) = store
                .pinned_approval(&pin.id, pin.version, &pin.content_sha)
                .map_err(invalid)?
            else {
                continue;
            };
            if approval != trial.approval {
                continue;
            }
            let mut measured = trial.measured;
            metrics.finish(&pin.id, changed, &mut measured);
            if trial.canary && measured.triggered {
                store
                    .record_pack_trial(&pin.id, pin.version, &pin.content_sha, task)
                    .map_err(invalid)?;
            }
            store
                .record_pack_use(&version, &approval, task, &measured)
                .map_err(invalid)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
