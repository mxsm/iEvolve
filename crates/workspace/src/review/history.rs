//! Read object data and simple local refs only. Never open the project's
//! repository configuration, index, attributes, hooks or working-tree filters.
use super::{Error, Result, Target, valid_branch, valid_commit};
use crate::is_link;
use git2::{Odb, Oid, Repository, Tree};
use std::{
    fs,
    io::{self, Read},
    path::Path,
};

fn checked_dir(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() || is_link(&meta) {
        return Err(Error::Invalid);
    }
    Ok(())
}

pub(super) fn objects(root: &Path) -> Result<Repository> {
    let git = root.join(".git");
    checked_dir(&git)?;
    let objects = git.join("objects");
    checked_dir(&objects)?;
    // libgit2 follows alternates and filesystem links. Reject both before
    // attaching the one local object directory to a read-only database.
    let mut pending = vec![objects.clone()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let meta = entry.metadata()?;
            if is_link(&meta) || entry.file_name().eq_ignore_ascii_case("alternates") {
                return Err(Error::Invalid);
            }
            if meta.is_dir() {
                pending.push(entry.path());
            } else if !meta.is_file() {
                return Err(Error::Invalid);
            }
        }
    }
    let odb = Odb::new()?;
    odb.add_disk_alternate(objects.to_str().ok_or(Error::Invalid)?)?;
    Ok(Repository::from_odb(odb)?)
}

fn metadata(git: &Path, name: &str, limit: u64) -> Result<Option<String>> {
    let file = match super::ignore::open(git, Path::new(name)) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut value = String::new();
    file.take(limit + 1).read_to_string(&mut value)?;
    if value.len() as u64 > limit {
        return Err(Error::Invalid);
    }
    Ok(Some(value))
}

/// A label for the working folder. Read only a local HEAD through the same
/// pinned, no-link path as history reviews. Never follow a gitdir indirection.
pub fn head_label(root: &Path) -> Option<String> {
    let root = crate::directory(root).ok()?;
    let raw = metadata(&root, ".git/HEAD", 2048).ok()??;
    let value = raw.trim_end_matches(['\r', '\n']);
    if let Some(name) = value.strip_prefix("ref: refs/heads/") {
        return valid_branch(name).then(|| name.to_owned());
    }
    full_id(value)
        .ok()
        .map(|id| format!("#{}", &id.to_string()[..8]))
}

fn full_id(text: &str) -> Result<Oid> {
    if text.len() != 40 || !valid_commit(text) {
        return Err(Error::Invalid);
    }
    Ok(Oid::from_str(text)?)
}

fn reference(git: &Path, name: &str) -> Result<Option<Oid>> {
    if !name.strip_prefix("refs/heads/").is_some_and(valid_branch) {
        return Err(Error::Invalid);
    }
    if let Some(loose) = metadata(git, name, 64)? {
        return full_id(loose.trim()).map(Some);
    }
    if let Some(packed) = metadata(git, "packed-refs", 8 * 1024 * 1024)? {
        for line in packed.lines() {
            if let Some((oid, key)) = line.split_once(' ')
                && key == name
            {
                return full_id(oid).map(Some);
            }
        }
    }
    Ok(None)
}

pub(super) fn head(git: &Path) -> Result<Option<Oid>> {
    let raw = metadata(git, "HEAD", 2048)?.ok_or(Error::Invalid)?;
    match raw.trim().strip_prefix("ref: ") {
        Some(name) => reference(git, name),
        None => full_id(raw.trim()).map(Some),
    }
}

pub(super) fn trees<'a>(
    root: &Path,
    repo: &'a Repository,
    target: Target<'_>,
    mut permitted: impl FnMut(&str) -> bool,
) -> Result<(Option<Tree<'a>>, Option<Tree<'a>>)> {
    let git = root.join(".git");
    let tree = |oid| repo.find_commit(oid)?.tree();
    let mut check = |id: Oid| {
        permitted(&id.to_string())
            .then_some(())
            .ok_or(Error::Rejected)
    };
    let resolve = |name: &str| -> Result<Oid> {
        if name == "HEAD" {
            head(&git)?
        } else {
            reference(&git, &format!("refs/heads/{name}"))?
        }
        .ok_or(Error::Missing)
    };
    match target {
        Target::Working => Ok((head(&git)?.map(tree).transpose()?, None)),
        Target::Branch { branch, base } => {
            let tip = resolve(branch)?;
            let base = resolve(base)?;
            check(tip)?;
            check(base)?;
            let common = repo.merge_base(tip, base)?;
            if common != tip && common != base {
                check(common)?;
            }
            Ok((Some(tree(common)?), Some(tree(tip)?)))
        }
        Target::Commit(id) => {
            if !valid_commit(id) {
                return Err(Error::Invalid);
            }
            let oid = if id == "HEAD" {
                resolve(id)?
            } else {
                repo.odb()?.exists_prefix(Oid::from_str(id)?, id.len())?
            };
            check(oid)?;
            let commit = repo.find_commit(oid)?;
            let before = if commit.parent_count() == 0 {
                None
            } else {
                let parent = commit.parent_id(0)?;
                check(parent)?;
                Some(tree(parent)?)
            };
            Ok((before, Some(commit.tree()?)))
        }
    }
}

#[cfg(test)]
mod label_tests {
    use super::*;

    #[test]
    fn head_label_skips_links_gitdir_files_and_invalid_refs() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let git = root.join(".git");
        fs::write(&git, "gitdir: ../elsewhere")?;
        assert!(head_label(root).is_none());
        fs::remove_file(&git)?;
        fs::create_dir(&git)?;
        let file = git.join("HEAD");
        for malformed in [
            "ref: refs/remotes/origin/topic",
            "ref: refs/heads/../../hidden",
            "not a ref",
            "ref: refs/heads/a\nextra",
        ] {
            fs::write(&file, malformed)?;
            assert!(head_label(root).is_none());
        }
        fs::write(&file, "ref: refs/heads/work/新会话\r\n")?;
        assert_eq!(head_label(root).as_deref(), Some("work/新会话"));
        fs::write(&file, "0123456789abcdef0123456789abcdef01234567\n")?;
        assert_eq!(head_label(root).as_deref(), Some("#01234567"));
        fs::hard_link(&file, root.join("copy"))?;
        assert!(head_label(root).is_none());
        Ok(())
    }
}
