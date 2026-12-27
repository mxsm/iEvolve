use super::*;
use git2::{Oid, Repository, RepositoryInitOptions, Signature};
use std::{collections::BTreeMap, fs, path::PathBuf};

pub(super) fn fixture() -> crate::Result<(tempfile::TempDir, Repository)> {
    let dir = tempfile::tempdir()?;
    let repo = Repository::init_opts(
        dir.path(),
        RepositoryInitOptions::new()
            .external_template(false)
            .initial_head("main")?,
    )?;
    Ok((dir, repo))
}

pub(super) fn commit(
    repo: &Repository,
    parents: &[Oid],
    files: &[(&str, &str)],
) -> crate::Result<Oid> {
    let author = Signature::now("Fixture", "fixture@example.invalid")?;
    let mut tree = repo.treebuilder(None)?;
    for (name, text) in files {
        tree.insert(*name, repo.blob(text.as_bytes())?, 0o100644)?;
    }
    let previous = parents
        .iter()
        .map(|id| repo.find_commit(*id))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(repo.commit(
        None,
        &author,
        &author,
        "fixture",
        &repo.find_tree(tree.write()?)?,
        &previous.iter().collect::<Vec<_>>(),
    )?)
}

// Include every byte in .git, including refs, logs, index, and objects.
pub(super) fn snapshot(root: &Path) -> crate::Result<BTreeMap<PathBuf, Vec<u8>>> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(root)? {
        let path = entry?.path();
        if path.is_dir() {
            files.extend(snapshot(&path)?);
        } else {
            files.insert(path.clone(), fs::read(path)?);
        }
    }
    Ok(files)
}

pub(super) fn traps(repo: &Repository) -> crate::Result<()> {
    fs::create_dir_all(repo.path().join("hooks"))?;
    fs::create_dir_all(repo.path().join("info"))?;
    fs::write(
        repo.path().join("info/attributes"),
        "* diff=trap filter=trap\n",
    )?;
    let mut config = repo.config()?;
    for key in ["diff.trap.textconv", "filter.trap.clean", "core.fsmonitor"] {
        config.set_str(key, "echo ran > unexpected-command")?;
    }
    for hook in ["pre-commit", "post-checkout", "post-index-change"] {
        let path = repo.path().join("hooks").join(hook);
        fs::write(&path, "#!/bin/sh\necho ran > unexpected-hook\n")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}

fn patch<'a>(diff: &'a ReviewDiff, name: &str) -> crate::Result<&'a str> {
    diff.patches
        .iter()
        .find(|p| p.path == name)
        .map(|p| p.text.as_str())
        .ok_or(crate::Error::Missing)
}

#[test]
fn working_review_compares_with_head_without_refreshing_the_index() -> crate::Result<()> {
    let (dir, repo) = fixture()?;
    let root = dir.path();
    let head = commit(&repo, &[], &[("code", "old\n"), ("gone", "removed\n")])?;
    repo.reference("refs/heads/main", head, false, "initial")?;
    let mut index = repo.index()?;
    index.read_tree(&repo.find_commit(head)?.tree()?)?;
    fs::write(root.join("staged"), "new\n")?;
    index.add_path(Path::new("staged"))?;
    index.write()?;
    fs::write(root.join("code"), "modified\n")?;
    fs::create_dir(root.join("src"))?;
    fs::write(root.join("src/untracked"), "extra\n")?;
    traps(&repo)?;
    let before = snapshot(root)?;
    let diff = read(root, Target::Working, |_, _| true)?;
    assert_eq!(before, snapshot(root)?);
    assert_eq!(diff.patches.len(), 4);
    assert!(patch(&diff, "code")?.contains("@@"));
    assert!(patch(&diff, "code")?.contains("-old\n+modified"));
    assert!(patch(&diff, "staged")?.contains("+new"));
    assert!(patch(&diff, "gone")?.contains("-removed"));
    assert!(patch(&diff, "src/untracked")?.contains("+extra"));
    Ok(())
}

#[test]
fn a_crlf_checkout_shows_only_edited_lines() -> crate::Result<()> {
    let (dir, repo) = fixture()?;
    let root = dir.path();
    let head = commit(
        &repo,
        &[],
        &[
            ("clean", "one\ntwo\n"),
            ("edited", "one\ntwo\nthree\n"),
            ("mixed", "one\r\ntwo\n"),
            ("bare", "one\rtwo\n"),
        ],
    )?;
    repo.reference("refs/heads/main", head, false, "initial")?;
    fs::write(root.join("clean"), "one\r\ntwo\r\n")?;
    fs::write(root.join("edited"), "one\r\n2\r\nthree\r\n")?;
    fs::write(root.join("mixed"), "one\r\ntwo\r\n")?;
    fs::write(root.join("bare"), "one\rtwo\r\n")?;
    fs::write(root.join("new"), "\r\r\nlast")?;
    let diff = read(root, Target::Working, |_, _| true)?;
    let names = diff.patches.iter().map(|p| &p.path).collect::<Vec<_>>();
    assert_eq!(names, ["edited", "mixed", "new"]);
    assert!(patch(&diff, "edited")?.contains(" one\n-two\n+2\n three\n"));
    // A file committed with CRLF keeps its exact bytes on both sides.
    assert!(patch(&diff, "mixed")?.contains("-two\n+two\r\n"));
    assert!(patch(&diff, "new")?.contains("+\r\n+last"));
    // A commit that converts line endings is still a visible change.
    let converted = commit(&repo, &[head], &[("clean", "one\r\ntwo\r\n")])?;
    let diff = read(root, Target::Commit(&converted.to_string()), |_, _| true)?;
    assert!(patch(&diff, "clean")?.contains("+one\r\n"));
    Ok(())
}

#[test]
fn branch_uses_merge_base_and_merge_commit_uses_first_parent() -> crate::Result<()> {
    let (dir, repo) = fixture()?;
    let root = dir.path();
    let start = commit(&repo, &[], &[("code", "common\n")])?;
    let main = commit(&repo, &[start], &[("code", "base only\n")])?;
    let topic = commit(&repo, &[start], &[("code", "topic\n")])?;
    let merge = commit(&repo, &[topic, main], &[("code", "merged\n")])?;
    repo.reference("refs/heads/main", main, false, "base")?;
    repo.reference("refs/heads/topic", topic, false, "branch")?;
    fs::write(root.join("code"), "unrelated\n")?;
    traps(&repo)?;
    let before = snapshot(root)?;
    let target = Target::Branch {
        branch: "topic",
        base: "main",
    };
    let branch = read(root, target, |_, _| true)?;
    assert!(patch(&branch, "code")?.contains("-common\n+topic"));
    let single = read(root, Target::Commit(&merge.to_string()), |_, _| true)?;
    assert!(patch(&single, "code")?.contains("-topic\n+merged"));
    assert_eq!(before, snapshot(root)?);
    Ok(())
}

#[test]
fn ignored_tracked_and_protected_text_never_appears_in_patches_or_omissions() -> crate::Result<()> {
    let (dir, repo) = fixture()?;
    let root = dir.path();
    let rules = "ignored*\n";
    let head = commit(
        &repo,
        &[],
        &[
            (".gitignore", rules),
            ("ignored", "tracked"),
            ("former", "protected"),
        ],
    )?;
    repo.reference("refs/heads/main", head, false, "base")?;
    fs::write(root.join(".gitignore"), rules)?;
    fs::write(root.join("ignored"), "changed")?;
    fs::write(root.join("ignored-new"), "extra")?;
    fs::write(root.join("former"), "now safe")?;
    fs::write(root.join("current"), "protected")?;
    fs::write(root.join("private"), "hidden by path")?;
    fs::write(root.join("binary"), b"a\0b")?;
    fs::write(root.join("large"), vec![b'x'; 1024 * 1024 + 1])?;
    let mut diff = read(root, Target::Working, |name, data| {
        name != Path::new("private") && data != b"protected"
    })?;
    assert!(diff.patches.is_empty());
    diff.omitted.sort();
    assert_eq!(diff.omitted, ["binary", "large"]);
    assert_eq!(diff.withheld, ["current", "former", "private"]);
    let next = commit(
        &repo,
        &[head],
        &[
            (".gitignore", rules),
            ("ignored", "modified"),
            ("current", "protected"),
        ],
    )?;
    let historical = read(root, Target::Commit(&next.to_string()), |_, data| {
        data != b"protected"
    })?;
    assert!(historical.patches.is_empty() && historical.omitted.is_empty());
    assert_eq!(historical.withheld, ["current", "former"]);
    Ok(())
}

#[test]
fn only_changed_files_are_listed_as_not_reviewed() -> crate::Result<()> {
    let (dir, repo) = fixture()?;
    let root = dir.path();
    let author = Signature::now("Fixture", "fixture@example.invalid")?;
    let big = "x".repeat(1024 * 1024 + 1);
    let mut private = repo.treebuilder(None)?;
    for name in ["edited", "gone", "same"] {
        private.insert(name, repo.blob(b"one\n")?, 0o100644)?;
    }
    let mut tree = repo.treebuilder(None)?;
    tree.insert("private", private.write()?, 0o040000)?;
    for (name, data) in [
        ("binary-same", b"a\0b".as_slice()),
        ("binary-edited", b"a\0b"),
        ("large", big.as_bytes()),
    ] {
        tree.insert(name, repo.blob(data)?, 0o100644)?;
    }
    let tree = repo.find_tree(tree.write()?)?;
    repo.commit(Some("HEAD"), &author, &author, "first", &tree, &[])?;
    fs::create_dir(root.join("private"))?;
    fs::write(root.join("private/same"), "one\r\n")?;
    fs::write(root.join("private/edited"), "two\n")?;
    fs::write(root.join("private/new"), "new\n")?;
    fs::write(root.join("binary-same"), b"a\0b")?;
    fs::write(root.join("binary-edited"), b"a\0c")?;
    fs::write(root.join("large"), &big)?;
    let diff = read(root, Target::Working, |path, _| {
        !path.starts_with("private")
    })?;
    assert!(diff.patches.is_empty());
    assert_eq!(diff.omitted, ["binary-edited"]);
    assert_eq!(
        diff.withheld,
        ["private/edited", "private/gone", "private/new"]
    );
    Ok(())
}

#[test]
fn explicit_history_checks_resolved_revisions_before_reading_files() -> crate::Result<()> {
    let (dir, repo) = fixture()?;
    let base = commit(&repo, &[], &[("file", "before")])?;
    let held = commit(&repo, &[base], &[("file", "after")])?;
    let tip = commit(&repo, &[held], &[("file", "later")])?;
    let side = commit(&repo, &[held], &[("file", "side")])?;
    repo.reference("refs/heads/main", tip, false, "fixture")?;
    repo.reference("refs/heads/side", side, false, "fixture")?;
    repo.reference("refs/heads/selected", held, false, "fixture")?;
    let id = held.to_string();
    let short = id[..12].to_ascii_uppercase();
    for target in [
        Target::Commit(&id),
        Target::Commit(&short),
        Target::Commit("HEAD"),
        Target::Branch {
            branch: "selected",
            base: "main",
        },
        Target::Branch {
            branch: "main",
            base: "selected",
        },
        Target::Branch {
            branch: "main",
            base: "side",
        },
    ] {
        let result = read_with_context_filtered(
            dir.path(),
            target,
            |_, _| panic!("history files cannot reach the review policy"),
            vec![],
            |revision| revision != id,
        );
        assert!(matches!(result, Err(Error::Rejected)), "{target:?}");
    }
    fs::write(dir.path().join("file"), "local")?;
    let diff = read_with_context_filtered(
        dir.path(),
        Target::Working,
        |_, _| true,
        vec![],
        |_| panic!("a working review does not request history"),
    )?;
    assert!(patch(&diff, "file")?.contains("+local"));
    Ok(())
}

#[test]
fn packed_refs_and_short_ids_work_without_loading_repository_settings() -> crate::Result<()> {
    let (dir, repo) = fixture()?;
    let id = commit(&repo, &[], &[("src", "review me\n")])?;
    let root = dir.path();
    fs::write(
        repo.path().join("packed-refs"),
        format!("{id} refs/heads/main\n"),
    )?;
    fs::create_dir_all(repo.path().join("objects/info/commit-graphs"))?;
    fs::write(repo.path().join("config"), "invalid settings [")?;
    let before = snapshot(root)?;
    for name in ["HEAD", &id.to_string()[..10]] {
        let diff = read(root, Target::Commit(name), |_, _| true)?;
        assert!(patch(&diff, "src")?.contains("+review me"));
    }
    for name in ["-p", "HEAD:src", "../other", "HEAD^", "0123"] {
        assert!(read(root, Target::Commit(name), |_, _| true).is_err());
    }
    assert_eq!(before, snapshot(root)?);
    Ok(())
}

#[test]
fn review_context_respects_all_ignore_sources_and_content_permissions() -> crate::Result<()> {
    let (dir, repo) = fixture()?;
    let root = dir.path();
    let base = commit(&repo, &[], &[(".gitignore", "/old/\n")])?;
    let tip = commit(&repo, &[base], &[(".gitignore", "/new/\n")])?;
    fs::write(root.join(".gitignore"), "/working/\n")?;
    fs::create_dir_all(repo.path().join("info"))?;
    fs::write(repo.path().join("info/exclude"), "/local/\n")?;
    let before = snapshot(root)?;
    let notes = [
        ("old/AGENTS.md", "base"),
        ("new/AGENTS.md", "tip"),
        ("working/AGENTS.md", "current"),
        ("local/AGENTS.md", "local"),
        ("../AGENTS.md", "escape"),
        (".git/AGENTS.md", "metadata"),
        ("denied/AGENTS.md", "denied"),
        ("AGENTS.md", "secret"),
        ("src/AGENTS.md", "approved"),
    ]
    .map(|(name, text)| (name.to_owned(), text.to_owned()));
    let diff = read_with_context(
        root,
        Target::Commit(&tip.to_string()),
        |path, bytes| !path.starts_with("denied") && bytes != b"secret",
        notes.to_vec(),
    )?;
    assert_eq!(diff.context, [("src/AGENTS.md".into(), "approved".into())]);
    assert_eq!(before, snapshot(root)?);
    Ok(())
}

#[test]
fn review_targets_are_literal_branch_names_or_commit_ids() -> crate::Result<()> {
    for name in ["HEAD", "main", "feat/read-v1"] {
        assert!(valid_branch(name), "{name}");
    }
    for name in [
        "", "-p", "topic~1", "x..y", "../base", "a//b", "a\0b", "a.lock", "a@{1}",
    ] {
        assert!(!valid_branch(name), "{name}");
    }
    for id in ["HEAD", "abC0123", &"a".repeat(40)] {
        assert!(valid_commit(id), "{id}");
    }
    for id in ["123456", "abcdefg", "HEAD~1", &"a".repeat(41)] {
        assert!(!valid_commit(id), "{id}");
    }
    let (dir, repo) = fixture()?;
    let tip = commit(&repo, &[], &[("code", "test")])?;
    repo.reference("refs/heads/-p", tip, false, "trap")?;
    let target = Target::Branch {
        branch: "-p",
        base: "-p",
    };
    assert!(read(dir.path(), target, |_, _| true).is_err());
    Ok(())
}

#[test]
fn embedded_repositories_never_supply_changes_or_instructions() -> crate::Result<()> {
    let (dir, repo) = fixture()?;
    let root = dir.path();
    let nested = root.join("vendor/lib");
    fs::create_dir_all(nested.join(".git/info"))?;
    fs::write(nested.join(".git/info/exclude"), "local.txt\n")?;
    fs::write(nested.join("local.txt"), "private to the nested repo")?;
    fs::create_dir(root.join("checkout"))?;
    fs::write(root.join("checkout/.git"), "gitdir: ../unrelated")?;
    fs::write(root.join("checkout/ignored"), "private checkout")?;
    fs::create_dir(root.join("linked"))?;
    #[cfg(unix)]
    std::os::unix::fs::symlink("missing", root.join("linked/.git"))?;
    #[cfg(windows)]
    std::os::windows::fs::symlink_file("missing", root.join("linked/.git"))?;
    fs::write(root.join("linked/ignored"), "private linked")?;
    fs::write(root.join("public"), "new")?;

    let mut lib = repo.treebuilder(None)?;
    lib.insert("deleted", repo.blob(b"private deletion")?, 0o100644)?;
    let mut vendor = repo.treebuilder(None)?;
    vendor.insert("lib", lib.write()?, 0o040000)?;
    let mut tree = repo.treebuilder(None)?;
    tree.insert("vendor", vendor.write()?, 0o040000)?;
    tree.insert("public", repo.blob(b"old")?, 0o100644)?;
    let author = Signature::now("Fixture", "fixture@example.invalid")?;
    repo.commit(
        Some("HEAD"),
        &author,
        &author,
        "initial",
        &repo.find_tree(tree.write()?)?,
        &[],
    )?;
    for target in [Target::Working, Target::Commit("HEAD")] {
        let notes = ["vendor/lib", "checkout", "linked"]
            .map(|dir| (format!("{dir}/AGENTS.md"), "private".to_owned()));
        let diff = read_with_context(root, target, |_, _| true, notes.to_vec())?;
        assert_eq!(diff.patches.len(), 1);
        assert_eq!(diff.patches[0].path, "public");
        assert!(diff.context.is_empty() && diff.omitted.is_empty());
    }
    Ok(())
}

#[test]
fn gitlink_in_either_revision_protects_even_a_checkout_without_metadata() -> crate::Result<()> {
    let (dir, repo) = fixture()?;
    let root = dir.path();
    let author = Signature::now("Fixture", "fixture@example.invalid")?;
    let mut sub = repo.treebuilder(None)?;
    sub.insert("private", repo.blob(b"private")?, 0o100644)?;
    let mut tree = repo.treebuilder(None)?;
    tree.insert("dep", sub.write()?, 0o040000)?;
    let base = repo.commit(
        None,
        &author,
        &author,
        "base",
        &repo.find_tree(tree.write()?)?,
        &[],
    )?;
    tree.insert("dep", base, 0o160000)?;
    let current = repo.commit(
        Some("HEAD"),
        &author,
        &author,
        "vendored",
        &repo.find_tree(tree.write()?)?,
        &[&repo.find_commit(base)?],
    )?;
    tree.insert("dep", sub.write()?, 0o040000)?;
    let restored = repo.commit(
        None,
        &author,
        &author,
        "restored",
        &repo.find_tree(tree.write()?)?,
        &[&repo.find_commit(current)?],
    )?;
    fs::create_dir(root.join("dep"))?;
    fs::write(root.join("dep/local.txt"), "untracked private")?;
    let restored = restored.to_string();
    for target in [
        Target::Working,
        Target::Commit("HEAD"),
        Target::Commit(&restored),
    ] {
        let notes = vec![("dep/AGENTS.md".to_owned(), "private".to_owned())];
        let diff = read_with_context(root, target, |_, _| true, notes)?;
        assert!(diff.patches.is_empty() && diff.context.is_empty() && diff.omitted.is_empty());
    }
    Ok(())
}
