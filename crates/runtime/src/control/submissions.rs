use super::error;
use crate::{CloudAccess, Submission};
use ievolve_core::RunError;
use ievolve_store::Store;
use std::path::{Path, PathBuf};

impl CloudAccess {
    fn owned_session(&self, project: &Path, id: &str) -> Result<PathBuf, RunError> {
        let root = self
            .consent
            .state_root(project, false)
            .map_err(|_| error("session_missing"))?;
        let owner = self.lease.as_ref().ok_or_else(|| error("session_busy"))?;
        if id.len() != 32 || owner.path != root.join(format!("{id}.controller")) {
            return Err(error("session_busy"));
        }
        Ok(root)
    }

    /// Only the current controller can consume the original (unmasked) queue.
    pub fn pending(&self, project: &Path, id: &str) -> Result<Vec<Submission>, RunError> {
        let root = self.owned_session(project, id)?;
        Store::queued_submissions(&root, &*self.credentials, id)
            .map_err(|_| error("queue_unavailable"))
    }

    pub fn replace_pending(
        &self,
        project: &Path,
        id: &str,
        entries: &[Submission],
    ) -> Result<(), RunError> {
        let root = self.owned_session(project, id)?;
        Store::save_pending(&root, &*self.credentials, id, entries)
            .map_err(|_| error("queue_unavailable"))
    }
}
