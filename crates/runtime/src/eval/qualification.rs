use super::*;
use crate::access::tests::{FakeStore, temporary};
use std::{fs, sync::Arc};
use wiremock::MockServer;

type Test = Result<(), Box<dyn std::error::Error>>;

#[test]
fn fingerprint_uses_the_change_and_ignores_context_and_line_endings() {
    let patch = |before: &str, after: &str| {
        admission::change_key(
            &Files::from([("f".into(), before.into())]),
            &Files::from([("f".into(), after.into())]),
        )
    };
    let original = patch("same\nold\nlast", "same\nnew\nlast");
    assert_eq!(
        original,
        patch("other\r\nold\r\nend\r\n", "other\r\nnew\r\nend\r\n")
    );
    assert_eq!(original, patch("old", "new"));
    assert_ne!(original, patch("new", "old"));
    assert_ne!(original, patch("old", "NEW"));
    assert_eq!(original.len(), 64);
}

#[tokio::test]
#[ignore = "requires the local command runner, process helper and Python 3"]
async fn admission_requires_the_expected_pair_and_never_writes_the_project() -> Test {
    let dir = tempfile::tempdir()?;
    let project = dir.path().join("project");
    let source = dir.path().join("source");
    fs::create_dir(&project)?;
    fs::write(project.join("guard"), "unchanged")?;
    for name in ["initial", "reference", "hidden"] {
        fs::create_dir_all(source.join(name))?;
    }
    let describe = |goal: &str, command: &str| {
        fs::write(
            source.join("task.json"),
            serde_json::json!({"goal":goal,"command":command}).to_string(),
        )
    };
    let server = MockServer::start().await;
    let access = temporary(dir.path(), &server, Arc::new(FakeStore::default()));
    let add = |split, class| access.add_evaluation(&project, split, class, Import::Folder(&source));
    fs::write(source.join("initial/code.py"), "value=1\n")?;
    fs::write(source.join("reference/code.py"), "value=2\n")?;
    let hidden = source.join("hidden/check.py");
    let cmd = "python3 -B check.py";
    describe("Fix the value", cmd)?;
    for test in ["assert True", "assert False, 'SEALED_MARKER'"] {
        fs::write(&hidden, test)?;
        let error = add(Split::Holdout, Class::Positive)
            .err()
            .ok_or("bad pair")?;
        assert!(!error.contains("SEALED_MARKER"));
    }
    assert!(access.evaluations(&project)?.is_empty());
    fs::write(&hidden, "from code import value\nassert value == 2")?;
    describe(
        "Fix the value",
        "if grep -q 1 code.py; then missing_command_xyz; else true; fi",
    )?;
    assert!(add(Split::Holdout, Class::Positive).is_err());
    describe("Fix the value", cmd)?;
    let saved = add(Split::Holdout, Class::Positive)?;
    assert_eq!(saved, add(Split::Holdout, Class::Positive)?);
    access.remove_evaluation(&project, saved.id)?;
    describe("Different words", cmd)?;
    fs::write(source.join("initial/extra"), "different base")?;
    fs::write(source.join("reference/code.py"), "value=2\r\n")?;
    assert!(add(Split::Practice, Class::Regression).is_err());
    fs::remove_file(&hidden)?;
    fs::write(source.join("initial/check.py"), "assert False")?;
    fs::write(source.join("reference/code.py"), "value=3\n")?;
    assert!(add(Split::Practice, Class::Negative).is_err());
    fs::write(
        source.join("initial/check.py"),
        "from code import value\nassert value==1",
    )?;
    let negative = add(Split::Practice, Class::Negative)?;
    assert_eq!(access.evaluations(&project)?, [negative]);
    assert_eq!(fs::read_dir(&project)?.count(), 1);
    assert_eq!(fs::read_to_string(project.join("guard"))?, "unchanged");
    assert!(
        server
            .received_requests()
            .await
            .is_some_and(|v| v.is_empty())
    );
    Ok(())
}
