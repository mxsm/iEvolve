use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use git2::{ObjectType, Oid, Repository, RepositoryInitOptions, Signature};

use crate::{ATTRIBUTES, Error, Result, scan::valid_path, set_executable};

pub(super) fn create(
    source: &Repository,
    commit: Oid,
    dest: &Path,
    allow: impl Fn(&Path, &[u8]) -> bool,
) -> Result<()> {
    let parent = dest.parent().ok_or(Error::Invalid)?;
    let mut builder = tempfile::Builder::new();
    builder.prefix(".ievolve-copy-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let stage = builder.tempdir_in(parent)?;
    let files = builder.tempdir_in(stage.path())?;

    // Never expose the Git handle to the working files or reopen a copy.
    let private = stage.path().join("private");
    let target = Repository::init_opts(
        &private,
        RepositoryInitOptions::new()
            .external_template(false)
            .no_reinit(true)
            .initial_head("main")?,
    )?;
    populate(source, commit, &target, files.path(), allow)?;
    drop(target);
    publish(&private.join(".git"), &files.path().join(".git"))?;
    publish(files.path(), dest)
}

fn populate(
    source: &Repository,
    commit: Oid,
    target: &Repository,
    files: &Path,
    allow: impl Fn(&Path, &[u8]) -> bool,
) -> Result<()> {
    let root = source.find_commit(commit)?.tree_id();
    let from = source.odb()?;
    let to = target.odb()?;
    let mut pending = vec![(PathBuf::new(), root)];
    while let Some((dir, id)) = pending.pop() {
        let raw = from.read(id)?;
        if raw.kind() != ObjectType::Tree || to.write(ObjectType::Tree, raw.data())? != id {
            return Err(Error::Invalid);
        }
        for entry in source.find_tree(id)?.iter() {
            let name = entry.name()?;
            let relative = dir.join(name);
            if name.contains(['/', '\\']) || !valid_path(&relative) {
                return Err(Error::Invalid);
            }
            let path = files.join(&relative);
            match entry.filemode_raw() {
                0o040000 => {
                    fs::create_dir(path)?;
                    pending.push((relative, entry.id()));
                }
                mode @ (0o100644 | 0o100755) => {
                    let blob = source.find_blob(entry.id())?;
                    if !allow(&relative, blob.content()) {
                        return Err(Error::Rejected);
                    }
                    if to.write(ObjectType::Blob, blob.content())? != entry.id() {
                        return Err(Error::Invalid);
                    }
                    fs::File::create_new(&path)?.write_all(blob.content())?;
                    set_executable(&path, mode == 0o100755)?;
                }
                _ => return Err(Error::Invalid),
            }
        }
    }

    let info = target.path().join("info");
    fs::create_dir_all(&info)?;
    fs::File::create_new(info.join("attributes"))?.write_all(ATTRIBUTES.as_bytes())?;
    let tree = target.find_tree(root)?;
    let author = Signature::now("Snapshot", "snapshot@example.invalid")?;
    target.commit(Some("HEAD"), &author, &author, "Snapshot", &tree, &[])?;
    let mut index = target.index()?;
    index.read_tree(&tree)?;
    index.write()?;
    Ok(())
}

// Plain rename can silently replace an existing empty directory.
#[cfg(target_os = "linux")]
fn publish(files: &Path, dest: &Path) -> Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, files, CWD, dest, RenameFlags::NOREPLACE).map_err(std::io::Error::from)?;
    Ok(())
}

#[cfg(windows)]
fn publish(files: &Path, dest: &Path) -> Result<()> {
    // On Windows this uses MoveFileExW without MOVEFILE_REPLACE_EXISTING.
    // The parent TempDir owns cleanup of the staging tree on failure.
    let mut path = tempfile::TempPath::try_from_path(files)?;
    path.disable_cleanup(true);
    path.persist_noclobber(dest).map_err(|err| err.error)?;
    Ok(())
}

#[cfg(not(any(windows, target_os = "linux")))]
fn publish(_files: &Path, _dest: &Path) -> Result<()> {
    Err(Error::Io(std::io::ErrorKind::Unsupported.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RAW: &[u8] = b"first\r\nsecond\nlast\r\0\xff";
    const FILE: &str = "nested/文本";

    #[test]
    fn checked_copy_inspects_historical_blobs_and_never_publishes_a_partial_tree() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("project");
        let target = temp.path().join("copy");
        fs::create_dir(&source)?;
        fs::write(source.join("a"), b"permitted")?;
        fs::write(source.join("z"), RAW)?;
        let mut workspace = crate::Workspace::open(&source, &temp.path().join("shadow"))?;
        let snapshot = workspace.snapshot()?;
        fs::write(source.join("z"), b"replacement")?;
        assert!(
            workspace
                .copy_checked(snapshot, &target, |_, bytes| bytes != RAW)
                .is_err()
        );
        assert!(!target.exists());
        workspace.copy_checked(snapshot, &target, |path, bytes| {
            path != Path::new("z") || bytes == RAW
        })?;
        assert_eq!(fs::read(target.join("z"))?, RAW);
        Ok(())
    }

    fn fixture(root: &Path, mode: i32) -> Result<(Repository, Oid, Oid)> {
        let repo = Repository::init_opts(
            root.join("source"),
            RepositoryInitOptions::new()
                .bare(true)
                .external_template(false)
                .no_reinit(true),
        )?;
        let author = Signature::now("Fixture", "fixture@example.invalid")?;
        let old = repo.blob(b"private history")?;
        let previous = {
            let mut builder = repo.treebuilder(None)?;
            builder.insert("previous", old, 0o100644)?;
            repo.commit(
                None,
                &author,
                &author,
                "previous",
                &repo.find_tree(builder.write()?)?,
                &[],
            )?
        };
        let commit = {
            let mut nested = repo.treebuilder(None)?;
            nested.insert("文本", repo.blob(RAW)?, mode)?;
            let mut tree = repo.treebuilder(None)?;
            tree.insert("nested", nested.write()?, 0o040000)?;
            repo.commit(
                None,
                &author,
                &author,
                "snapshot",
                &repo.find_tree(tree.write()?)?,
                &[&repo.find_commit(previous)?],
            )?
        };
        fs::create_dir_all(repo.path().join("hooks"))?;
        fs::write(repo.path().join("hooks/pre-commit"), b"source-only")?;
        Ok((repo, commit, old))
    }

    #[test]
    fn staging_contains_only_the_selected_tree_and_one_new_commit() -> Result<()> {
        let root = tempfile::tempdir()?;
        let (source, commit, old) = fixture(root.path(), 0o100755)?;
        let files = root.path().join("files");
        fs::create_dir(&files)?;
        let target = Repository::init_opts(
            root.path().join("private"),
            RepositoryInitOptions::new()
                .external_template(false)
                .no_reinit(true),
        )?;
        populate(&source, commit, &target, &files, |_, _| true)?;
        let head = target.head()?.peel_to_commit()?;
        assert_eq!(head.parent_count(), 0);
        assert_eq!(head.tree_id(), source.find_commit(commit)?.tree_id());
        assert!(!target.odb()?.exists(commit));
        assert!(!target.odb()?.exists(old));
        assert!(!target.path().join("objects/info/alternates").try_exists()?);
        assert!(!target.path().join("hooks/pre-commit").try_exists()?);
        assert_eq!(target.remotes()?.len(), 0);
        assert!(target.path().join("index").is_file());
        assert_eq!(
            fs::read_to_string(target.path().join("info/attributes"))?,
            crate::ATTRIBUTES
        );
        let entry = target
            .index()?
            .get_path(Path::new(FILE), 0)
            .ok_or(Error::Missing)?;
        assert_eq!(entry.mode, 0o100755);
        assert_eq!(target.find_blob(entry.id)?.content(), RAW);
        assert_eq!(fs::read(files.join(FILE))?, RAW);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_ne!(
                fs::metadata(files.join(FILE))?.permissions().mode() & 0o100,
                0
            );
        }
        Ok(())
    }

    #[test]
    fn publishes_files_and_metadata_without_opening_the_published_repository() -> Result<()> {
        let root = tempfile::tempdir()?;
        let (source, commit, _) = fixture(root.path(), 0o100644)?;
        let dest = root.path().canonicalize()?.join("copy");
        create(&source, commit, &dest, |_, _| true)?;
        assert_eq!(fs::read(dest.join(FILE))?, RAW);
        assert!(dest.join(".git").is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&dest)?.permissions().mode() & 0o077, 0);
            assert_eq!(
                fs::metadata(dest.join(FILE))?.permissions().mode() & 0o111,
                0
            );
        }
        fs::write(dest.join(FILE), b"preserve")?;
        assert!(create(&source, commit, &dest, |_, _| true).is_err());
        assert_eq!(fs::read(dest.join(FILE))?, b"preserve");
        Ok(())
    }

    #[test]
    fn rejects_link_entries_without_publishing_partial_data() -> Result<()> {
        let root = tempfile::tempdir()?;
        let (source, commit, _) = fixture(root.path(), 0o120000)?;
        let dest = root.path().join("copy");
        assert!(create(&source, commit, &dest, |_, _| true).is_err());
        assert!(!dest.try_exists()?);
        Ok(())
    }

    #[test]
    fn publication_does_not_replace_even_an_empty_destination() -> Result<()> {
        let root = tempfile::tempdir()?;
        let files = root.path().join("files");
        let dest = root.path().join("dest");
        fs::create_dir(&files)?;
        fs::create_dir(&dest)?;
        assert!(publish(&files, &dest).is_err());
        assert!(files.is_dir());
        assert!(dest.is_dir());
        Ok(())
    }
}
