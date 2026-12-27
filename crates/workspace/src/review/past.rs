//! A local trigger trial needs the commit ID and two flags, never a patch.
use super::*;

#[derive(Debug, PartialEq, Eq)]
pub struct PastChange {
    pub commit: String,
    pub touched: bool,
    pub cosmetic: bool,
}

// One revision is decoded once, even though it participates in two comparisons.
// As in review, either revision or the worktree can exclude the entire pair.
fn version(
    project: &Path,
    repo: &Repository,
    path: &Path,
    commit: &git2::Commit<'_>,
) -> Result<Option<Source>> {
    let tree = commit.tree()?;
    let mut rules = ignore::Exclusions::new(project, repo, &[&tree])?;
    let files = tracked(repo, Some(&tree), &mut rules)?;
    if path.ancestors().skip(1).any(|dir| files.contains_key(dir)) || rules.ignored(path)? {
        return Ok(None);
    }
    let source = files.get(path).copied().unwrap_or(Source::Missing);
    Ok((source != Source::Unsupported).then_some(source))
}

// A conservative hint, never a verdict. Preserve whitespace inside code and
// Python indentation. Avoid guessing about continuations or multiline literals.
fn cosmetic(path: &Path, before: &str, after: &str) -> bool {
    let suffix = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let comment = match suffix.as_str() {
        "py" | "rb" => "#",
        "sql" => "--",
        _ => "//",
    };
    if [before, after].iter().any(|s| {
        s.contains("/*")
            || s.contains('`')
            || s.contains("'''")
            || s.lines().any(|line| {
                line.trim_end().ends_with('\\') || !line.matches('"').count().is_multiple_of(2)
            })
    }) {
        return false;
    }
    let keep = |line: &str| {
        let trimmed = line.trim();
        !trimmed.is_empty()
            && (!trimmed.starts_with(comment)
                || trimmed.starts_with("#!")
                || trimmed.starts_with("///")
                || trimmed.starts_with("//!"))
    };
    let trim: fn(&str) -> &str = if suffix == "py" {
        str::trim_end
    } else {
        str::trim
    };
    before
        .lines()
        .filter(|s| keep(s))
        .map(trim)
        .eq(after.lines().filter(|s| keep(s)).map(trim))
}

/// Inspect the latest twenty first-parent commits, newest first. Omitted
/// comparisons consume a slot so exclusions cannot extend the scan.
pub fn past(project: &Path, path: &str) -> Result<Vec<PastChange>> {
    past_filtered(project, path, |_| Ok(true))
}

/// Check a revision once before reading any tree or ignore data. Reuse the
/// decision for the adjacent pair and discard the entire scan on error.
pub fn past_filtered(
    project: &Path,
    path: &str,
    mut permitted: impl FnMut(&str) -> Result<bool>,
) -> Result<Vec<PastChange>> {
    if path.len() > 256
        || path.contains(['\\', '*', '?', '[', ']', '{', '}'])
        || !scan::valid_path(Path::new(path))
    {
        return Err(Error::Invalid);
    }
    let path = Path::new(path);
    let root = directory(project)?;
    let repo = history::objects(&root)?;
    let Some(head) = history::head(&root.join(".git"))? else {
        return Ok(Vec::new());
    };
    let mut inspect = |commit: &git2::Commit<'_>| {
        if permitted(&commit.id().to_string())? {
            version(&root, &repo, path, commit)
        } else {
            Ok(None)
        }
    };
    let mut tip = repo.find_commit(head)?;
    let mut after = inspect(&tip)?;
    let mut result = vec![];
    for _ in 0..20 {
        let parent = if tip.parent_count() == 0 {
            None
        } else {
            match tip.parent(0) {
                Ok(commit) => Some(commit),
                // A shallow boundary is not the initial creation of a file.
                Err(e) if e.code() == git2::ErrorCode::NotFound => break,
                Err(e) => return Err(e.into()),
            }
        };
        let before = match &parent {
            Some(commit) => inspect(commit)?,
            None => Some(Source::Missing),
        };
        let read = |s| content(s, path, &root, &repo);
        if let (Some(old), Some(new)) = (before, after)
            && let (Some(a), Some(b)) = (read(old)?, read(new)?)
        {
            let touched = old != new;
            result.push(PastChange {
                commit: tip.id().to_string(),
                touched,
                cosmetic: touched
                    && a != b
                    && cosmetic(
                        path,
                        std::str::from_utf8(&a).map_err(|_| Error::Invalid)?,
                        std::str::from_utf8(&b).map_err(|_| Error::Invalid)?,
                    ),
            });
        }
        let Some(next) = parent else { break };
        tip = next;
        after = before;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::tests::{commit, fixture, snapshot, traps};
    use std::fs;

    fn row(id: Oid, touched: bool, cosmetic: bool) -> PastChange {
        PastChange {
            commit: id.to_string(),
            touched,
            cosmetic,
        }
    }

    #[test]
    fn compares_only_the_first_parent_and_never_uses_worktree_code_or_helpers() -> Result<()> {
        let (dir, repo) = fixture()?;
        let root = dir.path();
        assert!(past(root, "main.rs")?.is_empty());
        let base = commit(&repo, &[], &[("main.rs", "fn main() {}\n")])?;
        let side = commit(&repo, &[base], &[("main.rs", "fn disabled() {}\n")])?;
        let comment = commit(&repo, &[base], &[("main.rs", "// entry\nfn main() {}\n")])?;
        let space = commit(
            &repo,
            &[comment],
            &[("main.rs", "// entry\n\n  fn main() {}  \n")],
        )?;
        let code = commit(&repo, &[space], &[("main.rs", "fn changed() {}\n")])?;
        let merge = commit(
            &repo,
            &[code, side],
            &[("main.rs", "fn changed() {}\n"), ("other", "merge")],
        )?;
        repo.reference("refs/heads/main", merge, false, "fixture")?;
        fs::write(root.join("main.rs"), "uncommitted")?;
        traps(&repo)?;
        let before = snapshot(root)?;
        assert_eq!(
            past(root, "main.rs")?,
            [
                row(merge, false, false),
                row(code, true, false),
                row(space, true, true),
                row(comment, true, true),
                row(base, true, false),
            ]
        );
        assert!(
            past(root, "never.rs")?
                .iter()
                .all(|c| !c.touched && !c.cosmetic)
        );
        assert_eq!(before, snapshot(root)?);
        Ok(())
    }

    #[test]
    fn changed_code_and_indentation_sensitive_lines_are_not_cosmetic() -> Result<()> {
        let (dir, repo) = fixture()?;
        let base = commit(
            &repo,
            &[],
            &[("x.py", "if ok:\n    save()\n"), ("x.js", "name = 'a b'")],
        )?;
        let next = commit(
            &repo,
            &[base],
            &[("x.py", "if ok:\nsave()\n"), ("x.js", "name = 'ab'")],
        )?;
        repo.reference("refs/heads/main", next, false, "fixture")?;
        for path in ["x.py", "x.js"] {
            assert_eq!(past(dir.path(), path)?[0], row(next, true, false));
        }
        Ok(())
    }

    #[test]
    fn hidden_and_unknown_comparisons_are_not_counted_as_misses() -> Result<()> {
        let (dir, repo) = fixture()?;
        let root = dir.path();
        let first = commit(&repo, &[], &[("file.js", "before")])?;
        let hidden = commit(
            &repo,
            &[first],
            &[(".gitignore", "file.js\n"), ("file.js", "hidden")],
        )?;
        let public = commit(&repo, &[hidden], &[("file.js", "public")])?;
        let binary = commit(&repo, &[public], &[("file.js", "a\0b")])?;
        let text = commit(&repo, &[binary], &[("file.js", "text")])?;
        let deleted = commit(&repo, &[text], &[("other", "change")])?;
        repo.reference("refs/heads/main", deleted, false, "fixture")?;
        assert_eq!(
            past(root, "file.js")?,
            [row(deleted, true, false), row(first, true, false)]
        );
        fs::write(root.join(".gitignore"), "file.js\n")?;
        assert!(past(root, "file.js")?.is_empty());
        fs::write(root.join(".gitignore"), "")?;
        fs::create_dir_all(repo.path().join("info"))?;
        fs::write(repo.path().join("info/exclude"), "file.js\n")?;
        assert!(past(root, "file.js")?.is_empty());
        for path in [
            "../file.js",
            "/file.js",
            ".git/config",
            ".env",
            "src\\file.js",
            "*.js",
        ] {
            assert!(past(root, path).is_err());
        }
        Ok(())
    }

    #[test]
    fn excluded_revisions_never_supply_blobs_to_either_comparison() -> Result<()> {
        let (dir, repo) = fixture()?;
        let base = commit(&repo, &[], &[("x.rs", "base")])?;
        let held = commit(&repo, &[base], &[("x.rs", "held"), (".gitignore", "\0")])?;
        let child = commit(&repo, &[held], &[("x.rs", "child")])?;
        let tip = commit(&repo, &[child], &[("x.rs", "tip")])?;
        repo.reference("refs/heads/main", tip, false, "fixture")?;
        // Even loading the reserved revision's ignore rules would fail.
        assert!(past(dir.path(), "x.rs").is_err());
        let blocked = held.to_string();
        let mut seen = vec![];
        let changes = past_filtered(dir.path(), "x.rs", |id| {
            seen.push(id.to_string());
            Ok(id != blocked)
        })?;
        assert_eq!(seen, [tip, child, held, base].map(|id| id.to_string()));
        assert_eq!(changes, [row(tip, true, false), row(base, true, false)]);
        assert!(matches!(
            past_filtered(dir.path(), "x.rs", |id| {
                if id == blocked {
                    return Err(Error::Rejected);
                }
                Ok(true)
            }),
            Err(Error::Rejected)
        ));
        Ok(())
    }

    #[test]
    fn the_twenty_commit_limit_applies_before_filtering() -> Result<()> {
        let (dir, repo) = fixture()?;
        let mut ids = vec![];
        for i in 0..24 {
            let text = i.to_string();
            let files = [("x.rs", text.as_str()), (".gitignore", "x.rs\n")];
            let id = commit(
                &repo,
                &ids[ids.len().saturating_sub(1)..],
                &files[..if i == 23 { 2 } else { 1 }],
            )?;
            ids.push(id);
        }
        repo.reference("refs/heads/main", ids[23], false, "fixture")?;
        let expected = ids[4..23]
            .iter()
            .rev()
            .map(|id| row(*id, true, false))
            .collect::<Vec<_>>();
        assert_eq!(past(dir.path(), "x.rs")?, expected);
        let reserved = [ids[3], ids[19]].map(|id| id.to_string());
        let changes = past_filtered(dir.path(), "x.rs", |id| {
            Ok(!reserved.iter().any(|key| key == id))
        })?;
        assert_eq!(
            changes,
            ids[5..23]
                .iter()
                .rev()
                .filter(|&&id| id != ids[19] && id != ids[20])
                .map(|&id| row(id, true, false))
                .collect::<Vec<_>>()
        );
        Ok(())
    }
}
