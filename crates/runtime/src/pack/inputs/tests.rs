use super::*;
use git2::{Repository, RepositoryInitOptions, Signature};
use serde_json::{Value, json, value::to_raw_value};
use std::fs;

type Test = Result<(), Box<dyn std::error::Error>>;

fn paths(input: &Inputs) -> Vec<&str> {
    input.keys().map(String::as_str).collect()
}

#[test]
fn goals_supply_path_hints_without_opening_unrelated_files() -> Test {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::write(root.join("notes.md"), "unrelated local text")?;
    let input = start(
        root,
        r#"Fix `./src/order.proto`, (notes.md) and "my schema.avsc".
        Avoid ../outside.rs /home/user/private.rs C:\Users\user\other.rs
        https://example.test/demo.rs .git/config .ssh/config .env.local
        x/credentials.json x/NUL.txt GIT~1/config src/*.rs"#,
    )?;
    assert_eq!(
        paths(&input),
        ["my schema.avsc", "notes.md", "src/order.proto"]
    );
    assert!(input.values().all(Vec::is_empty));
    assert!(start(root, "Fix the order parser.")?.is_empty());
    Ok(())
}

#[test]
fn explicit_relative_names_and_line_references_are_paths_but_versions_are_not() {
    let hints = hints("Fix ./entry and src/order.proto:12:3 in v1.2.3, see /tmp/other.rs:14");
    assert_eq!(paths(&hints), ["entry", "src/order.proto"]);
}

#[test]
fn working_changes_include_untracked_files_and_deletions_without_loading_git_config() -> Test {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    {
        let repo = Repository::init_opts(
            root,
            RepositoryInitOptions::new()
                .external_template(false)
                .initial_head("main")?,
        )?;
        let author = Signature::now("Fixture", "fixture@example.invalid")?;
        let mut tree = repo.treebuilder(None)?;
        for name in ["changed.rs", "deleted.rs", "untouched.rs"] {
            tree.insert(name, repo.blob(b"old\n")?, 0o100644)?;
        }
        let sub = repo.commit(
            None,
            &author,
            &author,
            "base",
            &repo.find_tree(tree.write()?)?,
            &[],
        )?;
        tree.insert("module", sub, 0o160000)?;
        repo.commit(
            Some("HEAD"),
            &author,
            &author,
            "fixture",
            &repo.find_tree(tree.write()?)?,
            &[],
        )?;
    }
    fs::write(root.join(".git/config"), "[malformed\n")?;
    fs::write(root.join(".git/info/exclude"), "*.local\n")?;
    fs::write(root.join("changed.rs"), "new\n")?;
    fs::write(root.join("untouched.rs"), "old\n")?;
    fs::create_dir(root.join("src"))?;
    fs::write(root.join("src/untracked.rs"), "untracked\n")?;
    fs::write(root.join("ignored.local"), "discard\n")?;
    fs::write(root.join("credentials.json"), "{}")?;
    fs::write(root.join("key.txt"), "-----BEGIN PRIVATE KEY-----")?;
    fs::create_dir(root.join("module"))?;
    fs::write(root.join("module/foreign.rs"), "outside")?;
    fs::create_dir_all(root.join("nested/.git"))?;
    fs::write(root.join("nested/private.rs"), "outside")?;

    let input = start(
        root,
        "Change changed.rs, new.rs, module/foreign.rs and ignored.local",
    )?;
    assert_eq!(
        paths(&input),
        ["changed.rs", "deleted.rs", "new.rs", "src/untracked.rs"]
    );
    assert!(std::str::from_utf8(&input["changed.rs"])?.contains("+new"));
    assert!(std::str::from_utf8(&input["deleted.rs"])?.contains("-old"));
    assert!(std::str::from_utf8(&input["src/untracked.rs"])?.contains("+untracked"));
    let changes = [
        "changed.rs",
        "module/foreign.rs",
        "nested/private.rs",
        "ignored.local",
    ]
    .map(String::from);
    let final_inputs = finish(root, &changes)?;
    assert_eq!(paths(&final_inputs), ["changed.rs"]);
    assert_eq!(final_inputs["changed.rs"], b"new\n");
    Ok(())
}

fn call(name: &str, args: Value) -> serde_json::Result<ToolCall> {
    Ok(ToolCall {
        call_id: "test".into(),
        name: name.into(),
        arguments: to_raw_value(&args)?,
    })
}

#[test]
fn only_the_declared_write_receives_proposed_text() -> Test {
    let effects = [
        Effect::Read("reference.rs".into()),
        Effect::Write("src/order.rs".into()),
        Effect::Read(".".into()),
        Effect::Write("../outside.rs".into()),
        Effect::Read(".env".into()),
    ];
    let write = call(
        "write",
        json!({"path":"src/order.rs", "content":"replacement"}),
    )?;
    let input = tool(&write, &effects);
    assert_eq!(paths(&input), ["reference.rs", "src/order.rs"]);
    assert!(input["reference.rs"].is_empty());
    assert_eq!(input["src/order.rs"], b"replacement");
    let edit = call(
        "edit",
        json!({"path":"src/order.rs","old_string":"a","new_string":"b"}),
    )?;
    assert_eq!(tool(&edit, &effects)["src/order.rs"], b"b");
    let mismatch = call("write", json!({"path":"another.rs", "content":"hidden"}))?;
    assert!(tool(&mismatch, &effects)["src/order.rs"].is_empty());
    let secret = format!("ghp_{}", "x".repeat(24));
    let private = call("write", json!({"path":"src/order.rs", "content": secret}))?;
    assert!(tool(&private, &effects)["src/order.rs"].is_empty());
    Ok(())
}

#[test]
fn commands_supply_literal_relative_paths_only() -> Test {
    let cmd = "python tests/order.py ../outside.rs /tmp/other.rs .aws/credentials";
    for name in ["shell", "run_check"] {
        let input = tool(&call(name, json!({"command":cmd}))?, &[Effect::Unknown]);
        assert_eq!(paths(&input), ["tests/order.py"]);
        assert!(input["tests/order.py"].is_empty());
    }
    let unrelated = call("search", json!({"query":"src/other.rs"}))?;
    assert!(tool(&unrelated, &[Effect::Read(".".into())]).is_empty());
    Ok(())
}

#[test]
fn failure_keeps_command_context_separate_from_paths_and_withholds_unsafe_arguments() {
    let (files, command) = failure("cargo test -p messages");
    assert!(files.is_empty());
    assert_eq!(command.as_deref(), Some("cargo test -p messages"));
    let (files, command) = failure("python tests/order.py /tmp/other.py");
    assert_eq!(paths(&files), ["tests/order.py"]);
    assert!(command.is_none());
    for unsafe_command in [
        r"python C:\outside.py",
        "check --input=/etc/other",
        "check ../parent",
        "cat .aws/credentials",
        "check --token secret",
        &format!("echo ghp_{}", "x".repeat(24)),
        "echo ok\nsecond",
        "echo \u{1b}escape",
        "",
        &"x".repeat(4097),
    ] {
        assert!(failure(unsafe_command).1.is_none());
    }
}

#[test]
fn finish_keeps_all_safe_changed_names_but_reads_only_permitted_project_text() -> Test {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir_all(root.join("nested/.git"))?;
    fs::write(root.join("nested/other.rs"), "outside")?;
    fs::write(root.join("order.rs"), "first")?;
    fs::write(root.join("large.rs"), vec![b'a'; 1024 * 1024 + 1])?;
    fs::write(root.join("ignored.rs"), "private")?;
    fs::write(root.join(".gitignore"), "ignored.rs\n")?;
    fs::write(root.join("token.txt"), format!("ghp_{}", "x".repeat(24)))?;
    fs::write(temp.path().join("other.rs"), "outside")?;
    fs::hard_link(temp.path().join("other.rs"), root.join("linked.rs"))?;
    let changed = [
        "order.rs",
        "large.rs",
        "deleted.rs",
        "gone/removed.rs",
        "token.txt",
        "linked.rs",
        "nested/other.rs",
        "ignored.rs",
        "credentials.json",
        ".env",
        "NUL.rs",
        "../other.rs",
    ]
    .map(String::from);
    let input = finish(&root, &changed)?;
    assert_eq!(input["order.rs"], b"first");
    for path in [
        "deleted.rs",
        "gone/removed.rs",
        "large.rs",
        "token.txt",
        "linked.rs",
    ] {
        assert!(input[path].is_empty(), "{path}");
    }
    for path in [
        "nested/other.rs",
        "credentials.json",
        ".env",
        "NUL.rs",
        "../other.rs",
    ] {
        assert!(!input.contains_key(path), "{path}");
    }
    assert!(input.get("ignored.rs").is_none_or(Vec::is_empty));
    fs::write(root.join("order.rs"), "second")?;
    assert_eq!(finish(&root, &changed)?["order.rs"], b"second");
    Ok(())
}

#[test]
fn unsupported_git_metadata_never_falls_back_to_reading_worktree_text() -> Test {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::write(root.join(".git"), "gitdir: ../other")?;
    fs::write(root.join("order.rs"), "unverified scope")?;
    let expected = Inputs::from([("order.rs".into(), vec![])]);
    assert_eq!(start(root, "Change order.rs")?, expected);
    assert_eq!(finish(root, &["order.rs".into()])?, expected);
    Ok(())
}

#[test]
fn content_limits_preserve_every_eligible_changed_path() -> Test {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let names: Vec<_> = (0..=MAX_READS).map(|i| format!("{i:03}.rs")).collect();
    fs::write(root.join(&names[0]), vec![b'a'; MAX_TEXT])?;
    fs::write(root.join(&names[1]), "over the remaining limit")?;
    fs::write(root.join(&names[MAX_READS]), "past the read limit")?;
    let input = finish(root, &names)?;
    assert!(input.keys().eq(names.iter()));
    assert_eq!(input[&names[0]].len(), MAX_TEXT);
    assert!(input[&names[1]].is_empty());
    assert!(input[&names[MAX_READS]].is_empty());
    Ok(())
}
