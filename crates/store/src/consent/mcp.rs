//! MCP grants live outside the project and are bound to its canonical ID.
use super::{ConsentError, ConsentStore, checked_file, publish};
use std::{io::Read, path::Path};
const LIMIT: u64 = 256 * 1024;

impl ConsentStore {
    pub fn mcp_grants(&self, project: &Path) -> Result<Vec<u8>, ConsentError> {
        let (_, id) = self.location(project, false)?;
        let Some(file) = checked_file(&self.home.join(format!("{id}.mcp")), false)? else {
            return Ok(b"{}".to_vec());
        };
        let mut bytes = vec![];
        file.take(LIMIT + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > LIMIT {
            return Err(ConsentError::Invalid);
        }
        let (owner, content): (String, serde_json::Value) =
            serde_json::from_slice(&bytes).map_err(|_| ConsentError::Invalid)?;
        if owner != id {
            return Err(ConsentError::Invalid);
        }
        serde_json::to_vec(&content).map_err(|_| ConsentError::Invalid)
    }

    pub fn replace_mcp_grants(
        &self,
        project: &Path,
        expected: &[u8],
        next: &[u8],
    ) -> Result<(), ConsentError> {
        let (_, id) = self.location(project, true)?;
        let lock = checked_file(&self.home.join(format!("{id}.policy.lock")), true)?
            .ok_or(ConsentError::Access)?;
        lock.lock()?;
        if self.mcp_grants(project)? != expected {
            return Err(ConsentError::Invalid);
        }
        let file = self.home.join(format!("{id}.mcp"));
        checked_file(&file, false)?;
        let content: serde_json::Value =
            serde_json::from_slice(next).map_err(|_| ConsentError::Invalid)?;
        let bytes = serde_json::to_vec(&(id, content)).map_err(|_| ConsentError::Invalid)?;
        if bytes.len() as u64 > LIMIT {
            return Err(ConsentError::Invalid);
        }
        publish(&file, &bytes)
    }
}
