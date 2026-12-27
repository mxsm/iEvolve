//! Local observations and model comparisons never dispatch an evaluation.
use super::{SavedPack, Version, catalog};
use crate::CloudAccess;
use ievolve_core::AgentEvent;
use ievolve_store::Store;
pub use ievolve_store::packs::PackNotice;
use std::path::Path;

const UNAVAILABLE: &str = "Cannot read this project's pack monitoring records.";

#[derive(Debug, serde::Serialize)]
pub struct Inspection<T> {
    #[serde(flatten)]
    pub entry: T,
    pub current_model: String,
    pub evaluation_model: Option<String>,
    pub model_mismatch: Option<bool>,
}

pub(crate) fn event(notice: PackNotice) -> AgentEvent {
    let recovery = match notice.reason.as_str() {
        "inactive" | "no_findings" => {
            "Review pack usage. Keep this version or disable it if no longer needed."
        }
        "evidence_removed" => {
            "Provide fresh evidence, evaluate a new version and approve it interactively."
        }
        _ => {
            "Review the failure or misfires, evaluate a replacement version and approve it interactively."
        }
    };
    AgentEvent::PackNotice {
        pack: notice.pack,
        version: notice.version,
        effect_claim: notice.effect_claim,
        reason: notice.reason,
        recovery: recovery.into(),
    }
}

impl CloudAccess {
    /// Advice remains visible until the project no longer meets the condition.
    pub fn pack_notices(&self, project: &Path) -> Result<Vec<PackNotice>, String> {
        let Some(store) = self.decision_catalog(project)? else {
            return Ok(Vec::new());
        };
        store.pack_notices().map_err(|_| UNAVAILABLE.into())
    }

    pub(super) fn inspect(
        &self,
        store: &Store,
        version: Version,
    ) -> Result<Inspection<Version>, String> {
        let current_model = self.selection.clone().unwrap_or_default().model;
        let evaluation_model = store
            .latest_evaluation_run(&version.id, version.version)
            .map_err(|_| UNAVAILABLE)?
            .map(|saved| {
                crate::eval::Report::from_saved(&version, &saved).map(|report| report.model)
            })
            .transpose()?;
        Ok(Inspection {
            entry: version,
            model_mismatch: evaluation_model
                .as_ref()
                .map(|evaluated| evaluated != &current_model),
            current_model,
            evaluation_model,
        })
    }

    pub fn inspect_packs(&self, project: &Path) -> Result<Vec<Inspection<Version>>, String> {
        let Some(store) = self.decision_catalog(project)? else {
            return Ok(Vec::new());
        };
        store
            .pack_versions()
            .map_err(|_| UNAVAILABLE)?
            .into_iter()
            .map(|version| {
                catalog::read(&store, &version)?;
                self.inspect(&store, version)
            })
            .collect()
    }

    pub fn inspect_pack(
        &self,
        project: &Path,
        id: &str,
        number: Option<u32>,
    ) -> Result<Inspection<SavedPack>, String> {
        let store = self.decision_catalog(project)?.ok_or(UNAVAILABLE)?;
        let version = catalog::find(&store, id, number)?;
        let source = catalog::read(&store, &version)?;
        let details = self.inspect(&store, version)?;
        Ok(Inspection {
            entry: SavedPack {
                version: details.entry,
                source,
            },
            current_model: details.current_model,
            evaluation_model: details.evaluation_model,
            model_mismatch: details.model_mismatch,
        })
    }
}
