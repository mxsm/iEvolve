use super::{ConsentError, ConsentStore, checked_file, publish};
use std::{io::Read, path::Path};

// A Linux installation path must never become an implicit Windows grant.
#[cfg(windows)]
const NAME: &str = "sandbox-tools.windows.json";
#[cfg(not(windows))]
const NAME: &str = "sandbox-tools.json";
const MAX_BYTES: u64 = 64 * 1024;

impl ConsentStore {
    /// Platform-specific folders the user lets sandboxed commands read. The list applies
    /// to every project. The project only locates and checks user storage.
    pub fn tools(&self, project: &Path) -> Result<Vec<String>, ConsentError> {
        self.location(project, false)?;
        let Some(file) = checked_file(&self.home.join(NAME), false)? else {
            return Ok(Vec::new());
        };
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(ConsentError::Invalid);
        }
        serde_json::from_slice(&bytes).map_err(|_| ConsentError::Invalid)
    }

    pub fn set_tools(&self, project: &Path, folders: &[String]) -> Result<(), ConsentError> {
        self.location(project, true)?;
        let file = self.home.join(NAME);
        checked_file(&file, false)?;
        let bytes = serde_json::to_vec(folders).map_err(|_| ConsentError::Invalid)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(ConsentError::Invalid);
        }
        publish(&file, &bytes)
    }
}

#[cfg(windows)]
#[test]
fn windows_ignores_and_preserves_legacy_tool_grants() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let home = temp.path().join("home");
    let project = temp.path().join("repo");
    std::fs::create_dir(&home)?;
    std::fs::create_dir(&project)?;
    let old = home.join("sandbox-tools.json");
    let previous = br#"["/opt/git","/mnt/c/Tools"]"#;
    std::fs::write(&old, previous)?;
    let store = ConsentStore::new(home);
    assert!(store.tools(&project)?.is_empty());
    let selected = vec![r"C:\Program Files\Git".to_owned()];
    store.set_tools(&project, &selected)?;
    assert_eq!(store.tools(&project)?, selected);
    store.set_tools(&project, &[])?;
    assert!(store.tools(&project)?.is_empty());
    assert_eq!(std::fs::read(old)?, previous);
    Ok(())
}

#[test]
fn tools_are_shared_by_projects_and_stay_outside_them() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let store = ConsentStore::new(temp.path().join("home"));
    let (first, second) = (temp.path().join("a"), temp.path().join("b"));
    for project in [&first, &second] {
        std::fs::create_dir(project)?;
        assert!(store.tools(project)?.is_empty());
    }
    let folders = vec!["/opt/node".to_owned(), "/opt/rust".to_owned()];
    store.set_tools(&first, &folders)?;
    assert_eq!(store.tools(&second)?, folders);
    assert!(!store.allowed(&first)?);
    assert_eq!(std::fs::read_dir(&first)?.count(), 0);
    store.set_tools(&second, &[])?;
    assert!(store.tools(&first)?.is_empty());
    std::fs::write(temp.path().join("home").join(NAME), "{}")?;
    assert!(store.tools(&first).is_err());
    // User storage inside the project would let the repository supply the list.
    let inside = ConsentStore::new(first.join("home"));
    std::fs::create_dir(first.join("home"))?;
    assert!(inside.tools(&first.join("home")).is_err());
    Ok(())
}
