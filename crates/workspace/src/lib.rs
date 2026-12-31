//! Byte-preserving snapshots in a private repository outside the project.
//! Ignored files are never copied and cannot be restored.
mod change;
mod copy;
mod patch;
pub mod review;
mod scan;
use git2::{
    Index, IndexEntry, IndexTime, ObjectType, Oid, Repository, RepositoryInitOptions, Signature,
};
pub use patch::{PatchPage, PatchRow};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const ATTRIBUTES: &str = "* -text -filter -ident -working-tree-encoding\n";
pub const EXCLUSIONS: &str = "Files excluded by .gitignore, Git metadata and .env files are not saved, copied or restorable.";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("unsafe or unsupported workspace path")]
    Invalid,
    #[error("workspace I/O failed")]
    Io(#[from] io::Error),
    #[error("snapshot repository operation failed")]
    Git(#[from] git2::Error),
    #[error("file not saved in this snapshot")]
    Missing,
    #[error("ignored files are not saved and cannot be restored")]
    Ignored,
    #[error("workspace changed since it was read")]
    Changed,
    #[error("copy rejected by file policy")]
    Rejected,
}
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Snapshot(Oid);
impl std::fmt::Display for Snapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl std::str::FromStr for Snapshot {
    type Err = Error;
    fn from_str(id: &str) -> Result<Self> {
        if id.len() != 40 {
            return Err(Error::Invalid);
        }
        Ok(Self(Oid::from_str(id)?))
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Deleted,
    Modified,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub path: PathBuf,
    pub kind: ChangeKind,
}

pub struct Workspace {
    project: PathBuf,
    identity: fs::File,
    shadow: PathBuf,
    repo: Repository,
    cache: Option<(Oid, Index)>,
}

impl Workspace {
    /// The caller supplies a user-owned state directory separate from the
    /// project. Never discover a repository from a workspace or copied tree.
    pub fn open(project: &Path, shadow: &Path) -> Result<Self> {
        Self::open_with(project, shadow, true)
    }

    /// Open the project's existing shadow for inspection without initializing
    /// a repository or creating any files or directories.
    pub fn open_existing(project: &Path, shadow: &Path) -> Result<Self> {
        Self::open_with(project, shadow, false)
    }

    fn open_with(project: &Path, shadow: &Path, create: bool) -> Result<Self> {
        let project = directory(project)?;
        let identity = change::open_root(&project)?;
        let shadow = destination(shadow)?;
        if overlaps(&project, &shadow) {
            return Err(Error::Invalid);
        }
        let marker = shadow.join("info/ievolve-project");
        let repo = if shadow.try_exists()? {
            let expected = project.as_os_str().as_encoded_bytes();
            let mut identity = Vec::new();
            open_file(&marker)?
                .take(expected.len() as u64 + 1)
                .read_to_end(&mut identity)?;
            if identity != expected {
                return Err(Error::Invalid);
            }
            Repository::open_bare(&shadow)?
        } else {
            if !create {
                return Err(Error::Missing);
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                fs::DirBuilder::new().mode(0o700).create(&shadow)?;
            }
            #[cfg(windows)]
            fs::create_dir(&shadow)?;
            let repo = Repository::init_opts(
                &shadow,
                RepositoryInitOptions::new()
                    .bare(true)
                    .no_reinit(true)
                    .external_template(false)
                    .initial_head("main")?,
            )?;
            fs::create_dir_all(shadow.join("info"))?;
            fs::write(shadow.join("info/attributes"), ATTRIBUTES)?;
            fs::File::create_new(marker)?.write_all(project.as_os_str().as_encoded_bytes())?;
            repo
        };
        if !repo.is_bare() {
            return Err(Error::Invalid);
        }
        Ok(Self {
            project,
            identity,
            shadow,
            repo,
            cache: None,
        })
    }

    /// Inspect the latest candidate without creating a new snapshot. Check
    /// the same files and executable bits as capture, including same-size edits.
    pub fn current_snapshot(&self) -> Result<Option<Snapshot>> {
        self.check_root()?;
        let head = self.repo.head()?.peel_to_commit()?;
        let files = scan::scan(&self.project)?;
        let mut index = Index::new()?;
        index.read_tree(&head.tree()?)?;
        if index.len() != files.len() {
            return Ok(None);
        }
        let mut buf = Vec::new();
        for (relative, executable) in files {
            let Some(entry) = index.get_path(&relative, 0) else {
                return Ok(None);
            };
            buf.clear();
            open_file(&self.project.join(relative))?.read_to_end(&mut buf)?;
            let mode = if executable { 0o100755 } else { 0o100644 };
            if entry.mode != mode || entry.id != Oid::hash_object(ObjectType::Blob, &buf)? {
                return Ok(None);
            }
        }
        self.check_root()?;
        Ok((self.repo.head()?.target() == Some(head.id())).then_some(Snapshot(head.id())))
    }

    /// Stop writers before capturing or restoring. Directory traversal is
    /// not an atomic filesystem snapshot and does not restrict host access.
    pub fn snapshot(&mut self) -> Result<Snapshot> {
        self.check_root()?;
        self.capture(&self.project.clone())
    }
    /// Read only the copy's working files. Even if its config and hooks have
    /// changed, Git operations still address only the original shadow store.
    pub fn snapshot_from(&mut self, copy: &Path) -> Result<Snapshot> {
        let copy = directory(copy)?;
        if overlaps(&copy, &self.project) || overlaps(&copy, &self.shadow) {
            return Err(Error::Invalid);
        }
        self.capture(&copy)
    }

    fn capture(&mut self, root: &Path) -> Result<Snapshot> {
        let files = scan::scan(root)?;
        let parent = match self.repo.head() {
            Ok(head) => Some(head.peel_to_commit()?),
            Err(err) if err.code() == git2::ErrorCode::UnbornBranch => None,
            Err(err) => return Err(err.into()),
        };
        // An interrupted capture drops its index. Rebuild from the committed
        // tree on restart or when another handle has advanced HEAD.
        let mut index = match self.cache.take() {
            Some((id, index)) if parent.as_ref().is_some_and(|p| p.id() == id) => index,
            _ => {
                let mut index = Index::new()?;
                if let Some(commit) = &parent {
                    index.read_tree(&commit.tree()?)?;
                }
                index
            }
        };
        let mut removed = Vec::new();
        for entry in index.iter() {
            let name = String::from_utf8(entry.path).map_err(|_| Error::Invalid)?;
            let path = PathBuf::from(name);
            if !files.contains_key(&path) {
                removed.push(path);
            }
        }
        for relative in removed {
            index.remove(&relative, 0)?;
        }
        let mut buf = Vec::new();
        for (relative, executable) in files {
            buf.clear();
            open_file(&root.join(&relative))?.read_to_end(&mut buf)?;
            let mode = if executable { 0o100755 } else { 0o100644 };
            // Hash every byte, even on a same-size rewrite within a filesystem
            // timestamp tick. Only the immutable Git objects can be reused.
            let id = Oid::hash_object(ObjectType::Blob, &buf)?;
            let prior = index.get_path(&relative, 0);
            if prior.as_ref().is_some_and(|e| e.id == id && e.mode == mode) {
                continue;
            }
            if self.repo.blob(&buf)? != id {
                return Err(Error::Invalid);
            }
            let path = relative
                .to_str()
                .ok_or(Error::Invalid)?
                .replace('\\', "/")
                .into_bytes();
            index.add(&IndexEntry {
                ctime: IndexTime::new(0, 0),
                mtime: IndexTime::new(0, 0),
                dev: 0,
                ino: 0,
                mode,
                uid: 0,
                gid: 0,
                file_size: buf.len().try_into().map_err(|_| Error::Invalid)?,
                id,
                flags: 0,
                flags_extended: 0,
                path,
            })?;
        }
        let tree = index.write_tree_to(&self.repo)?;
        let snapshot = if let Some(prior) = parent.as_ref().filter(|p| p.tree_id() == tree) {
            Snapshot(prior.id())
        } else {
            let author = Signature::now("Snapshot", "snapshot@example.invalid")?;
            let parents: Vec<_> = parent.iter().collect();
            Snapshot(self.repo.commit(
                Some("HEAD"),
                &author,
                &author,
                "Snapshot",
                &self.repo.find_tree(tree)?,
                &parents,
            )?)
        };
        self.cache = Some((snapshot.0, index));
        Ok(snapshot)
    }

    pub fn diff(&self, a: Snapshot, b: Snapshot) -> Result<Vec<Change>> {
        let before = self.repo.find_commit(a.0)?.tree()?;
        let after = self.repo.find_commit(b.0)?.tree()?;
        let diff = self
            .repo
            .diff_tree_to_tree(Some(&before), Some(&after), None)?;
        diff.deltas()
            .map(|delta| {
                let kind = match delta.status() {
                    git2::Delta::Added => ChangeKind::Added,
                    git2::Delta::Deleted => ChangeKind::Deleted,
                    _ => ChangeKind::Modified,
                };
                let path = delta.new_file().path().ok_or(Error::Invalid)?.to_owned();
                if !scan::valid_path(&path) {
                    return Err(Error::Invalid);
                }
                Ok(Change { path, kind })
            })
            .collect()
    }

    /// Net (added, removed) lines in two immutable snapshots. Missing content
    /// differs from a missing object. Only an absent tree entry means creation.
    pub fn line_stats(
        &self,
        before: Snapshot,
        after: Snapshot,
        relative: &Path,
    ) -> Result<Option<(usize, usize)>> {
        let [old, new] = self.patch_blobs(before, after, relative, 256 * 1024)?;
        if old.is_none() && new.is_none() {
            return Ok(None);
        }
        let old = old.as_ref().map_or(&[][..], git2::Blob::content);
        let new = new.as_ref().map_or(&[][..], git2::Blob::content);
        for bytes in [old, new] {
            if bytes.contains(&0)
                || std::str::from_utf8(bytes).is_err()
                || bytes.split_inclusive(|&byte| byte == b'\n').count() > 4096
            {
                return Ok(None);
            }
        }
        let patch = git2::Patch::from_buffers(old, None, new, None, None)?;
        let (_, added, removed) = patch.line_stats()?;
        Ok(Some((added, removed)))
    }

    fn patch_blobs(
        &self,
        before: Snapshot,
        after: Snapshot,
        relative: &Path,
        max_bytes: usize,
    ) -> Result<[Option<git2::Blob<'_>>; 2]> {
        if !scan::valid_path(relative) {
            return Err(Error::Invalid);
        }
        // Inspect the header before allocating a blob. Each caller separately
        // bounds the number of lines it can afford to compare.
        let odb = self.repo.odb()?;
        let load = |snapshot: Snapshot| -> Result<Option<git2::Blob<'_>>> {
            let mut tree = self.repo.find_commit(snapshot.0)?.tree()?;
            // A path lookup can report NotFound for either a missing name or
            // a missing subtree object. Only a missing name means absence.
            let mut names = relative
                .to_str()
                .ok_or(Error::Invalid)?
                .split(std::path::is_separator);
            let file = names.next_back().ok_or(Error::Invalid)?;
            for dir in names {
                let id = {
                    let Some(entry) = tree.get_name(dir) else {
                        return Ok(None);
                    };
                    match entry.filemode_raw() {
                        0o040000 => entry.id(),
                        0o100644 | 0o100755 => return Ok(None),
                        _ => return Err(Error::Rejected),
                    }
                };
                tree = self.repo.find_tree(id)?;
            }
            let Some(entry) = tree.get_name(file) else {
                return Ok(None);
            };
            let (size, kind) = odb.read_header(entry.id())?;
            if !matches!(entry.filemode_raw(), 0o100644 | 0o100755)
                || kind != ObjectType::Blob
                || size > max_bytes
            {
                return Err(Error::Rejected);
            }
            Ok(Some(self.repo.find_blob(entry.id())?))
        };
        Ok([load(before)?, load(after)?])
    }

    /// Only restore an explicitly requested regular file. Never delete
    /// anything missing from the snapshot or overwrite a now-ignored file.
    pub fn restore_file(&self, snapshot: Snapshot, relative: &Path) -> Result<()> {
        if !scan::valid_path(relative) {
            return Err(Error::Invalid);
        }
        if scan::ignored(&self.project, relative)? {
            return Err(Error::Ignored);
        }
        let tree = self.repo.find_commit(snapshot.0)?.tree()?;
        let entry = tree.get_path(relative).map_err(|_| Error::Missing)?;
        if !matches!(entry.filemode(), 0o100644 | 0o100755) {
            return Err(Error::Invalid);
        }
        let bytes = self.repo.find_blob(entry.id())?;
        let path = self.project.join(relative);
        let parent = path.parent().ok_or(Error::Invalid)?;
        if path.try_exists()? {
            open_file(&path)?;
        }
        fs::create_dir_all(parent)?;
        if parent.canonicalize()? != parent {
            return Err(Error::Invalid);
        }
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        tmp.write_all(bytes.content())?;
        set_executable(tmp.path(), entry.filemode() == 0o100755)?;
        tmp.as_file().sync_all()?;
        if scan::ignored(&self.project, relative)? {
            return Err(Error::Ignored);
        }
        tmp.persist(path).map_err(|e| e.error)?;
        Ok(())
    }

    pub fn copy(&self, snapshot: Snapshot, dest: &Path) -> Result<()> {
        self.copy_checked(snapshot, dest, |_, _| true)
    }

    /// Check the selected tree, not the current project. A rejected file
    /// prevents publication of the entire copy.
    pub fn copy_checked(
        &self,
        snapshot: Snapshot,
        dest: &Path,
        allow: impl Fn(&Path, &[u8]) -> bool,
    ) -> Result<()> {
        let dest = destination(dest)?;
        if dest.try_exists()? || overlaps(&self.project, &dest) || overlaps(&self.shadow, &dest) {
            return Err(Error::Invalid);
        }
        copy::create(&self.repo, snapshot.0, &dest, allow)
    }
}

fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

fn directory(path: &Path) -> Result<PathBuf> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() || is_link(&meta) {
        return Err(Error::Invalid);
    }
    let path = path.canonicalize()?;
    if path.iter().any(|part| part.eq_ignore_ascii_case(".git")) {
        return Err(Error::Invalid);
    }
    Ok(path)
}

fn destination(path: &Path) -> Result<PathBuf> {
    let parent = directory(path.parent().ok_or(Error::Invalid)?)?;
    let name = path.file_name().ok_or(Error::Invalid)?;
    if !scan::valid_path(Path::new(name)) {
        return Err(Error::Invalid);
    }
    let path = parent.join(name);
    match fs::symlink_metadata(&path) {
        Ok(_) => directory(&path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(path),
        Err(e) => Err(e.into()),
    }
}

#[cfg(unix)]
fn set_executable(path: &Path, executable: bool) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = fs::metadata(path)?.permissions();
    let mode = permissions.mode();
    permissions.set_mode(if executable {
        mode | 0o100
    } else {
        mode & !0o111
    });
    fs::set_permissions(path, permissions)
}
#[cfg(windows)]
fn set_executable(_path: &Path, _executable: bool) -> io::Result<()> {
    Ok(())
}

fn open_file(path: &Path) -> io::Result<fs::File> {
    #[cfg(windows)]
    let (file, regular) = {
        use std::os::windows::fs::OpenOptionsExt;
        const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(OPEN_REPARSE_POINT)
            .open(path)?;
        let info = winapi_util::file::information(&file)?;
        const DIRECTORY_OR_REPARSE_POINT: u64 = 0x10 | 0x400;
        let regular = info.number_of_links() == 1
            && (info.file_attributes() & DIRECTORY_OR_REPARSE_POINT) == 0;
        (file, regular)
    };
    #[cfg(unix)]
    let (file, regular) = {
        use rustix::fs::{Mode, OFlags, open};
        use std::os::unix::fs::MetadataExt;
        let file = fs::File::from(open(
            path,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
            Mode::empty(),
        )?);
        let meta = file.metadata()?;
        let regular = meta.nlink() == 1 && meta.is_file();
        (file, regular)
    };
    if !regular {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(file)
}

fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(unix)]
    meta.is_symlink()
}
#[cfg(test)]
mod tests;
