//! Per-project egress policy and connection metadata in user-owned storage.

use std::{
    collections::BTreeSet,
    fs,
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Level {
    #[default]
    Local,
    Selected,
    Unrestricted,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub level: Level,
    pub openai: bool,
    #[serde(default)]
    pub deepseek: bool,
    #[serde(default)]
    pub search: bool,
    #[serde(default)]
    pub fetch: bool,
    pub domains: BTreeSet<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connection {
    pub kind: String,
    pub domain: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    pub outcome: String,
    pub timestamp: i64,
}

mod audit;
mod mcp;
pub use mcp::SkillMode;
#[cfg(test)]
mod policy_tests;
mod preferences;
mod recent;
mod tools;
pub use tools::ToolRecord;

pub use recent::RecentProject;

fn domain(value: &str) -> bool {
    value.len() <= 253
        && value.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
}

/// What a project allows for one domain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    Allowed,
    /// An unrestricted project asks about the first use of a domain.
    Ask,
    Blocked,
}

impl Settings {
    pub fn reach(&self, domain: &str) -> Reach {
        match self.level {
            Level::Local => Reach::Blocked,
            _ if self.domains.contains(domain) => Reach::Allowed,
            Level::Selected => Reach::Blocked,
            Level::Unrestricted => Reach::Ask,
        }
    }

    fn validate(&self) -> Result<(), ConsentError> {
        if (self.search && !self.openai)
            || (self.fetch && self.domains.is_empty())
            || self.level == Level::Local
                && (self.openai || self.deepseek || !self.domains.is_empty())
            || !self.domains.iter().all(|d| domain(d))
        {
            return Err(ConsentError::Invalid);
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct ConsentStore {
    home: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum ConsentError {
    #[error("consent storage must be separate from the project and free of links")]
    UnsafePath,
    #[error("invalid project consent record")]
    Invalid,
    #[error("cannot access project consent")]
    Access,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    project: String,
    #[serde(default)]
    memory: bool,
    #[serde(default)]
    search: bool,
    #[serde(default)]
    fetch: bool,
    openai: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    deepseek: bool,
    level: Level,
    domains: BTreeSet<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Legacy {
    project: String,
    openai: bool,
}

const MAX_SETTINGS: u64 = 256 * 1024;

impl From<io::Error> for ConsentError {
    fn from(_: io::Error) -> Self {
        Self::Access
    }
}

impl ConsentStore {
    /// Historical OpenAI grants never mentioned memory.
    pub fn memory_allowed(&self, project: &Path) -> Result<bool, ConsentError> {
        let (file, id) = self.location(project, false)?;
        Ok(read(&file, &id)?.1)
    }
    pub fn settings(&self, project: &Path) -> Result<Settings, ConsentError> {
        let (file, id) = self.location(project, false)?;
        Ok(read(&file, &id)?.0)
    }

    /// Run a short local commit against the same policy that was reviewed.
    /// The revision lives in the stable writer lock so existing JSON records
    /// need no migration. A revoke followed by a re-grant invalidates old work.
    pub fn with_policy<T>(
        &self,
        project: &Path,
        action: impl FnOnce(&Settings, [u8; 16]) -> T,
    ) -> Result<T, ConsentError> {
        let (file, id) = self.location(project, false)?;
        if !file.try_exists()? {
            return Ok(action(&Settings::default(), [0; 16]));
        }
        let mut lock = checked_file(&self.home.join(format!("{id}.policy.lock")), true)?
            .ok_or(ConsentError::Access)?;
        lock.lock()?;
        let mut revision = [0; 16];
        if lock.metadata()?.len() != 0 {
            lock.read_exact(&mut revision)?;
        }
        Ok(action(&read(&file, &id)?.0, revision))
    }

    pub fn configure(&self, project: &Path, settings: &Settings) -> Result<(), ConsentError> {
        settings.validate()?;
        self.update(project, true, |current| {
            current.clone_from(settings);
            Ok(())
        })
    }

    /// Replace only the settings covered by the current review. Removing a
    /// domain must never upgrade a legacy grant to include memory.
    pub fn replace_settings(
        &self,
        project: &Path,
        expected: &Settings,
        next: &Settings,
        provider_notice: bool,
    ) -> Result<(), ConsentError> {
        next.validate()?;
        self.update(project, provider_notice, |current| {
            if current != expected {
                return Err(ConsentError::Invalid);
            }
            current.clone_from(next);
            Ok(())
        })
    }

    /// A first-use approval cannot promote a project after a concurrent downgrade.
    pub fn approve_domain(&self, project: &Path, domain: &str) -> Result<(), ConsentError> {
        self.update(project, false, |current| {
            if current.level != Level::Unrestricted {
                return Err(ConsentError::Invalid);
            }
            current.domains.insert(domain.to_owned());
            Ok(())
        })
    }

    pub fn approve_openai(&self, project: &Path) -> Result<(), ConsentError> {
        self.update(project, true, |current| {
            if current.level != Level::Unrestricted {
                return Err(ConsentError::Invalid);
            }
            current.openai = true;
            Ok(())
        })
    }

    /// Preflight a new copy after validating the source project's state root.
    /// A removed directory may still have live consent bound to its old path.
    pub fn unused_project(&self, destination: &Path) -> Result<bool, ConsentError> {
        let parent = destination
            .parent()
            .ok_or(ConsentError::UnsafePath)?
            .canonicalize()?;
        if parent.starts_with(self.home.canonicalize()?) {
            return Ok(false);
        }
        let target = parent.join(destination.file_name().ok_or(ConsentError::UnsafePath)?);
        let id = project_id(&target);
        for path in [
            target,
            self.home.join("consent").join(format!("{id}.json")),
            self.home.join(format!("{id}.connections")),
            self.home.join("projects").join(&id),
        ] {
            match fs::symlink_metadata(path) {
                Ok(_) => return Ok(false),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(true)
    }

    /// Reuse the same canonical project identity and trusted ancestors as consent.
    /// Reading a session never creates a state directory or grants network access.
    pub fn state_root(&self, project: &Path, create: bool) -> Result<PathBuf, ConsentError> {
        self.resolve_state_root(project, create)?
            .ok_or(ConsentError::Access)
    }

    /// Distinguish a new project from a failed or unsafe read without
    /// initializing any part of the project store.
    pub fn existing_state_root(&self, project: &Path) -> Result<Option<PathBuf>, ConsentError> {
        self.resolve_state_root(project, false)
    }

    fn resolve_state_root(
        &self,
        project: &Path,
        create: bool,
    ) -> Result<Option<PathBuf>, ConsentError> {
        let (_, id) = self.location(project, false)?;
        self.project_root(id, create)
    }

    fn project_root(&self, id: String, create: bool) -> Result<Option<PathBuf>, ConsentError> {
        let projects = self.home.join("projects");
        let root = projects.join(id);
        for path in [&self.home, &projects, &root] {
            if create {
                create_directory(path)?;
            }
            let meta = match fs::symlink_metadata(path) {
                Err(e) if !create && e.kind() == io::ErrorKind::NotFound => return Ok(None),
                value => value?,
            };
            if !meta.is_dir() || is_link(&meta) {
                return Err(ConsentError::UnsafePath);
            }
        }
        Ok(Some(root))
    }

    /// Use a dedicated absolute state directory provided by the runtime.
    /// Root for user-owned configuration, never a model-visible path.
    pub fn config_root(&self) -> &Path {
        &self.home
    }

    pub fn new(home: PathBuf) -> Self {
        Self { home }
    }

    pub fn allowed(&self, project: &Path) -> Result<bool, ConsentError> {
        Ok(self.settings(project)?.openai)
    }

    pub fn set(&self, project: &Path, allow: bool) -> Result<(), ConsentError> {
        self.update(project, true, |current| {
            current.openai = allow;
            current.search &= allow;
            if allow && current.level == Level::Local {
                current.level = Level::Selected;
            } else if !allow
                && !current.deepseek
                && current.level == Level::Selected
                && current.domains.is_empty()
            {
                current.level = Level::Local;
            }
            Ok(())
        })
    }

    fn update(
        &self,
        project: &Path,
        provider_notice: bool,
        change: impl FnOnce(&mut Settings) -> Result<(), ConsentError>,
    ) -> Result<(), ConsentError> {
        let (file, id) = self.location(project, true)?;
        // Lock a stable companion file. The consent file itself is atomically
        // replaced and would no longer serialize writers after the first rename.
        let mut lock = checked_file(&self.home.join(format!("{id}.policy.lock")), true)?
            .ok_or(ConsentError::Access)?;
        lock.lock()?;
        let (mut current, previous) = read(&file, &id)?;
        change(&mut current)?;
        current.validate()?;
        let record = Record {
            project: id,
            search: current.search,
            fetch: current.fetch,
            memory: current.openai && (previous || provider_notice),
            level: current.level,
            openai: current.openai,
            deepseek: current.deepseek,
            domains: current.domains,
        };
        let data = serde_json::to_vec(&record).map_err(|_| ConsentError::Invalid)?;
        if data.len() as u64 > MAX_SETTINGS {
            return Err(ConsentError::Invalid);
        }
        let mut revision = [0; 16];
        getrandom::fill(&mut revision).map_err(|_| ConsentError::Access)?;
        lock.write_all(&revision)?;
        lock.sync_all()?;
        publish(&file, &data)
    }

    fn location(&self, project: &Path, create: bool) -> Result<(PathBuf, String), ConsentError> {
        if !self.home.is_absolute() || self.home.components().any(|c| c == Component::ParentDir) {
            return Err(ConsentError::UnsafePath);
        }
        let project = project.canonicalize()?;
        if !project.is_dir() {
            return Err(ConsentError::UnsafePath);
        }
        let folder = self.home.join("consent");
        // Walk from the root, checking each existing component before creating
        // the next. Never enter a repository-owned settings directory.
        for dir in folder.ancestors().collect::<Vec<_>>().into_iter().rev() {
            let meta = match fs::symlink_metadata(dir) {
                Ok(meta) => meta,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    if !create {
                        break;
                    }
                    create_directory(dir)?;
                    fs::symlink_metadata(dir)?
                }
                Err(error) => return Err(error.into()),
            };
            if !meta.is_dir() || is_link(&meta) {
                return Err(ConsentError::UnsafePath);
            }
            let real = dir.canonicalize()?;
            if project == real || (dir == self.home && project.starts_with(&real)) {
                return Err(ConsentError::UnsafePath);
            }
        }
        let id = project_id(&project);
        let file = folder.join(format!("{id}.json"));
        match fs::symlink_metadata(&file) {
            Ok(meta) if !meta.is_file() || is_link(&meta) => return Err(ConsentError::UnsafePath),
            Ok(meta) if create && meta.permissions().readonly() => {
                return Err(ConsentError::Access);
            }
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        Ok((file, id))
    }
}

/// Replace a settings file as a whole. Its folder must already be checked.
fn publish(file: &Path, data: &[u8]) -> Result<(), ConsentError> {
    let dir = file.parent().ok_or(ConsentError::UnsafePath)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(data)?;
    temp.as_file().sync_all()?;
    // Clear the Windows temporary attribute before publishing. std's rename
    // also supports replacing a record while another reader has it open.
    let path = temp
        .into_temp_path()
        .keep()
        .map_err(|_| ConsentError::Access)?;
    let mut staged = tempfile::TempPath::try_from_path(path)?;
    fs::rename(&staged, file)?;
    staged.disable_cleanup(true);
    #[cfg(unix)]
    fs::File::open(dir)?.sync_all()?;
    Ok(())
}

pub(super) fn create_directory(path: &Path) -> io::Result<()> {
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    match builder.create(path) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        result => result,
    }
}

fn read(path: &Path, id: &str) -> Result<(Settings, bool), ConsentError> {
    let Some(input) = checked_file(path, false)? else {
        return Ok((Settings::default(), false));
    };
    let mut bytes = Vec::new();
    input.take(MAX_SETTINGS + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_SETTINGS {
        return Err(ConsentError::Invalid);
    }
    // Recognize only the exact two-field historical format. Missing or
    // malformed fields in a modern record must never imply authorization.
    let record = match serde_json::from_slice::<Record>(&bytes) {
        Ok(record) => record,
        Err(_) => {
            let old: Legacy = serde_json::from_slice(&bytes).map_err(|_| ConsentError::Invalid)?;
            Record {
                project: old.project,
                search: false,
                fetch: false,
                memory: false,
                openai: old.openai,
                deepseek: false,
                level: if old.openai {
                    Level::Selected
                } else {
                    Level::Local
                },
                domains: BTreeSet::new(),
            }
        }
    };
    if record.project != id {
        return Err(ConsentError::Invalid);
    }
    let settings = Settings {
        level: record.level,
        search: record.search,
        fetch: record.fetch,
        openai: record.openai,
        deepseek: record.deepseek,
        domains: record.domains,
    };
    settings.validate()?;
    Ok((settings, record.openai && record.memory))
}

/// Validate the opened file before reading, locking or writing through it.
pub(super) fn checked_file(path: &Path, create: bool) -> Result<Option<fs::File>, ConsentError> {
    let mut options = fs::File::options();
    options
        .read(true)
        .write(create)
        .create(create)
        .truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(OPEN_REPARSE_POINT);
        if create {
            options.share_mode(1 | 2);
        }
    }
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY).bits() as i32);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(error) if !create && error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let meta = file.metadata()?;
    #[cfg(windows)]
    let links = winapi_util::file::information(&file)?.number_of_links();
    #[cfg(unix)]
    let links = std::os::unix::fs::MetadataExt::nlink(&meta);
    if !meta.is_file() || is_link(&meta) || links != 1 {
        return Err(ConsentError::UnsafePath);
    }
    Ok(Some(file))
}

pub(crate) fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

// Hash the native path so distinct non-Unicode directory names never collapse.
fn project_id(project: &Path) -> String {
    use sha2::{Digest, Sha256};
    #[cfg(windows)]
    let bytes = {
        use std::os::windows::ffi::OsStrExt;
        project
            .as_os_str()
            .encode_wide()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>()
    };
    #[cfg(not(windows))]
    let bytes = project.as_os_str().as_encoded_bytes();
    const HEX: &[u8] = b"0123456789abcdef";
    Sha256::digest(bytes)
        .iter()
        .flat_map(|b| {
            [
                HEX[(b >> 4) as usize] as char,
                HEX[(b & 15) as usize] as char,
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

    fn only_file(folder: &Path) -> Result<PathBuf> {
        let mut entries = fs::read_dir(folder)?;
        let first = entries.next().ok_or("no record")??;
        assert!(entries.next().is_none());
        Ok(first.path())
    }

    #[test]
    fn a_new_copy_cannot_silently_reuse_consent_or_a_previous_state_directory() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let home = temp.path().join("state");
        let store = ConsentStore::new(home.clone());
        let source = temp.path().join("source");
        fs::create_dir(&source)?;
        store.state_root(&source, true)?;
        let destination = temp.path().join("copy");
        assert!(store.unused_project(&destination)?);
        assert!(!destination.exists());
        assert!(!store.unused_project(&home.join("copy"))?);
        fs::create_dir(&destination)?;
        assert!(!store.unused_project(&destination)?);
        store.set(&destination, true)?;
        fs::remove_dir(&destination)?;
        assert!(!store.unused_project(&destination)?);
        fs::create_dir(&destination)?;
        assert!(store.allowed(&destination)?);
        let old = temp.path().join("old");
        fs::create_dir(&old)?;
        store.state_root(&old, true)?;
        fs::remove_dir(&old)?;
        assert!(!store.unused_project(&old)?);
        Ok(())
    }

    #[test]
    fn session_paths_are_private_and_observing_never_creates_them() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let first = temp.path().join("a");
        let second = temp.path().join("b");
        fs::create_dir(&first)?;
        fs::create_dir(&second)?;
        let store = ConsentStore::new(temp.path().join("state"));
        assert!(store.state_root(&first, false).is_err());
        assert!(!store.home.exists());
        store.set(&first, true)?;
        store.set(&second, true)?;
        let a = store.state_root(&first, true)?;
        assert_eq!(a, store.state_root(&first, false)?);
        assert!(a.starts_with(&store.home));
        assert!(!a.starts_with(&first));
        assert_ne!(store.state_root(&second, true)?, a);
        assert!(store.state_root(temp.path(), true).is_err());
        assert!(store.state_root(&a, false).is_err());
        Ok(())
    }

    #[test]
    fn old_openai_grants_and_domain_approvals_do_not_enable_memory() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let p = tmp.path().join("repo");
        fs::create_dir(&p)?;
        let store = ConsentStore::new(tmp.path().join("state"));
        let (file, id) = store.location(&p, true)?;
        fs::write(
            file,
            serde_json::json!({"project":id,"openai":true,"level":"Unrestricted","domains":[]})
                .to_string(),
        )?;
        assert!(store.allowed(&p)?);
        assert!(!store.memory_allowed(&p)?);
        store.approve_domain(&p, "example.com")?;
        assert!(!store.memory_allowed(&p)?);
        store.set(&p, true)?;
        assert!(store.memory_allowed(&p)?);
        store.set(&p, false)?;
        assert!(!store.memory_allowed(&p)?);
        Ok(())
    }
    #[test]
    fn grants_are_local_to_a_project_and_survive_reopening() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let home = temp.path().join("state");
        let a = temp.path().join("a/repo");
        let b = temp.path().join("b/repo");
        let fake = a.join(".ievolve/consent");
        fs::create_dir_all(&fake)?;
        fs::create_dir_all(&b)?;
        fs::write(fake.join("config.json"), br#"{"openai":true}"#)?;
        let store = ConsentStore::new(home.clone());
        assert!(!store.allowed(&a)?);
        assert!(!home.exists());
        store.set(&a, true)?;
        let reopened = ConsentStore::new(home.clone());
        assert!(reopened.allowed(&a.join(".ievolve/.."))?);
        assert!(!store.allowed(&b)?);
        reopened.set(&a, false)?;
        assert!(!store.allowed(&a)?);
        store.set(&b, true)?;
        assert!(!store.allowed(&a)?);
        assert!(reopened.allowed(&b)?);
        Ok(())
    }

    #[test]
    fn malformed_or_misplaced_records_fail_closed() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let home = temp.path().join("state");
        let a = temp.path().join("a");
        let b = temp.path().join("b");
        fs::create_dir(&a)?;
        fs::create_dir(&b)?;
        let store = ConsentStore::new(home.clone());
        store.set(&a, true)?;
        let record = only_file(&home.join("consent"))?;
        let grant = fs::read(&record)?;
        fs::write(&record, "private-malformed-payload")?;
        let Err(error) = store.allowed(&a) else {
            panic!("accepted a corrupt grant")
        };
        assert!(!format!("{error:?}").contains("private-malformed-payload"));
        store.set(&b, false)?;
        let other = fs::read_dir(home.join("consent"))?
            .filter_map(|entry| entry.ok())
            .find(|e| e.path() != record)
            .ok_or("missing second record")?;
        fs::write(other.path(), grant)?;
        assert!(store.allowed(&b).is_err());
        Ok(())
    }

    #[test]
    fn refuse_repository_owned_storage_before_creating_anything() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let project = temp.path().join("project");
        fs::create_dir(&project)?;
        let nested = project.join("state");
        for home in [nested.clone(), PathBuf::from(".ievolve")] {
            let store = ConsentStore::new(home);
            assert!(store.allowed(&project).is_err());
            assert!(store.set(&project, true).is_err());
        }
        assert!(!nested.exists());
        Ok(())
    }

    #[test]
    fn project_aliases_are_canonical_but_storage_links_are_never_followed() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let project = temp.path().join("project");
        fs::create_dir(&project)?;
        let alias = temp.path().join("alias");
        #[cfg(windows)]
        {
            // Directory junctions need no elevation or developer mode.
            let output = std::process::Command::new("cmd.exe")
                .args(["/d", "/c", "mklink", "/J", "alias", "project"])
                .current_dir(temp.path())
                .output()?;
            assert!(output.status.success());
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&project, &alias)?;
        let trusted = ConsentStore::new(temp.path().join("state"));
        trusted.set(&project, true)?;
        assert!(trusted.allowed(&alias)?);
        let other = temp.path().join("other");
        fs::create_dir(&other)?;
        let redirected = ConsentStore::new(alias.join("sub"));
        assert!(redirected.allowed(&other).is_err());
        assert!(redirected.set(&other, true).is_err());
        assert!(!project.join("sub").exists());
        Ok(())
    }

    #[test]
    fn an_update_replaces_the_record_without_editing_its_old_inode() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let project = temp.path().join("project");
        fs::create_dir(&project)?;
        let home = temp.path().join("state");
        let store = ConsentStore::new(home.clone());
        store.set(&project, true)?;
        let file = only_file(&home.join("consent"))?;
        let old = fs::File::open(file)?;
        store.set(&project, false)?;
        assert!(!store.allowed(&project)?);
        assert!(serde_json::from_reader::<_, Record>(old)?.openai);
        only_file(&home.join("consent"))?;
        Ok(())
    }
}
