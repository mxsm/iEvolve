//! Offline project-local inspection. Only the selected directory is imported.
use crate::CloudAccess;
pub use ievolve_store::packs::Version;
use ievolve_store::{Store, StoreError, packs::Draft};
pub use ievolve_tools::pack::Source;
use std::path::Path;

#[derive(Debug, serde::Serialize)]
pub struct SavedPack {
    #[serde(flatten)]
    pub version: Version,
    #[serde(rename = "contents")]
    pub source: Source,
}

const UNAVAILABLE: &str = "Cannot open the project's pack catalog.";
const DAMAGED: &str = "Cannot verify the saved pack. Check the project store.";

pub(super) fn read(store: &Store, version: &Version) -> Result<Source, String> {
    let bytes = store
        .pack_content(&version.id, version.version)
        .map_err(|_| DAMAGED)?;
    let source = serde_json::from_slice(&bytes).map_err(|_| DAMAGED)?;
    let pack = super::parse(&source).map_err(|_| DAMAGED)?;
    if pack.id() != version.id || pack.version() != version.version || pack.title() != version.title
    {
        return Err(DAMAGED.into());
    }
    Ok(source)
}

pub(super) fn find(store: &Store, id: &str, version: Option<u32>) -> Result<Version, String> {
    store
        .pack_versions()
        .map_err(|_| UNAVAILABLE)?
        .into_iter()
        .find(|v| v.id == id && version.is_none_or(|n| n == v.version))
        .ok_or_else(|| "No such pack version in this project.".into())
}

impl CloudAccess {
    pub fn add_pack(&self, project: &Path, folder: &Path) -> Result<Version, String> {
        // Keep the checked bytes. Reopening a path would allow a replacement
        // between the static check and publication.
        let (source, pack) = super::read_pack(folder)?;
        if pack.id().strip_prefix("regression-").is_some_and(|suffix| {
            suffix.len() == 32
                && suffix
                    .bytes()
                    .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
        }) {
            return Err("This ID is reserved for packs from reviews.".into());
        }
        let bytes = serde_json::to_vec(&source).map_err(|_| DAMAGED)?;
        let store = self.project_store(project).map_err(|_| UNAVAILABLE)?;
        store.save_pack(Draft {
            id: pack.id(),
            title: pack.title(),
            version: pack.version(),
            bytes: &bytes,
            offer_id: None,
        }).map_err(|error| match error {
            StoreError::InvalidPack => "Cannot reuse this pack version. Increase the version in policy.toml for changes.",
            _ => "Cannot save or verify this pack in the project store.",
        }.into())
    }

    pub fn pack_versions(&self, project: &Path) -> Result<Vec<Version>, String> {
        let store = self.project_store(project).map_err(|_| UNAVAILABLE)?;
        let versions = store.pack_versions().map_err(|_| UNAVAILABLE)?;
        for version in &versions {
            read(&store, version)?;
        }
        Ok(versions)
    }

    pub fn show_pack(
        &self,
        project: &Path,
        id: &str,
        version: Option<u32>,
    ) -> Result<SavedPack, String> {
        let store = self.project_store(project).map_err(|_| UNAVAILABLE)?;
        let version = find(&store, id, version)?;
        let source = read(&store, &version)?;
        Ok(SavedPack { version, source })
    }
}
