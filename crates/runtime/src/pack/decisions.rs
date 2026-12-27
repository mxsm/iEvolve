//! User-directed decisions stay outside the agent's tool set.
use super::Version;
use crate::CloudAccess;
pub use ievolve_store::packs::{DecisionRecord, Measurements, PackUse};
use std::path::Path;

#[derive(Clone, Debug, serde::Serialize)]
pub struct PackStatus {
    pub version: Version,
    pub selected: bool,
    pub current_model: String,
    pub evaluation_model: Option<String>,
}

#[cfg(test)]
mod tests;

const UNAVAILABLE: &str = "Cannot read the project's pack decisions.";
const NO_SELECTION: &str =
    "No eligible selected pack. Check the project, version and approval history.";

impl CloudAccess {
    pub fn pack_uses(&self, project: &Path, id: &str) -> Result<Vec<PackUse>, String> {
        self.decision_catalog(project)?
            .ok_or(UNAVAILABLE)?
            .pack_uses(id)
            .map_err(|_| UNAVAILABLE.into())
    }

    pub fn mark_pack_wrong(
        &self,
        project: &Path,
        id: &str,
        number: i64,
    ) -> Result<PackUse, String> {
        self.decision_catalog(project)?
            .ok_or(UNAVAILABLE)?
            .mark_pack_wrong(id, number)
            .map_err(|_| "Choose a trigger number for this pack in this project.".into())
    }

    pub(super) fn decision_catalog(
        &self,
        project: &Path,
    ) -> Result<Option<ievolve_store::Store>, String> {
        let Some(root) = self
            .consent
            .existing_state_root(project)
            .map_err(|_| UNAVAILABLE)?
        else {
            return Ok(None);
        };
        match std::fs::symlink_metadata(root.join("state.db")) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(UNAVAILABLE.into()),
            Ok(_) => ievolve_store::eval::runs::catalog(&root, &*self.credentials)
                .map(Some)
                .map_err(|_| UNAVAILABLE.into()),
        }
    }

    /// Read one consistent catalog snapshot. A saved canary may have lost
    /// its report since the approval, so state alone is not selection.
    pub fn pack_status(&self, project: &Path) -> Result<Vec<PackStatus>, String> {
        let Some(store) = self.decision_catalog(project)? else {
            return Ok(Vec::new());
        };
        let active = store.active_packs().map_err(|_| UNAVAILABLE)?;
        store
            .pack_versions()
            .map_err(|_| UNAVAILABLE)?
            .into_iter()
            .map(|version| {
                super::catalog::read(&store, &version)?;
                let details = self.inspect(&store, version)?;
                Ok(PackStatus {
                    selected: active.contains(&details.entry),
                    version: details.entry,
                    current_model: details.current_model,
                    evaluation_model: details.evaluation_model,
                })
            })
            .collect()
    }

    pub fn reject_pack_version(
        &self,
        project: &Path,
        id: &str,
        version: u32,
        reason: &str,
    ) -> Result<DecisionRecord, String> {
        let store = self.project_store(project).map_err(|_| UNAVAILABLE)?;
        let secret = self.memory_key(&store).map_err(|_| UNAVAILABLE)?;
        store.reject_pack_version(id, version, reason, &secret).map_err(|_| {
            "Choose an unapproved draft or practiced version and give a short reason without secrets.".into()
        })
    }

    pub fn disable_pack(&self, project: &Path, id: &str) -> Result<DecisionRecord, String> {
        let store = self.project_store(project).map_err(|_| UNAVAILABLE)?;
        store.disable_pack(id).map_err(|_| NO_SELECTION.into())
    }

    /// Change only the selection. The store verifies a prior user decision,
    /// the exact report and its live evidence before reusing that version.
    pub fn rollback_pack(&self, project: &Path, id: &str) -> Result<DecisionRecord, String> {
        let store = self.project_store(project).map_err(|_| UNAVAILABLE)?;
        store.rollback_pack(id).map_err(|_| NO_SELECTION.into())
    }

    pub fn pack_decisions(&self, project: &Path, id: &str) -> Result<Vec<DecisionRecord>, String> {
        self.decision_catalog(project)?
            .ok_or(UNAVAILABLE)?
            .pack_decisions(id)
            .map_err(|_| UNAVAILABLE.into())
    }
}
