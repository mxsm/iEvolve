use super::{ConsentError, ConsentStore, checked_file, publish};
use std::{io::Read, path::Path};

// A Linux installation path must never become an implicit Windows grant.
#[cfg(windows)]
const NAME: &str = "command-tools.windows.json";
#[cfg(not(windows))]
const NAME: &str = "command-tools.json";
const MAX_BYTES: u64 = 64 * 1024;

/// Linux keeps the original path list. On Windows a nonempty bare list
/// can be displayed for migration but cannot authorize a directory.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum ToolRecord {
    #[cfg(windows)]
    Bound {
        backend: String,
        architecture: String,
        folders: Vec<String>,
        identities: Vec<String>,
    },
    Paths(Vec<String>),
}

impl ToolRecord {
    pub fn folders(&self) -> &[String] {
        match self {
            Self::Paths(paths) => paths,
            #[cfg(windows)]
            Self::Bound { folders, .. } => folders,
        }
    }
}

impl ConsentStore {
    /// Platform-specific folders the user lets local commands read. The list applies
    /// to every project. The project only locates and checks user storage.
    pub fn tool_record(&self, project: &Path) -> Result<ToolRecord, ConsentError> {
        self.location(project, false)?;
        let Some(file) = checked_file(&self.home.join(NAME), false)? else {
            return Ok(ToolRecord::Paths(Vec::new()));
        };
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(ConsentError::Invalid);
        }
        serde_json::from_slice(&bytes).map_err(|_| ConsentError::Invalid)
    }

    pub fn set_tool_record(&self, project: &Path, record: &ToolRecord) -> Result<(), ConsentError> {
        self.location(project, true)?;
        let file = self.home.join(NAME);
        checked_file(&file, false)?;
        let bytes = serde_json::to_vec(record).map_err(|_| ConsentError::Invalid)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(ConsentError::Invalid);
        }
        publish(&file, &bytes)
    }
}

#[test]
fn local_execution_ignores_and_preserves_legacy_tool_grants()
-> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let home = temp.path().join("home");
    let project = temp.path().join("repo");
    std::fs::create_dir(&home)?;
    std::fs::create_dir(&project)?;
    let old = home.join("sandbox-tools.json");
    let windows = home.join("sandbox-tools.windows.json");
    let previous = br#"["/opt/git","/mnt/c/Tools"]"#;
    std::fs::write(&old, previous)?;
    std::fs::write(&windows, previous)?;
    let store = ConsentStore::new(home);
    assert!(store.tool_record(&project)?.folders().is_empty());
    #[cfg(not(windows))]
    let selected = ToolRecord::Paths(vec!["/opt/tools".into()]);
    #[cfg(windows)]
    let selected = ToolRecord::Bound {
        backend: "windows-local/v1".into(),
        architecture: "x86_64".into(),
        folders: vec![r"C:\Program Files\Git".to_owned()],
        identities: vec!["volume-index".into()],
    };
    store.set_tool_record(&project, &selected)?;
    assert_eq!(store.tool_record(&project)?, selected);
    store.set_tool_record(&project, &ToolRecord::Paths(vec![]))?;
    assert!(store.tool_record(&project)?.folders().is_empty());
    assert_eq!(std::fs::read(old)?, previous);
    assert_eq!(std::fs::read(windows)?, previous);
    Ok(())
}

#[test]
fn tools_are_shared_by_projects_and_stay_outside_them() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let store = ConsentStore::new(temp.path().join("home"));
    let (first, second) = (temp.path().join("a"), temp.path().join("b"));
    for project in [&first, &second] {
        std::fs::create_dir(project)?;
        assert!(store.tool_record(project)?.folders().is_empty());
    }
    let folders = ToolRecord::Paths(vec!["/opt/node".to_owned(), "/opt/rust".to_owned()]);
    store.set_tool_record(&first, &folders)?;
    assert_eq!(store.tool_record(&second)?, folders);
    assert!(!store.allowed(&first)?);
    assert_eq!(std::fs::read_dir(&first)?.count(), 0);
    store.set_tool_record(&second, &ToolRecord::Paths(vec![]))?;
    assert!(store.tool_record(&first)?.folders().is_empty());
    std::fs::write(temp.path().join("home").join(NAME), "{}")?;
    assert!(store.tool_record(&first).is_err());
    // User storage inside the project would let the repository supply the list.
    let inside = ConsentStore::new(first.join("home"));
    std::fs::create_dir(first.join("home"))?;
    assert!(inside.tool_record(&first.join("home")).is_err());
    Ok(())
}
