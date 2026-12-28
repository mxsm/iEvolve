//! Recent project paths are local navigation data. They confer no grants.
use super::{
    ConsentError, ConsentStore, MAX_SETTINGS, checked_file, create_directory, is_link, project_id,
    publish,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Read},
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

const RECORDS: &str = "recent-projects.json";
const LOCK: &str = "recent-projects.lock";
const MAX_PROJECTS: usize = 64;
const WRITE_WAIT: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecentProject {
    pub id: String,
    pub path: PathBuf,
}

// Reject network and device prefixes before even asking the OS for metadata.
fn local(path: &Path) -> bool {
    if !path.is_absolute()
        || path.components().any(|part| part == Component::ParentDir)
        || path
            .to_str()
            .is_none_or(|s| s.starts_with("//") || s.chars().any(char::is_control))
    {
        return false;
    }
    #[cfg(windows)]
    {
        use std::path::Prefix;
        matches!(path.components().next(), Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
    }
    #[cfg(not(windows))]
    true
}

// Validate each parent before descending, including on a read with no profile yet.
pub(super) fn directory(path: &Path, create: bool) -> Result<bool, ConsentError> {
    if !local(path) {
        return Err(ConsentError::UnsafePath);
    }
    let plain = path.components().collect::<PathBuf>();
    for dir in plain.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let metadata = match fs::symlink_metadata(dir) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if !create {
                    return Ok(false);
                }
                create_directory(dir)?;
                fs::symlink_metadata(dir)?
            }
            result => result?,
        };
        if !metadata.is_dir() || is_link(&metadata) {
            return Err(ConsentError::UnsafePath);
        }
    }
    Ok(true)
}

impl RecentProject {
    /// Recheck just before opening. A recorded directory may disappear or be
    /// replaced by a link while the desktop is closed.
    pub fn available(&self) -> bool {
        project_id(&self.path) == self.id
            && matches!(directory(&self.path, false), Ok(true))
            && self
                .path
                .canonicalize()
                .is_ok_and(|p| p.as_os_str() == self.path.as_os_str())
    }
}

impl ConsentStore {
    /// Resolve the same project that the user opened. A directory may have
    /// changed between checking its ancestors and resolving the state root.
    pub fn recent_state_root(
        &self,
        entry: &RecentProject,
    ) -> Result<Option<PathBuf>, ConsentError> {
        if !entry.available() {
            return Err(ConsentError::UnsafePath);
        }
        self.matching_root(&entry.path, &entry.id)
    }

    fn matching_root(&self, path: &Path, expected: &str) -> Result<Option<PathBuf>, ConsentError> {
        let (_, id) = self.location(path, false)?;
        if id != expected {
            return Err(ConsentError::UnsafePath);
        }
        self.project_root(id, false)
    }

    pub fn remember_project(&self, project: &Path) -> Result<String, ConsentError> {
        if !local(&self.home) || !directory(project, false)? {
            return Err(ConsentError::UnsafePath);
        }
        let path = project.canonicalize()?;
        if !local(&path) {
            return Err(ConsentError::UnsafePath);
        }
        // Reject overlapping project/config paths before creating any files.
        let (_, id) = self.location(&path, false)?;
        self.update_recent(&id, Some(path))?;
        Ok(id)
    }

    /// Newest first. Keep unavailable projects removable without opening them.
    pub fn recent_projects(&self) -> Result<Vec<RecentProject>, ConsentError> {
        if !directory(&self.home, false)? {
            return Ok(Vec::new());
        }
        let file = self.home.join(RECORDS);
        let opened = checked_file(&file, false).or_else(|error| {
            // On Unix an atomic replacement can unlink the open descriptor
            // just before the link count check. Revalidate the new file.
            if !directory(&self.home, false)? {
                return Err(error);
            }
            checked_file(&file, false)
        })?;
        let Some(input) = opened else {
            return Ok(Vec::new());
        };
        let mut bytes = Vec::new();
        input.take(MAX_SETTINGS + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_SETTINGS {
            return Err(ConsentError::Invalid);
        }
        let projects: Vec<RecentProject> =
            serde_json::from_slice(&bytes).map_err(|_| ConsentError::Invalid)?;
        let home = self.home.canonicalize()?;
        let mut ids = BTreeSet::new();
        if projects.len() > MAX_PROJECTS
            || projects.iter().any(|project| {
                let path = &project.path;
                !local(path)
                    || home.starts_with(path)
                    || path.starts_with(&home)
                    || path.components().collect::<PathBuf>().as_os_str() != path.as_os_str()
                    || project_id(path) != project.id
                    || !ids.insert(&project.id)
            })
        {
            return Err(ConsentError::Invalid);
        }
        Ok(projects)
    }

    /// Forget only this path. Consent, sessions and other project data remain.
    pub fn forget_project(&self, id: &str) -> Result<bool, ConsentError> {
        self.update_recent(id, None)
    }

    fn update_recent(&self, id: &str, path: Option<PathBuf>) -> Result<bool, ConsentError> {
        if !directory(&self.home, path.is_some())? {
            return Ok(false);
        }
        let file = self.home.join(RECORDS);
        if path.is_none() && checked_file(&file, false)?.is_none() {
            return Ok(false);
        }
        // The catalog itself is atomically replaced, so lock a stable companion.
        let lock = checked_file(&self.home.join(LOCK), true)?.ok_or(ConsentError::Access)?;
        let start = Instant::now();
        loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(fs::TryLockError::WouldBlock) if start.elapsed() < WRITE_WAIT => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => return Err(ConsentError::Access),
            }
        }
        let mut projects = self.recent_projects()?;
        let previous = projects.len();
        projects.retain(|project| project.id != id);
        if let Some(path) = path {
            let entry = RecentProject {
                id: id.into(),
                path,
            };
            if !entry.available() {
                return Err(ConsentError::UnsafePath);
            }
            projects.insert(0, entry);
            projects.truncate(MAX_PROJECTS);
        } else if projects.len() == previous {
            return Ok(false);
        }
        let bytes = serde_json::to_vec(&projects).map_err(|_| ConsentError::Invalid)?;
        if bytes.len() as u64 > MAX_SETTINGS {
            return Err(ConsentError::Invalid);
        }
        publish(&file, &bytes)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    type Test = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn a_resolved_directory_must_match_the_id_checked_before_opening() -> Test {
        let dir = tempfile::tempdir()?;
        let first = dir.path().join("one/shop");
        let second = dir.path().join("two/shop");
        fs::create_dir_all(&first)?;
        fs::create_dir_all(&second)?;
        let store = ConsentStore::new(dir.path().join("settings"));
        let id = store.remember_project(&first)?;
        let other = store.state_root(&second, true)?;
        assert!(store.matching_root(&first, &id)?.is_none());
        assert!(matches!(
            store.matching_root(&second, &id),
            Err(ConsentError::UnsafePath)
        ));
        assert_eq!(store.existing_state_root(&second)?, Some(other));
        Ok(())
    }

    #[test]
    fn recent_projects_reopen_in_most_recent_order_under_the_consent_id() -> Test {
        let dir = tempfile::tempdir()?;
        let home = dir.path().join("settings");
        let first = dir.path().join("one/shop");
        let second = dir.path().join("two/shop");
        fs::create_dir_all(&first)?;
        fs::create_dir_all(&second)?;
        let store = ConsentStore::new(home.clone());
        let (_, id) = store.location(&first, false)?;
        assert!(store.recent_projects()?.is_empty());
        assert!(!store.forget_project(&id)?);
        assert!(!home.exists());
        assert_eq!(store.remember_project(&first)?, id);
        let next = store.remember_project(&second)?;
        assert_ne!(next, id);
        assert_eq!(store.recent_projects()?[0].id, next);
        assert_eq!(store.remember_project(&first.join("."))?, id);
        let reopened = ConsentStore::new(home);
        assert!(
            reopened
                .recent_projects()?
                .iter()
                .all(RecentProject::available)
        );
        assert_eq!(
            reopened.recent_projects()?,
            vec![
                RecentProject {
                    id,
                    path: first.canonicalize()?
                },
                RecentProject {
                    id: next,
                    path: second.canonicalize()?
                }
            ]
        );
        assert!(!reopened.allowed(&first)?);
        assert!(reopened.existing_state_root(&first)?.is_none());
        Ok(())
    }

    #[test]
    fn forgetting_a_missing_project_does_not_erase_grants_or_session_state() -> Test {
        let dir = tempfile::tempdir()?;
        let project = dir.path().join("shop");
        fs::create_dir(&project)?;
        let store = ConsentStore::new(dir.path().join("settings"));
        let other = ConsentStore::new(dir.path().join("other"));
        store.set(&project, true)?;
        let root = store.state_root(&project, true)?;
        let marker = root.join("marker");
        fs::write(&marker, b"retained")?;
        let id = store.remember_project(&project)?;
        assert!(other.recent_projects()?.is_empty());
        assert!(!other.forget_project(&id)?);
        fs::remove_dir(&project)?;
        let missing = store.recent_projects()?;
        assert_eq!(missing[0].id, id);
        assert!(!missing[0].available());
        assert!(store.forget_project(&id)?);
        assert!(!store.forget_project(&id)?);
        assert!(store.recent_projects()?.is_empty());
        assert_eq!(fs::read(&marker)?, b"retained");
        fs::create_dir(&project)?;
        assert!(store.allowed(&project)?);
        assert!(!other.allowed(&project)?);
        Ok(())
    }

    #[test]
    fn malformed_or_linked_catalogs_are_never_read_or_replaced() -> Test {
        let dir = tempfile::tempdir()?;
        let project = dir.path().join("shop");
        let home = dir.path().join("settings");
        fs::create_dir(&project)?;
        fs::create_dir(&home)?;
        let store = ConsentStore::new(home.clone());
        let file = home.join(RECORDS);
        let (_, id) = store.location(&project, false)?;
        fs::write(&file, b"not a catalog")?;
        assert!(store.recent_projects().is_err());
        assert!(store.remember_project(&project).is_err());
        assert!(store.forget_project(&id).is_err());
        assert_eq!(fs::read(&file)?, b"not a catalog");
        fs::remove_file(&file)?;
        let target = dir.path().join("untouched");
        fs::write(&target, b"[]")?;
        fs::hard_link(&target, &file)?;
        assert!(store.recent_projects().is_err());
        assert!(store.remember_project(&project).is_err());
        fs::remove_file(&file)?;
        let lock = home.join(LOCK);
        if lock.try_exists()? {
            fs::remove_file(&lock)?;
        }
        fs::hard_link(&target, &lock)?;
        assert!(store.remember_project(&project).is_err());
        assert!(!file.exists());
        assert_eq!(fs::read(target)?, b"[]");
        Ok(())
    }

    #[test]
    fn recent_projects_reject_configuration_inside_a_project_and_linked_ancestors() -> Test {
        let dir = tempfile::tempdir()?;
        let project = dir.path().join("shop");
        fs::create_dir(&project)?;
        let nested = ConsentStore::new(project.join("private/settings"));
        assert!(nested.remember_project(&project).is_err());
        assert!(!project.join("private").exists());
        let alias = dir.path().join("redirect");
        fs::create_dir(&alias)?;
        let trusted = ConsentStore::new(dir.path().join("trusted"));
        let id = trusted.remember_project(&alias)?;
        let original = trusted.recent_projects()?;
        fs::remove_dir(&alias)?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(&project, &alias)?;
        #[cfg(windows)]
        {
            let output = std::process::Command::new("cmd.exe")
                .args(["/d", "/c", "mklink", "/J", "redirect", "shop"])
                .current_dir(dir.path())
                .output()?;
            assert!(output.status.success());
        }
        assert!(!original[0].available());
        assert!(!trusted.recent_projects()?[0].available());
        assert!(trusted.remember_project(&alias).is_err());
        assert!(trusted.forget_project(&id)?);
        let redirected = ConsentStore::new(alias.join("private"));
        assert!(redirected.recent_projects().is_err());
        let other = dir.path().join("other");
        fs::create_dir(&other)?;
        assert!(redirected.remember_project(&other).is_err());
        assert!(!project.join("private").exists());
        Ok(())
    }

    #[test]
    fn recent_projects_never_probe_unc_names_or_accept_forged_catalogs() -> Test {
        for name in [
            r"\\server\share",
            r"\\?\UNC\server\share",
            "//server/share",
            "relative",
        ] {
            assert!(!local(Path::new(name)));
        }
        let dir = tempfile::tempdir()?;
        let home = dir.path().join("settings");
        let project = dir.path().join("shop");
        fs::create_dir(&home)?;
        fs::create_dir(&project)?;
        let store = ConsentStore::new(home.clone());
        let file = home.join(RECORDS);
        let entry = |path: PathBuf| RecentProject {
            id: project_id(&path),
            path,
        };
        let valid = entry(project.canonicalize()?);
        for rows in [
            vec![entry(home.canonicalize()?)],
            vec![entry(dir.path().canonicalize()?)],
            vec![entry(PathBuf::from("relative"))],
            vec![RecentProject {
                id: "wrong".into(),
                path: valid.path.clone(),
            }],
            vec![valid.clone(), valid],
        ] {
            fs::write(&file, serde_json::to_vec(&rows)?)?;
            assert!(store.recent_projects().is_err());
        }
        fs::write(&file, vec![b' '; MAX_SETTINGS as usize + 1])?;
        assert!(store.recent_projects().is_err());
        Ok(())
    }

    #[test]
    fn concurrent_writers_keep_each_others_recent_projects() -> Test {
        let dir = tempfile::tempdir()?;
        let store = ConsentStore::new(dir.path().join("settings"));
        let mut handles = Vec::new();
        for i in 0..6 {
            let project = dir.path().join(format!("project-{i}"));
            fs::create_dir(&project)?;
            let writer = store.clone();
            handles.push(std::thread::spawn(move || {
                writer.remember_project(&project)
            }));
        }
        let mut expected = BTreeSet::new();
        for handle in handles {
            expected.insert(handle.join().map_err(|_| "writer panicked")??);
        }
        let ids: BTreeSet<_> = store.recent_projects()?.into_iter().map(|p| p.id).collect();
        assert_eq!(ids, expected);
        Ok(())
    }

    #[test]
    fn a_full_private_catalog_replaces_the_old_file_and_drops_only_the_oldest_path() -> Test {
        let dir = tempfile::tempdir()?;
        let base = dir.path().canonicalize()?;
        let home = base.join("settings");
        let store = ConsentStore::new(home.clone());
        let project = base.join("shop");
        fs::create_dir(&project)?;
        create_directory(&home)?;
        let file = home.join(RECORDS);
        let entries: Vec<_> = (0..MAX_PROJECTS)
            .map(|n| {
                let path = base.join(format!("old-{n}"));
                RecentProject {
                    id: project_id(&path),
                    path,
                }
            })
            .collect();
        publish(&file, &serde_json::to_vec(&entries)?)?;
        let original = checked_file(&file, false)?.ok_or("missing catalog")?;
        let id = store.remember_project(&project)?;
        let current = store.recent_projects()?;
        assert_eq!(current[0].id, id);
        assert_eq!(current[1..], entries[..MAX_PROJECTS - 1]);
        assert_eq!(
            serde_json::from_reader::<_, Vec<RecentProject>>(original)?,
            entries
        );
        #[cfg(unix)]
        for path in [file, home.join(LOCK), home] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(path)?.permissions().mode() & 0o077, 0);
        }
        Ok(())
    }

    #[test]
    fn a_busy_writer_leaves_readers_and_the_saved_catalog_intact() -> Test {
        let dir = tempfile::tempdir()?;
        let project = dir.path().join("shop");
        fs::create_dir(&project)?;
        let store = ConsentStore::new(dir.path().join("settings"));
        let id = store.remember_project(&project)?;
        let lock = checked_file(&store.home.join(LOCK), true)?.ok_or("missing lock")?;
        lock.try_lock()?;
        assert!(matches!(
            store.forget_project(&id),
            Err(ConsentError::Access)
        ));
        assert_eq!(store.recent_projects()?[0].id, id);
        drop(lock);
        assert!(store.forget_project(&id)?);
        Ok(())
    }
}
