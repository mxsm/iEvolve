use crate::{AccessError, CloudAccess};
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum ToolsError {
    #[error(transparent)]
    Access(#[from] AccessError),
    #[error("The command sandbox is unavailable. Run ievolve sandbox check first.")]
    Sandbox,
    #[error("These folders cannot be used: {0}")]
    Refused(String),
}

impl CloudAccess {
    /// Platform-specific folders that sandboxed commands can read, such as a toolchain.
    pub fn sandbox_tools(&self, project: &Path) -> Result<Vec<String>, AccessError> {
        self.consent
            .tools(project)
            .map_err(|_| AccessError::Consent)
    }

    /// Only a trusted client may call this for an explicit user request.
    pub fn set_sandbox_tools(&self, project: &Path, folders: &[String]) -> Result<(), ToolsError> {
        if !folders.is_empty() {
            let refused =
                ievolve_sandbox::unusable_tools(folders).map_err(|_| ToolsError::Sandbox)?;
            if !refused.is_empty() {
                return Err(ToolsError::Refused(format!("{refused:?}")));
            }
        }
        self.consent
            .set_tools(project, folders)
            .map_err(|_| AccessError::Consent.into())
    }
}
