//! Read object data and simple local refs only. Never open the project's
//! repository configuration, index, attributes, hooks or working-tree filters.
use super::{Error, Result, Target};
use crate::{is_link, scan};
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

fn full_id(text: &str) -> Result<Oid> {
    if text.len() != 40 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::Invalid);
    }
    Ok(Oid::from_str(text)?)
}

fn reference(git: &Path, name: &str) -> Result<Option<Oid>> {
    if name.len() > 1024
        || !name.starts_with("refs/heads/")
        || !scan::valid_path(Path::new(name))
        || !git2::Reference::is_valid_name(name)
    {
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

fn head(git: &Path) -> Result<Option<Oid>> {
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
) -> Result<(Option<Tree<'a>>, Option<Tree<'a>>)> {
    let git = root.join(".git");
    let tree = |oid| repo.find_commit(oid)?.tree();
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
            Ok((
                Some(tree(repo.merge_base(tip, resolve(base)?)?)?),
                Some(tree(tip)?),
            ))
        }
        Target::Commit(id) => {
            let oid = if id == "HEAD" {
                resolve(id)?
            } else {
                if !(7..=40).contains(&id.len()) || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(Error::Invalid);
                }
                repo.odb()?.exists_prefix(Oid::from_str(id)?, id.len())?
            };
            let commit = repo.find_commit(oid)?;
            let before = if commit.parent_count() == 0 {
                None
            } else {
                Some(commit.parent(0)?.tree()?)
            };
            Ok((before, Some(commit.tree()?)))
        }
    }
}
