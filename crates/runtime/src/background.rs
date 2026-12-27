use crate::CloudAccess;
pub use ievolve_evolve::{Control, Queue, Status};
use std::path::Path;

impl CloudAccess {
    pub(crate) fn foreground(
        &self,
        project: &Path,
    ) -> std::io::Result<ievolve_store::background::Foreground> {
        self.consent
            .settings(project)
            .map_err(std::io::Error::other)?;
        self.consent.foreground().map_err(std::io::Error::other)
    }

    pub fn background(&self, project: &Path) -> Result<Queue<'_>, ievolve_store::StoreError> {
        Queue::open(&self.consent, &*self.credentials, project)
    }
}
