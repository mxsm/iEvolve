use crate::{AccessError, CloudAccess};
use ievolve_store::consent::ToolRecord;
use std::{ops::Deref, path::Path};

#[cfg(all(test, windows))]
mod tests;

// Windows can supply TEMP as an 8.3 alias. Only expand the test fixture's
// parent. The production policy must still see the exact path under review.
#[cfg(test)]
pub(crate) fn tool_fixture() -> std::io::Result<tempfile::TempDir> {
    let parent = std::env::temp_dir();
    #[cfg(windows)]
    let parent = {
        let full = parent.canonicalize()?;
        let name = full.to_str().ok_or(std::io::ErrorKind::InvalidInput)?;
        let normal = Path::new(name.strip_prefix(r"\\?\").unwrap_or(name));
        if !normal.is_absolute() {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        normal.to_owned()
    };
    tempfile::tempdir_in(parent)
}

#[derive(Debug, thiserror::Error)]
pub enum ToolsError {
    #[error(transparent)]
    Access(#[from] AccessError),
    #[error("Could not check local tool folders.")]
    Unavailable,
    #[error("These folders cannot be used: {0}")]
    Refused(String),
}

/// Keep the approved directories stable across review and execution. Only
/// the durable identity, never an open handle, is part of check evidence.
#[derive(serde::Serialize)]
#[serde(transparent)]
pub struct ToolGrant {
    pub(crate) record: ToolRecord,
    #[cfg(windows)]
    #[serde(skip)]
    _pins: ievolve_commands::ToolPins,
}

impl Default for ToolGrant {
    fn default() -> Self {
        Self {
            record: ToolRecord::Paths(Vec::new()),
            #[cfg(windows)]
            _pins: Default::default(),
        }
    }
}

impl Deref for ToolGrant {
    type Target = [String];

    fn deref(&self) -> &Self::Target {
        self.record.folders()
    }
}

impl ToolGrant {
    #[cfg(windows)]
    const BACKEND: &str = "windows-local/v1";

    #[cfg(windows)]
    fn bind(folders: &[String]) -> Result<Self, AccessError> {
        if folders.is_empty() {
            return Ok(Self::default());
        }
        let pins =
            ievolve_commands::ToolPins::open(folders).map_err(|_| AccessError::ToolsChanged)?;
        Ok(Self {
            record: ToolRecord::Bound {
                backend: Self::BACKEND.into(),
                architecture: std::env::consts::ARCH.into(),
                folders: folders.to_vec(),
                identities: pins.identities().to_vec(),
            },
            _pins: pins,
        })
    }

    /// Capture the exact selection before asking the user to approve it.
    pub fn prepare(folders: &[String]) -> Result<Self, ToolsError> {
        if !folders.is_empty() {
            let refused =
                ievolve_commands::unusable_tools(folders).map_err(|_| ToolsError::Unavailable)?;
            if !refused.is_empty() {
                return Err(ToolsError::Refused(format!("{refused:?}")));
            }
        }
        #[cfg(windows)]
        {
            Ok(Self::bind(folders)?)
        }
        #[cfg(not(windows))]
        {
            Ok(Self {
                record: ToolRecord::Paths(folders.to_vec()),
            })
        }
    }

    pub(crate) fn load(
        store: &ievolve_store::consent::ConsentStore,
        project: &Path,
    ) -> Result<Self, AccessError> {
        let record = store
            .tool_record(project)
            .map_err(|_| AccessError::Consent)?;
        Self::restore(record)
    }

    pub(crate) fn restore(record: ToolRecord) -> Result<Self, AccessError> {
        #[cfg(windows)]
        {
            // A legacy Windows path list is never an approval. Do not even
            // open its paths before the user reselects the directories.
            let folders = match &record {
                ToolRecord::Paths(paths) if paths.is_empty() => return Ok(Self::default()),
                ToolRecord::Bound {
                    backend,
                    architecture,
                    folders,
                    identities,
                } if backend == Self::BACKEND
                    && architecture == std::env::consts::ARCH
                    && !folders.is_empty()
                    && folders.len() == identities.len() =>
                {
                    folders
                }
                _ => return Err(AccessError::ToolsChanged),
            };
            let actual = Self::bind(folders)?;
            if actual.record != record {
                return Err(AccessError::ToolsChanged);
            }
            Ok(actual)
        }
        #[cfg(not(windows))]
        {
            Ok(Self { record })
        }
    }
}

impl CloudAccess {
    /// Display only the active folders. Execution must keep the grant alive.
    pub fn tool_folders(&self, project: &Path) -> Result<Vec<String>, AccessError> {
        Ok(self.command_tools(project)?.to_vec())
    }

    pub(crate) fn command_tools(&self, project: &Path) -> Result<ToolGrant, AccessError> {
        ToolGrant::load(&self.consent, project)
    }

    /// Only a trusted client may call this for an explicit user request.
    pub fn approve_tool_folders(
        &self,
        project: &Path,
        grant: &ToolGrant,
    ) -> Result<(), ToolsError> {
        self.consent
            .set_tool_record(project, &grant.record)
            .map_err(|_| AccessError::Consent.into())
    }

    pub fn set_tool_folders(&self, project: &Path, folders: &[String]) -> Result<(), ToolsError> {
        self.approve_tool_folders(project, &ToolGrant::prepare(folders)?)
    }
}
