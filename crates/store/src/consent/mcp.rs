//! Per-project MCP grants and skill choices are bound to the canonical ID.
use super::{ConsentError, ConsentStore, checked_file, publish};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io::Read, path::Path};

#[derive(Debug, Default, PartialEq, Eq, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SkillMode {
    #[default]
    Auto,
    Manual,
    Off,
}

#[derive(Clone, Copy)]
enum Document {
    Mcp,
    Skills,
}
impl Document {
    fn file(self, id: &str) -> String {
        match self {
            Self::Mcp => format!("{id}.mcp"),
            Self::Skills => format!("{id}.skills"),
        }
    }
}
const LIMIT: u64 = 256 * 1024;

impl ConsentStore {
    pub fn skill_modes(&self, project: &Path) -> Result<BTreeMap<String, SkillMode>, ConsentError> {
        serde_json::from_slice(&self.document(project, Document::Skills)?)
            .map_err(|_| ConsentError::Invalid)
    }

    pub fn replace_skill_modes(
        &self,
        project: &Path,
        expected: &BTreeMap<String, SkillMode>,
        next: &BTreeMap<String, SkillMode>,
    ) -> Result<(), ConsentError> {
        let encode = |map: &BTreeMap<String, SkillMode>| {
            serde_json::to_vec(map).map_err(|_| ConsentError::Invalid)
        };
        self.replace_document(
            project,
            Document::Skills,
            &encode(expected)?,
            &encode(next)?,
        )
    }

    pub fn mcp_grants(&self, project: &Path) -> Result<Vec<u8>, ConsentError> {
        self.document(project, Document::Mcp)
    }
    fn document(&self, project: &Path, kind: Document) -> Result<Vec<u8>, ConsentError> {
        let (_, id) = self.location(project, false)?;
        let Some(file) = checked_file(&self.home.join(kind.file(&id)), false)? else {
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
        self.replace_document(project, Document::Mcp, expected, next)
    }
    fn replace_document(
        &self,
        project: &Path,
        kind: Document,
        expected: &[u8],
        next: &[u8],
    ) -> Result<(), ConsentError> {
        let (_, id) = self.location(project, true)?;
        let lock = checked_file(&self.home.join(format!("{id}.policy.lock")), true)?
            .ok_or(ConsentError::Access)?;
        lock.lock()?;
        if self.document(project, kind)? != expected {
            return Err(ConsentError::Invalid);
        }
        let file = self.home.join(kind.file(&id));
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
