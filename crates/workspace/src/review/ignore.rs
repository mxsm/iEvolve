//! Apply exclusions independently for each revision and the working tree.
use crate::{Error, Result, scan};
use git2::{Repository, Tree};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
};

pub(super) struct Exclusions<'repo> {
    project: PathBuf,
    repo: &'repo Repository,
    trees: Vec<Tree<'repo>>,
    exclude: Option<Gitignore>,
    rules: BTreeMap<PathBuf, Vec<Option<Gitignore>>>,
    bytes: usize,
}

const MAX_FILE: usize = 64 * 1024;

impl<'repo> Exclusions<'repo> {
    pub(super) fn new(
        project: &Path,
        repo: &'repo Repository,
        trees: &[&Tree<'_>],
    ) -> Result<Self> {
        if trees.len() > 2 {
            return Err(Error::Invalid);
        }
        let project = crate::directory(project)?;
        let mut bytes = 0;
        let exclude = local(
            &project,
            Path::new(".git/info/exclude"),
            Path::new(""),
            &mut bytes,
        )?;
        Ok(Self {
            project,
            repo,
            trees: trees
                .iter()
                .map(|t| repo.find_tree(t.id()))
                .collect::<std::result::Result<_, _>>()?,
            exclude,
            rules: BTreeMap::new(),
            bytes,
        })
    }

    fn load(&mut self, dir: &Path) -> Result<()> {
        if self.rules.contains_key(dir) {
            return Ok(());
        }
        if self.rules.len() >= 4096 {
            return Err(Error::Invalid);
        }
        let path = dir.join(".gitignore");
        let mut rules = vec![local(&self.project, &path, dir, &mut self.bytes)?];
        for tree in &self.trees {
            let entry = match tree.get_path(&path) {
                Ok(entry) => entry,
                Err(e) if e.code() == git2::ErrorCode::NotFound => {
                    rules.push(None);
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            if !matches!(entry.filemode(), 0o100644 | 0o100755)
                || self.repo.odb()?.read_header(entry.id())?.0 > MAX_FILE
            {
                return Err(Error::Invalid);
            }
            let blob = self.repo.find_blob(entry.id())?;
            rules.push(Some(parse(dir, blob.content(), &mut self.bytes)?));
        }
        self.rules.insert(dir.to_owned(), rules);
        Ok(())
    }

    pub(super) fn ignored_directory(&mut self, path: &Path) -> Result<bool> {
        self.excluded(path, true)
    }

    pub(super) fn ignored(&mut self, path: &Path) -> Result<bool> {
        self.excluded(path, false)
    }

    fn excluded(&mut self, path: &Path, is_dir: bool) -> Result<bool> {
        if path.as_os_str().len() > 1024 || !scan::valid_path(path) || path.iter().count() > 32 {
            return Err(Error::Invalid);
        }
        let mut current = PathBuf::new();
        let mut parts = path.iter().peekable();
        while let Some(name) = parts.next() {
            self.load(&current)?;
            current.push(name);
            let directory = is_dir || parts.peek().is_some();
            if self
                .exclude
                .as_ref()
                .is_some_and(|r| r.matched(&current, directory).is_ignore())
            {
                return Ok(true);
            }
            // The closest matching rule wins within a revision. A negation in
            // another revision can never make hidden content visible.
            for source in 0..=self.trees.len() {
                let matched = current
                    .ancestors()
                    .skip(1)
                    .filter_map(|dir| self.rules.get(dir)?[source].as_ref())
                    .map(|rule| rule.matched(&current, directory))
                    .find(|m| !m.is_none());
                if matched.is_some_and(|m| m.is_ignore()) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

fn parse(dir: &Path, data: &[u8], bytes: &mut usize) -> Result<Gitignore> {
    *bytes += data.len();
    if data.len() > MAX_FILE || *bytes > 256 * 1024 || data.contains(&0) {
        return Err(Error::Invalid);
    }
    let text = std::str::from_utf8(data).map_err(|_| Error::Invalid)?;
    let mut builder = GitignoreBuilder::new(dir);
    builder
        .case_insensitive(cfg!(windows))
        .map_err(|_| Error::Invalid)?;
    for (i, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        if i >= 2048 || line.len() > 1024 {
            return Err(Error::Invalid);
        }
        builder.add_line(None, line).map_err(|_| Error::Invalid)?;
    }
    builder.build().map_err(|_| Error::Invalid)
}

fn local(root: &Path, path: &Path, dir: &Path, bytes: &mut usize) -> Result<Option<Gitignore>> {
    let file = match open(root, path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut data = Vec::new();
    file.take(MAX_FILE as u64 + 1).read_to_end(&mut data)?;
    parse(dir, &data, bytes).map(Some)
}

#[cfg(windows)]
pub(super) fn open(root: &Path, path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    // Withhold delete and write sharing on every ancestor until the final open.
    let mut current = root.to_owned();
    let mut parents = Vec::new();
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut parts = parent.iter();
    loop {
        const BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        let file = File::options()
            .read(true)
            .share_mode(1)
            .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT)
            .open(&current)?;
        let meta = file.metadata()?;
        if !meta.is_dir() || crate::is_link(&meta) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        parents.push(file);
        let Some(name) = parts.next() else { break };
        current.push(name);
    }
    crate::open_file(&root.join(path))
}

#[cfg(unix)]
pub(super) fn open(root: &Path, path: &Path) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags, openat};
    use std::os::unix::fs::MetadataExt;
    let flags = OFlags::CLOEXEC | OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let mut file = File::from(rustix::fs::open(
        root,
        flags | OFlags::DIRECTORY,
        Mode::empty(),
    )?);
    let mut parts = path.iter().peekable();
    while let Some(name) = parts.next() {
        let mode = if parts.peek().is_some() {
            flags | OFlags::DIRECTORY
        } else {
            flags
        };
        file = File::from(openat(&file, name, mode, Mode::empty())?);
    }
    let meta = file.metadata()?;
    if !meta.is_file() || meta.nlink() != 1 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tree<'a>(
        repo: &'a Repository,
        root: &[u8],
        nested: &[u8],
        mode: i32,
    ) -> Result<git2::Tree<'a>> {
        let mut child = repo.treebuilder(None)?;
        child.insert(".gitignore", repo.blob(nested)?, mode)?;
        let mut tree = repo.treebuilder(None)?;
        tree.insert(".gitignore", repo.blob(root)?, 0o100644)?;
        tree.insert("src", child.write()?, 0o040000)?;
        Ok(repo.find_tree(tree.write()?)?)
    }

    #[test]
    fn each_tree_and_local_rules_protect_even_removed_files() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let repo = Repository::init_bare(root.join("objects"))?;
        let before = tree(
            &repo,
            b"*.old\nblocked/\n",
            b"!keep.old\n/inside\n",
            0o100644,
        )?;
        let after = tree(&repo, b"!*.old\n*.new\n", b"!keep.new\n", 0o100644)?;
        fs::create_dir_all(root.join(".git/info"))?;
        fs::write(root.join(".git/info/exclude"), "/personal\n")?;
        fs::create_dir_all(root.join("src"))?;
        fs::write(root.join(".gitignore"), "\u{feff}*.log\n!*.new\n")?;
        fs::write(root.join("src/.gitignore"), "!keep.log\n")?;
        let mut rules = Exclusions::new(root, &repo, &[&before, &after])?;
        assert!(rules.ignored_directory(Path::new("blocked"))?);
        assert!(!rules.ignored(Path::new("blocked"))?);
        for path in [
            "src/data.old",
            "src/inside",
            "src/data.new",
            "src/data.log",
            "blocked/file",
            "personal",
        ] {
            assert!(rules.ignored(Path::new(path))?, "{path}");
        }
        for path in [
            "src/keep.old",
            "src/keep.new",
            "src/keep.log",
            "inside",
            "src/personal",
        ] {
            assert!(!rules.ignored(Path::new(path))?, "{path}");
        }
        for path in ["../outside", "src/../foo", "/root", "a//b", ".git/config"] {
            assert!(rules.ignored(Path::new(path)).is_err(), "{path}");
        }
        Ok(())
    }

    #[test]
    fn invalid_rules_abort_instead_of_revealing_files() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let repo = Repository::init_bare(root.join("objects"))?;
        for (data, mode) in [
            (vec![0xff], 0o100644),
            (vec![0], 0o100644),
            (vec![b'\n'; 2049], 0o100644),
            (vec![b'x'; 65_537], 0o100644),
            (b"../outside".to_vec(), 0o120000),
        ] {
            let before = tree(&repo, b"", &data, mode)?;
            let result = Exclusions::new(root, &repo, &[&before])
                .and_then(|mut rules| rules.ignored(Path::new("src/data")));
            assert!(result.is_err());
        }
        fs::write(root.join(".gitignore"), [0xff])?;
        assert!(
            Exclusions::new(root, &repo, &[])
                .and_then(|mut rules| rules.ignored(Path::new("file")))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn linked_excludes_or_parent_directories_are_refused() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let repo = Repository::init_bare(root.join("objects"))?;
        fs::create_dir_all(root.join(".git/info"))?;
        fs::write(root.join("outside"), "private\n")?;
        fs::hard_link(root.join("outside"), root.join(".git/info/exclude"))?;
        assert!(Exclusions::new(root, &repo, &[]).is_err());
        fs::remove_file(root.join(".git/info/exclude"))?;
        fs::create_dir(root.join("elsewhere"))?;
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(root.join("elsewhere"), root.join("src"))?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("elsewhere"), root.join("src"))?;
        let mut rules = Exclusions::new(root, &repo, &[])?;
        assert!(rules.ignored(Path::new("src/data")).is_err());
        Ok(())
    }
}
