//! A local trigger trial needs the commit ID and two flags, never a patch.
use super::*;

#[derive(Debug, PartialEq, Eq)]
pub struct PastChange {
    pub commit: String,
    pub touched: bool,
    pub cosmetic: bool,
}

enum Selection<'a> {
    File(&'a Path),
    Related {
        directory: &'a str,
        suffix: &'a str,
        permitted_path: &'a dyn Fn(&str) -> bool,
    },
}

impl Selection<'_> {
    fn paths(&self, before: &Files, after: &Files) -> Result<Option<Vec<PathBuf>>> {
        let (directory, suffix, permitted_path) = match self {
            Self::File(path) => return Ok(Some(vec![path.to_path_buf()])),
            Self::Related {
                directory,
                suffix,
                permitted_path,
            } => (directory, suffix, permitted_path),
        };
        let same = |a: &str, b: &str| a == b || (cfg!(windows) && a.eq_ignore_ascii_case(b));
        let added = after.keys().filter(|p| !before.contains_key(*p));
        let mut paths = Vec::new();
        for path in before.keys().chain(added) {
            if !path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|s| same(s, suffix))
                || before.get(path) == after.get(path)
            {
                continue;
            }
            let name = path.to_str().ok_or(Error::Invalid)?.replace('\\', "/");
            let parent = name.rsplit_once('/').map_or("", |(dir, _)| dir);
            if !same(parent, directory) {
                continue;
            }
            if !permitted_path(&name) {
                return Ok(None);
            }
            // Bound the number of blob pairs before opening any of them.
            if paths.len() == 32 {
                return Err(Error::Invalid);
            }
            paths.push(path.clone());
        }
        Ok(Some(paths))
    }
}

// Keep the revision's exclusions for paths added or removed by the adjacent
// commit. A path missing on one side can still be ignored on that side.
struct Revision<'repo> {
    files: Files,
    rules: ignore::Exclusions<'repo>,
}

impl<'repo> Revision<'repo> {
    fn load(
        project: &Path,
        repo: &'repo Repository,
        commit: Option<&git2::Commit<'_>>,
    ) -> Result<Self> {
        let tree = commit.map(git2::Commit::tree).transpose()?;
        let mut rules = ignore::Exclusions::new(project, repo, &tree.iter().collect::<Vec<_>>())?;
        let files = tracked(repo, tree.as_ref(), &mut rules)?;
        Ok(Self { files, rules })
    }

    fn source(&mut self, path: &Path) -> Result<Option<Source>> {
        if path
            .ancestors()
            .skip(1)
            .any(|dir| self.files.contains_key(dir))
            || self.rules.ignored(path)?
        {
            return Ok(None);
        }
        let source = self.files.get(path).copied().unwrap_or(Source::Missing);
        Ok((source != Source::Unsupported).then_some(source))
    }
}

fn compare(
    project: &Path,
    repo: &Repository,
    selection: &Selection<'_>,
    before: &mut Revision<'_>,
    after: &mut Revision<'_>,
    commit: Oid,
) -> Result<Option<PastChange>> {
    let Some(paths) = selection.paths(&before.files, &after.files)? else {
        return Ok(None);
    };
    let mut touched = false;
    let mut only_cosmetic = true;
    for path in paths {
        let (Some(old), Some(new)) = (before.source(&path)?, after.source(&path)?) else {
            return Ok(None);
        };
        let read = |source| content(source, &path, project, repo);
        let (Some(a), Some(b)) = (read(old)?, read(new)?) else {
            return Ok(None);
        };
        if old != new {
            touched = true;
            only_cosmetic = only_cosmetic
                && a != b
                && cosmetic(
                    &path,
                    std::str::from_utf8(&a).map_err(|_| Error::Invalid)?,
                    std::str::from_utf8(&b).map_err(|_| Error::Invalid)?,
                );
        }
    }
    Ok(Some(PastChange {
        commit: commit.to_string(),
        touched,
        cosmetic: touched && only_cosmetic,
    }))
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
    permitted: impl FnMut(&str) -> Result<bool>,
) -> Result<Vec<PastChange>> {
    if path.len() > 256
        || path.contains(['\\', '*', '?', '[', ']', '{', '}'])
        || !scan::valid_path(Path::new(path))
    {
        return Err(Error::Invalid);
    }
    replay(project, Selection::File(Path::new(path)), permitted)
}

/// Compare edits to one suffix directly under a literal directory, or at
/// the root. An excluded edit omits that comparison instead of adding a miss.
pub fn past_related_filtered(
    project: &Path,
    pattern: &str,
    permitted: impl FnMut(&str) -> Result<bool>,
    permitted_path: impl Fn(&str) -> bool,
) -> Result<Vec<PastChange>> {
    let (directory, file) = pattern.rsplit_once('/').unwrap_or(("", pattern));
    let suffix = file.strip_prefix("*.").ok_or(Error::Invalid)?;
    if pattern.len() > 256
        || pattern.starts_with('/')
        || pattern.split('/').count() > 32
        || directory.contains(['\\', '*', '?', '[', ']', '{', '}'])
        || (!directory.is_empty() && !scan::valid_path(Path::new(directory)))
        || suffix.is_empty()
        || !suffix.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return Err(Error::Invalid);
    }
    replay(
        project,
        Selection::Related {
            directory,
            suffix,
            permitted_path: &permitted_path,
        },
        permitted,
    )
}

fn replay(
    project: &Path,
    selection: Selection<'_>,
    mut permitted: impl FnMut(&str) -> Result<bool>,
) -> Result<Vec<PastChange>> {
    let root = directory(project)?;
    let repo = history::objects(&root)?;
    let Some(head) = history::head(&root.join(".git"))? else {
        return Ok(Vec::new());
    };
    let mut tip = repo.find_commit(head)?;
    let mut allowed = permitted(&head.to_string())?;
    let mut cached = None;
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
        let parent_allowed = match &parent {
            Some(commit) => permitted(&commit.id().to_string())?,
            None => true,
        };
        // Check both ends before opening either tree, including its ignore
        // rules. Decode a shared revision only once for consecutive pairs.
        let after = cached.take();
        if allowed && parent_allowed {
            let mut after = match after {
                Some(revision) => revision,
                None => Revision::load(&root, &repo, Some(&tip))?,
            };
            let mut before = Revision::load(&root, &repo, parent.as_ref())?;
            if let Some(change) =
                compare(&root, &repo, &selection, &mut before, &mut after, tip.id())?
            {
                result.push(change);
            }
            cached = Some(before);
        }
        let Some(next) = parent else { break };
        tip = next;
        allowed = parent_allowed;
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
    fn related_commits_count_once_and_only_matching_edits_affect_cosmetic() -> Result<()> {
        let (dir, repo) = fixture()?;
        let base = commit(&repo, &[], &[("a.py", "save()"), ("b.py", "read()")])?;
        let unrelated = commit(
            &repo,
            &[base],
            &[
                ("a.py", "save()"),
                ("b.py", "read()"),
                ("new.py.bak", "other"),
            ],
        )?;
        let cosmetic = commit(
            &repo,
            &[unrelated],
            &[("a.py", "# comment\nsave()"), ("b.py", "read()\n\n")],
        )?;
        let mixed = commit(
            &repo,
            &[cosmetic],
            &[("a.py", "save()"), ("b.py", "changed()")],
        )?;
        let deleted = commit(&repo, &[mixed], &[("a.py", "save()")])?;
        repo.reference("refs/heads/main", deleted, false, "fixture")?;
        assert_eq!(
            past_related_filtered(dir.path(), "*.py", |_| Ok(true), |_| true)?,
            [
                row(deleted, true, false),
                row(mixed, true, false),
                row(cosmetic, true, true),
                row(unrelated, false, false),
                row(base, true, false),
            ]
        );
        Ok(())
    }

    #[test]
    fn related_paths_require_one_directory_and_one_suffix() -> Result<()> {
        let (dir, repo) = fixture()?;
        let root = dir.path();
        fs::create_dir_all(root.join("src/messages/nested"))?;
        let author = git2::Signature::now("Fixture", "fixture@example.invalid")?;
        let mut index = repo.index()?;
        let mut previous = None;
        let mut add = |name: &str| -> Result<Oid> {
            fs::write(root.join(name), "save()\n")?;
            index.add_path(Path::new(name))?;
            let tree = repo.find_tree(index.write_tree()?)?;
            let id = repo.commit(
                None,
                &author,
                &author,
                "fixture",
                &tree,
                &previous.iter().collect::<Vec<_>>(),
            )?;
            previous = Some(repo.find_commit(id)?);
            Ok(id)
        };
        let top = add("root.py")?;
        let sibling = add("src/messages/order.py")?;
        let nested = add("src/messages/nested/archive.py")?;
        let outside = add("src/order.py")?;
        let other = add("src/messages/order.rs")?;
        let upper = add("src/messages/confirm.PY")?;
        repo.reference("refs/heads/main", upper, false, "fixture")?;
        let scan = |pattern| past_related_filtered(root, pattern, |_| Ok(true), |_| true);
        assert_eq!(
            scan("src/messages/*.py")?,
            [
                row(upper, cfg!(windows), false),
                row(other, false, false),
                row(outside, false, false),
                row(nested, false, false),
                row(sibling, true, false),
                row(top, false, false),
            ]
        );
        assert_eq!(
            scan("*.py")?
                .into_iter()
                .filter(|c| c.touched)
                .collect::<Vec<_>>(),
            [row(top, true, false)]
        );
        for pattern in [
            "**",
            "*.py.bak",
            "**/*.py",
            "src/**",
            "src/*/*.py",
            "src/[a]/*.py",
            "/src/*.py",
            "src//*.py",
            "../*.py",
            "./*.py",
            "src\\*.py",
            ".git/*.py",
        ] {
            assert!(scan(pattern).is_err(), "{pattern}");
        }
        Ok(())
    }

    #[test]
    fn reserved_related_paths_omit_the_pair_before_opening_any_blob() -> Result<()> {
        let (dir, repo) = fixture()?;
        let base = commit(&repo, &[], &[("a.py", "first")])?;
        let hidden = commit(
            &repo,
            &[base],
            &[
                ("a.py", "second"),
                ("holdout.py", "reserved"),
                (".gitignore", "\0"),
            ],
        )?;
        let tip = commit(&repo, &[hidden], &[("a.py", "last")])?;
        repo.reference("refs/heads/main", tip, false, "fixture")?;
        let changes = past_related_filtered(
            dir.path(),
            "*.py",
            |_| Ok(true),
            |name| name != "holdout.py",
        )?;
        assert_eq!(changes, [row(base, true, false)]);
        Ok(())
    }

    #[test]
    fn a_large_related_change_cannot_return_a_partial_history() -> Result<()> {
        let (dir, repo) = fixture()?;
        let names = (0..33).map(|i| format!("item{i}.py")).collect::<Vec<_>>();
        let files = names
            .iter()
            .map(|s| (s.as_str(), "save()"))
            .collect::<Vec<_>>();
        let scan = || past_related_filtered(dir.path(), "*.py", |_| Ok(true), |_| true);
        let limit = commit(&repo, &[], &files[..32])?;
        repo.reference("refs/heads/main", limit, false, "fixture")?;
        assert_eq!(scan()?, [row(limit, true, false)]);
        let large = commit(&repo, &[], &files)?;
        let tip = commit(&repo, &[large], &files[..32])?;
        repo.reference("refs/heads/main", tip, true, "fixture")?;
        assert!(matches!(scan(), Err(Error::Invalid)));
        Ok(())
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
        let expected = [row(deleted, true, false), row(first, true, false)];
        let related = || past_related_filtered(root, "*.js", |_| Ok(true), |_| true);
        assert_eq!(past(root, "file.js")?, expected);
        assert_eq!(related()?, expected);
        fs::write(root.join(".gitignore"), "file.js\n")?;
        assert!(past(root, "file.js")?.is_empty());
        assert!(related()?.is_empty());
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
        assert_eq!(
            past_related_filtered(dir.path(), "*.rs", |id| Ok(id != blocked), |_| true)?,
            changes
        );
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
