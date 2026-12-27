use super::*;
use crate::review::tests::{commit, fixture, snapshot};
use std::fs;

fn selected(root: &Path, repo: &Repository, id: Oid) -> Result<CommitFiles> {
    repo.reference("refs/heads/main", id, true, "fixture")?;
    evaluation_commit(root, &id.to_string(), |_, _| true)
}

fn child(repo: &Repository, base: Oid, tree: Oid) -> Result<Oid> {
    let who = git2::Signature::now("Fixture", "fixture@example.invalid")?;
    Ok(repo.commit(
        None,
        &who,
        &who,
        "fixture",
        &repo.find_tree(tree)?,
        &[&repo.find_commit(base)?],
    )?)
}

#[test]
fn evaluation_commit_reads_only_the_selected_pair_and_leaves_the_project_intact() -> Result<()> {
    let (dir, repo) = fixture()?;
    let root = dir.path();
    let base = commit(&repo, &[], &[("cart.py", "old\r\n"), ("README", "café\n")])?;
    let mut tests = repo.treebuilder(None)?;
    tests.insert("test_cart.py", repo.blob(b"assert works()\n")?, 0o100644)?;
    let mut files = repo.treebuilder(Some(&repo.find_commit(base)?.tree()?))?;
    files.insert("cart.py", repo.blob(b"new\n")?, 0o100644)?;
    files.insert("tests", tests.write()?, 0o040000)?;
    let fix = child(&repo, base, files.write()?)?;
    let tip = commit(&repo, &[fix], &[("cart.py", "later\n")])?;
    repo.reference("refs/heads/main", tip, false, "fixture")?;
    fs::write(root.join("cart.py"), "dirty")?;
    fs::write(repo.path().join("index"), "invalid index")?;
    fs::write(repo.path().join("config"), "invalid config [")?;
    let before = snapshot(root)?;
    let result = evaluation_commit(root, &fix.to_string(), |_, _| true)?;
    assert_eq!(
        result.parent,
        BTreeMap::from([
            ("cart.py".into(), "old\r\n".into()),
            ("README".into(), "café\n".into()),
        ])
    );
    assert_eq!(
        result.changed,
        BTreeMap::from([
            ("cart.py".into(), "new\n".into()),
            ("tests/test_cart.py".into(), "assert works()\n".into()),
        ])
    );
    assert_eq!(snapshot(root)?, before);
    Ok(())
}

#[test]
fn evaluation_commit_requires_a_full_id_and_one_parent_on_the_first_parent_chain() -> Result<()> {
    let (dir, repo) = fixture()?;
    let base = commit(&repo, &[], &[])?;
    let first = commit(&repo, &[base], &[("code", "first")])?;
    let side = commit(&repo, &[base], &[("code", "side")])?;
    let other = commit(&repo, &[base], &[("code", "unrelated")])?;
    let merge = commit(&repo, &[first, side], &[("code", "merge")])?;
    repo.reference("refs/heads/main", merge, false, "fixture")?;
    let read = |id: &str| evaluation_commit(dir.path(), id, |_, _| true);
    let valid = first.to_string();
    assert_eq!(read(&valid)?.changed["code"], "first");
    for invalid in [base, side, other, merge] {
        assert!(read(&invalid.to_string()).is_err());
    }
    for invalid in ["HEAD", "main", &valid[..39], &"A".repeat(40)] {
        assert!(matches!(read(invalid), Err(Error::Invalid)));
    }
    Ok(())
}

#[test]
fn evaluation_commit_bounds_first_parent_lookup() -> Result<()> {
    let (dir, repo) = fixture()?;
    let base = commit(&repo, &[], &[])?;
    let old = commit(&repo, &[base], &[("code", "old")])?;
    let edge = commit(&repo, &[old], &[("code", "edge")])?;
    let mut tip = edge;
    for _ in 1..MAX_COMMITS {
        tip = commit(&repo, &[tip], &[])?;
    }
    repo.reference("refs/heads/main", tip, false, "fixture")?;
    assert!(evaluation_commit(dir.path(), &old.to_string(), |_, _| true).is_err());
    assert_eq!(
        evaluation_commit(dir.path(), &edge.to_string(), |_, _| true)?.changed["code"],
        "edge"
    );
    Ok(())
}

#[test]
fn evaluation_commit_excludes_only_unchanged_ineligible_files() -> Result<()> {
    let (dir, repo) = fixture()?;
    let root = dir.path();
    fs::write(root.join(".gitignore"), "local\n")?;
    fs::create_dir_all(repo.path().join("info"))?;
    fs::write(repo.path().join("info/exclude"), "exclude\n")?;
    let mut files = [
        ("code", "old"),
        (".env", "environment"),
        ("binary", "a\0b"),
        ("protected", "ordinary"),
        ("content", "sensitive"),
        ("local", "ignored"),
        ("exclude", "ignored"),
        ("tracked", "ignored"),
        (".gitignore", "tracked\n"),
    ];
    let base = commit(&repo, &[], &files)?;
    let read = |id: Oid| -> Result<CommitFiles> {
        repo.reference("refs/heads/main", id, true, "fixture")?;
        evaluation_commit(root, &id.to_string(), |path, bytes| {
            path != Path::new("protected") && bytes != b"sensitive"
        })
    };
    files[0].1 = "new";
    let eligible = read(commit(&repo, &[base], &files)?)?;
    assert_eq!(eligible.parent.len(), 2);
    assert_eq!(eligible.parent["code"], "old");
    assert_eq!(eligible.parent[".gitignore"], "tracked\n");
    assert_eq!(
        eligible.changed,
        BTreeMap::from([("code".into(), "new".into())])
    );
    for index in 1..files.len() - 1 {
        let mut mixed = files;
        mixed[index].1 = "replacement";
        assert!(read(commit(&repo, &[base], &mixed)?).is_err(), "{index}");
    }
    for rejected in ["sensitive", "new\0binary"] {
        files[0].1 = rejected;
        assert!(read(commit(&repo, &[base], &files)?).is_err());
    }
    files[0].1 = "new";
    files[8].1 = "code\n";
    assert!(read(commit(&repo, &[base], &files)?).is_err());
    files[8].1 = "!tracked\n";
    files[7].1 = "previously ignored";
    assert!(read(commit(&repo, &[base], &files)?).is_err());
    Ok(())
}

#[test]
fn evaluation_commit_rejects_changes_that_cannot_be_represented_as_text() -> Result<()> {
    let (dir, repo) = fixture()?;
    let base = commit(&repo, &[], &[("code", "before")])?;
    let removed = commit(&repo, &[base], &[("replacement", "new")])?;
    assert!(selected(dir.path(), &repo, removed).is_err());
    for (mode, id) in [
        (0o120000, repo.blob(b"../elsewhere")?),
        (0o160000, base),
        (0o100644, repo.blob(&[0xff])?),
        (0o100644, repo.blob(&vec![b'x'; MAX_FILE + 1])?),
        (0o040000, repo.treebuilder(None)?.write()?),
    ] {
        let mut tree = repo.treebuilder(None)?;
        tree.insert("code", repo.blob(b"new")?, 0o100644)?;
        tree.insert("other", id, mode)?;
        let tip = child(&repo, base, tree.write()?)?;
        assert!(selected(dir.path(), &repo, tip).is_err());
    }
    let mut executable = repo.treebuilder(None)?;
    executable.insert("code", repo.blob(b"before")?, 0o100755)?;
    let mode_change = child(&repo, base, executable.write()?)?;
    assert!(selected(dir.path(), &repo, mode_change).is_err());
    let aliases = commit(&repo, &[base], &[("code", "before"), ("CODE", "alias")])?;
    assert!(selected(dir.path(), &repo, aliases).is_err());
    Ok(())
}

#[test]
fn evaluation_commit_fails_closed_on_aggregate_limits() -> Result<()> {
    let (dir, repo) = fixture()?;
    let base = commit(&repo, &[], &[])?;
    for (count, bytes) in [(MAX_FILES + 1, 0), (MAX_BYTES / MAX_FILE + 1, MAX_FILE)] {
        let text = "x".repeat(bytes);
        let names = (0..count).map(|n| format!("file{n}")).collect::<Vec<_>>();
        let files = names
            .iter()
            .map(|s| (s.as_str(), text.as_str()))
            .collect::<Vec<_>>();
        let at_limit = commit(&repo, &[base], &files[..count - 1])?;
        assert_eq!(
            selected(dir.path(), &repo, at_limit)?.changed.len(),
            count - 1
        );
        let too_large = commit(&repo, &[base], &files)?;
        let mut edited = files;
        edited[0].1 = "new";
        let next = commit(&repo, &[too_large], &edited)?;
        for id in [too_large, next] {
            assert!(selected(dir.path(), &repo, id).is_err());
        }
    }
    Ok(())
}
