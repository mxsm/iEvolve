//! Read the two inputs to a historical evaluation without checking out either tree.
use super::*;
use std::collections::BTreeSet;

const MAX_COMMITS: usize = 256;
const MAX_FILES: usize = 1024;
const MAX_BYTES: usize = 4 * 1024 * 1024;

pub struct CommitFiles {
    /// All eligible files in the selected commit's sole parent.
    pub parent: BTreeMap<String, String>,
    /// Complete new text for each added or modified file, including tests.
    pub changed: BTreeMap<String, String>,
}

#[derive(Default)]
struct Snapshot {
    files: BTreeMap<String, String>,
    inspected: usize,
    bytes: usize,
}

impl Snapshot {
    // Charge the read before decoding. An excluded binary or sensitive file
    // must not allow the next read to exceed the inspection budget.
    fn add(
        &mut self,
        repo: &Repository,
        name: &str,
        id: Oid,
        permitted: &mut impl FnMut(&Path, &[u8]) -> Result<bool>,
    ) -> Result<bool> {
        let size = repo.odb()?.read_header(id)?.0;
        if size > MAX_FILE {
            return Ok(false);
        }
        self.inspected += 1;
        self.bytes += size;
        if self.inspected > MAX_FILES || self.bytes > MAX_BYTES {
            return Err(Error::Invalid);
        }
        let blob = repo.find_blob(id)?;
        let bytes = blob.content();
        if bytes.len() != size {
            return Err(Error::Invalid);
        }
        let Ok(text) = std::str::from_utf8(bytes) else {
            return Ok(false);
        };
        if bytes.contains(&0) || !permitted(Path::new(name), bytes)? {
            return Ok(false);
        }
        self.files.insert(name.to_owned(), text.to_owned());
        Ok(true)
    }
}

fn tree(repo: &Repository, id: Oid) -> Result<Tree<'_>> {
    if repo.odb()?.read_header(id)?.0 > MAX_BYTES {
        return Err(Error::Invalid);
    }
    Ok(repo.find_tree(id)?)
}

type Children = BTreeMap<Vec<u8>, [Option<(i32, Oid)>; 2]>;

// Match raw names and modes before filtering. Even an unsupported path can
// represent a deletion or modification that would invalidate the whole pair.
fn children(
    repo: &Repository,
    old: Option<Oid>,
    new: Oid,
    remaining: &mut usize,
) -> Result<Children> {
    let mut entries = Children::new();
    for (side, id) in [old, Some(new)].into_iter().enumerate() {
        let Some(id) = id else { continue };
        let tree = tree(repo, id)?;
        *remaining = remaining.checked_sub(tree.len()).ok_or(Error::Invalid)?;
        for entry in &tree {
            let name = entry.name_bytes();
            if name.eq_ignore_ascii_case(b".git") {
                return if old == Some(new) {
                    Ok(Children::new())
                } else {
                    Err(Error::Invalid)
                };
            }
            let pair = entries.entry(name.to_vec()).or_default();
            if pair[side]
                .replace((entry.filemode_raw(), entry.id()))
                .is_some()
            {
                return Err(Error::Invalid);
            }
        }
    }
    if old.is_none() && entries.is_empty() {
        return Err(Error::Rejected);
    }
    Ok(entries)
}

/// Share the same complete comparison with private project snapshots.
pub(crate) fn pair(
    repo: &Repository,
    before: &Tree<'_>,
    after: &Tree<'_>,
    mut permitted: impl FnMut(&Path, &[u8]) -> Result<bool>,
) -> Result<CommitFiles> {
    let mut parent = Snapshot::default();
    let mut changed = Snapshot::default();
    let mut remaining = MAX_ENTRIES;
    let mut pending = vec![(String::new(), Some(before.id()), after.id())];
    while let Some((dir, before, after)) = pending.pop() {
        let mut names = BTreeSet::new();
        for (raw, [old, new]) in children(repo, before, after, &mut remaining)? {
            let (mode, id) = new.ok_or(Error::Rejected)?;
            if old.is_some_and(|(prior, _)| prior != mode) {
                return Err(Error::Rejected);
            }
            let edited = old != new;
            let name = std::str::from_utf8(&raw).ok().filter(|name| {
                !name.contains(['/', '\\'])
                    && scan::valid_path(Path::new(name))
                    && dir.len() + name.len() <= 1024
                    && dir.matches('/').count() < 32
            });
            let Some(name) = name else {
                if edited {
                    return Err(Error::Rejected);
                }
                continue;
            };
            if !names.insert(name.to_uppercase()) {
                return Err(Error::Invalid);
            }
            let path = format!("{dir}{name}");
            if mode == 0o040000 {
                pending.push((format!("{path}/"), old.map(|(_, id)| id), id));
                continue;
            }
            if !matches!(mode, 0o100644 | 0o100755) || !permitted(Path::new(&path), &[])? {
                if edited {
                    return Err(Error::Rejected);
                }
                continue;
            }
            if let Some((_, prior)) = old {
                let included = parent.add(repo, &path, prior, &mut permitted)?;
                if edited && !included {
                    return Err(Error::Rejected);
                }
            }
            if edited && !changed.add(repo, &path, id, &mut permitted)? {
                return Err(Error::Rejected);
            }
        }
    }
    Ok(CommitFiles {
        parent: parent.files,
        changed: changed.files,
    })
}

fn checked_commit(repo: &Repository, id: Oid) -> Result<git2::Commit<'_>> {
    if repo.odb()?.read_header(id)?.0 > MAX_FILE {
        return Err(Error::Invalid);
    }
    Ok(repo.find_commit(id)?)
}

/// Read one single-parent commit from the latest 256 first-parent commits.
/// Apply the host's policy to each path first, then to the full text of each
/// eligible version. Only unchanged files may be omitted.
pub fn evaluation_commit(
    project: &Path,
    commit: &str,
    permitted: impl Fn(&Path, &[u8]) -> bool,
) -> Result<CommitFiles> {
    if commit.len() != 40 || !valid_commit(commit) || commit.bytes().any(|b| b.is_ascii_uppercase())
    {
        return Err(Error::Invalid);
    }
    let requested = Oid::from_str(commit)?;
    let root = directory(project)?;
    let mut id = history::head(&root.join(".git"))?.ok_or(Error::Missing)?;
    let repo = history::objects(&root)?;
    for _ in 0..MAX_COMMITS {
        let current = checked_commit(&repo, id)?;
        if id == requested {
            if current.parent_count() != 1 {
                return Err(Error::Invalid);
            }
            let parent = checked_commit(&repo, current.parent_id(0)?)?;
            let before = tree(&repo, parent.tree_id())?;
            let after = tree(&repo, current.tree_id())?;
            let mut rules = ignore::Exclusions::new(&root, &repo, &[&before, &after])?;
            return pair(&repo, &before, &after, |path, bytes| {
                Ok(permitted(path, bytes) && !rules.ignored(path)?)
            });
        }
        if current.parent_count() == 0 {
            break;
        }
        id = current.parent_id(0)?;
    }
    Err(Error::Missing)
}

#[cfg(test)]
mod tests;
