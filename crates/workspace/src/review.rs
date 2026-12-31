//! Read-only review of a Git working tree or committed changes.
#[cfg(feature = "learning")]
pub(crate) mod evaluation;
mod history;
pub use history::head_label;
mod ignore;
#[cfg(feature = "learning")]
mod past;
use crate::{Error, Result, directory, is_link, scan};
#[cfg(feature = "learning")]
pub use evaluation::{CommitFiles, evaluation_commit};
use git2::{Oid, Repository, Tree};
#[cfg(feature = "learning")]
pub use past::{PastChange, past, past_filtered, past_related_filtered};
use std::{
    collections::BTreeMap,
    io::Read,
    path::{Path, PathBuf},
};

const MAX_FILE: usize = 1024 * 1024;
const MAX_PATCHES: usize = 96 * 1024;
const MAX_ENTRIES: usize = 50_000;

#[derive(Debug, Clone, Copy)]
pub enum Target<'a> {
    Working,
    Branch { branch: &'a str, base: &'a str },
    Commit(&'a str),
}

#[derive(Debug)]
pub struct Patch {
    pub path: String,
    pub text: String,
}

#[derive(Debug, Default)]
pub struct ReviewDiff {
    pub patches: Vec<Patch>,
    pub omitted: Vec<String>,
    /// Changed files that the host's policy withholds. Never show their text.
    pub withheld: Vec<String>,
    pub context: Vec<(String, String)>,
}

/// Accept local branch names, including a literal HEAD, without revision syntax.
pub fn valid_branch(name: &str) -> bool {
    name == "HEAD"
        || (name.len() <= 1024 - "refs/heads/".len()
            && !name.starts_with('-')
            && scan::valid_path(Path::new(name))
            && git2::Reference::is_valid_name(&format!("refs/heads/{name}")))
}

/// Check the spelling only. Object lookup still checks the type and uniqueness.
pub fn valid_commit(id: &str) -> bool {
    id == "HEAD" || ((7..=40).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Blob(Oid),
    Working,
    Missing,
    Unsupported,
}

type Files = BTreeMap<PathBuf, Source>;

fn tracked(
    repo: &Repository,
    tree: Option<&Tree<'_>>,
    rules: &mut ignore::Exclusions<'_>,
) -> Result<Files> {
    let mut files = Files::new();
    let Some(root) = tree else { return Ok(files) };
    let mut stack = vec![(PathBuf::new(), root.id())];
    let mut count = 0;
    while let Some((dir, id)) = stack.pop() {
        let tree = repo.find_tree(id)?;
        for entry in &tree {
            count += 1;
            if count > MAX_ENTRIES {
                return Err(Error::Invalid);
            }
            let name = entry.name()?;
            if !dir.as_os_str().is_empty() && name.eq_ignore_ascii_case(".git") {
                rules.exclude_repo(&dir);
                break;
            }
            if name.contains(['/', '\\']) || !scan::valid_path(Path::new(name)) {
                continue;
            }
            let path = dir.join(name);
            if path.as_os_str().len() > 4096 {
                return Err(Error::Invalid);
            }
            let file = match entry.filemode_raw() {
                0o040000 => {
                    stack.push((path, entry.id()));
                    continue;
                }
                0o160000 => {
                    rules.exclude_repo(&path);
                    continue;
                }
                0o100644 | 0o100755 => Source::Blob(entry.id()),
                _ => Source::Unsupported,
            };
            if files.insert(path, file).is_some() {
                return Err(Error::Invalid);
            }
        }
    }
    Ok(files)
}

fn working(project: &Path, rules: &mut ignore::Exclusions<'_>) -> Result<Files> {
    let mut files = Files::new();
    let mut dirs = vec![PathBuf::new()];
    let mut count = 0;
    while let Some(dir) = dirs.pop() {
        let absolute = project.join(&dir);
        if is_link(&absolute.symlink_metadata()?) {
            return Err(Error::Changed);
        }
        for entry in std::fs::read_dir(absolute)? {
            count += 1;
            if count > MAX_ENTRIES {
                return Err(Error::Invalid);
            }
            let entry = entry?;
            let path = dir.join(entry.file_name());
            if !scan::valid_path(&path) {
                continue;
            }
            let meta = entry.metadata()?;
            if is_link(&meta) || (!meta.is_dir() && !meta.is_file()) {
                files.insert(path, Source::Unsupported);
            } else if meta.is_dir() {
                if !rules.ignored_directory(&path)? {
                    dirs.push(path)
                }
            } else {
                files.insert(path, Source::Working);
            }
        }
    }
    Ok(files)
}

fn content(
    source: Source,
    path: &Path,
    project: &Path,
    repo: &Repository,
) -> Result<Option<Vec<u8>>> {
    let data = match source {
        Source::Missing => Vec::new(),
        Source::Unsupported => return Ok(None),
        Source::Blob(oid) => {
            if repo.odb()?.read_header(oid)?.0 > MAX_FILE {
                return Ok(None);
            }
            repo.find_blob(oid)?.content().to_vec()
        }
        Source::Working => {
            let mut data = Vec::new();
            ignore::open(project, path)?
                .take((MAX_FILE + 1) as u64)
                .read_to_end(&mut data)?;
            data
        }
    };
    Ok(
        (data.len() <= MAX_FILE && !data.contains(&0) && std::str::from_utf8(&data).is_ok())
            .then_some(data),
    )
}

/// Git can check out LF blobs with CRLF line endings. The repository settings
/// stay unread, so undo this conversion only if the committed text has no CRLF.
fn unix_lines(committed: &[u8], mut working: Vec<u8>) -> Vec<u8> {
    let crlf = |data: &[u8]| data.windows(2).any(|pair| pair == b"\r\n");
    if crlf(&working) && !crlf(committed) {
        let mut previous = 0;
        for i in 0..working.len() {
            if working[i] == b'\n' && previous > 0 && working[previous - 1] == b'\r' {
                previous -= 1;
            }
            working[previous] = working[i];
            previous += 1;
        }
        working.truncate(previous);
    }
    working
}

/// Compare a binary or oversized file with its blob without loading other files.
fn same_blob(old: Source, new: Source, path: &Path, project: &Path, repo: &Repository) -> bool {
    const LIMIT: u64 = 64 * 1024 * 1024;
    let (Source::Blob(oid), Source::Working) = (old, new) else {
        return false;
    };
    let compare = || -> Result<bool> {
        let size = repo.odb()?.read_header(oid)?.0 as u64;
        let file = ignore::open(project, path)?;
        if size > LIMIT || file.metadata()?.len() != size {
            return Ok(false);
        }
        let mut data = Vec::new();
        file.take(size + 1).read_to_end(&mut data)?;
        Ok(Oid::hash_object(git2::ObjectType::Blob, &data)? == oid)
    };
    compare().unwrap_or(false)
}

/// Compare without checkout, filters or an index refresh. The host supplies
/// the same sensitivity policy for names, deleted text and new text.
pub fn read(
    project: &Path,
    target: Target<'_>,
    permitted: impl Fn(&Path, &[u8]) -> bool,
) -> Result<ReviewDiff> {
    read_with_context(project, target, permitted, vec![])
}

/// Apply the same revision and worktree exclusions to project instructions.
pub fn read_with_context(
    project: &Path,
    target: Target<'_>,
    permitted: impl Fn(&Path, &[u8]) -> bool,
    notes: Vec<(String, String)>,
) -> Result<ReviewDiff> {
    read_with_context_filtered(project, target, permitted, notes, |_| true)
}

/// For an explicit history request, check each resolved commit ID before
/// opening the compared trees. A working-tree review has no such request.
pub fn read_with_context_filtered(
    project: &Path,
    target: Target<'_>,
    permitted: impl Fn(&Path, &[u8]) -> bool,
    notes: Vec<(String, String)>,
    revision: impl FnMut(&str) -> bool,
) -> Result<ReviewDiff> {
    let project = directory(project)?;
    let repo = history::objects(&project)?;
    let (base, tip) = history::trees(&project, &repo, target, revision)?;
    let trees = base.iter().chain(&tip).collect::<Vec<_>>();
    let mut exclusions = ignore::Exclusions::new(&project, &repo, &trees)?;
    let before = tracked(&repo, base.as_ref(), &mut exclusions)?;
    let mut after = if matches!(target, Target::Working) {
        working(&project, &mut exclusions)?
    } else {
        tracked(&repo, tip.as_ref(), &mut exclusions)?
    };
    for path in before.keys() {
        after.entry(path.clone()).or_insert(Source::Missing);
    }
    if after.len() > MAX_ENTRIES {
        return Err(Error::Invalid);
    }
    let mut result = ReviewDiff::default();
    for (name, text) in notes {
        let path = Path::new(&name);
        if scan::valid_path(path)
            && permitted(path, &[])
            && !exclusions.ignored(path)?
            && permitted(path, text.as_bytes())
        {
            result.context.push((name, text));
        }
    }
    let mut remaining = MAX_PATCHES;
    for (path, new) in after {
        let old = before.get(&path).copied().unwrap_or(Source::Missing);
        if old == new {
            continue;
        }
        // A protected file may be unreadable or linked. Report it by name
        // instead of stopping the review of everything else.
        let visible = permitted(&path, &[]);
        match exclusions.ignored(&path) {
            Ok(true) => continue,
            Err(e) if visible => return Err(e),
            _ => {}
        }
        let name = path.to_str().ok_or(Error::Invalid)?.replace('\\', "/");
        let load = |source| match content(source, &path, &project, &repo) {
            Err(_) if !visible => Ok(None),
            result => result,
        };
        let a = load(old)?;
        let mut b = load(new)?;
        if let (Some(a), Some(text), Source::Working) = (&a, &mut b, new) {
            *text = unix_lines(a, std::mem::take(text));
        }
        let unchanged = match (&a, &b) {
            (Some(a), Some(b)) => a == b && old != Source::Missing && new != Source::Missing,
            _ => same_blob(old, new, &path, &project, &repo),
        };
        if unchanged {
            continue;
        }
        if !visible || a.iter().chain(&b).any(|data| !permitted(&path, data)) {
            result.withheld.push(name);
            continue;
        }
        let (Some(a), Some(b)) = (a, b) else {
            result.omitted.push(name);
            continue;
        };
        let label = Path::new(&name);
        let mut diff = git2::Patch::from_buffers(&a, Some(label), &b, Some(label), None)?;
        let data = diff.to_buf()?;
        let text = match data.as_str() {
            Ok("") if new == Source::Missing => "Deleted empty file",
            Ok("") => "Added empty file",
            Ok(text) => text,
            Err(_) => {
                result.omitted.push(name);
                continue;
            }
        };
        if let Some(left) = remaining.checked_sub(text.len() + name.len()) {
            remaining = left;
            result.patches.push(Patch {
                path: name,
                text: text.into(),
            });
        } else {
            result.omitted.push(name);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod limits;
#[cfg(test)]
mod tests;
