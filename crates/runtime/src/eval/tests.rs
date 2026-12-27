use super::*;
use crate::access::tests::{FakeStore, temporary};
use std::{fs, sync::Arc};
use wiremock::MockServer;

type Test = Result<(), Box<dyn std::error::Error>>;
const MARKER: &str = "SEALED_EVALUATION_EXAMPLE";
fn folder(path: &Path) -> std::io::Result<()> {
    for name in ["initial", "reference", "hidden"] {
        fs::create_dir_all(path.join(name))?;
    }
    fs::write(
        path.join("task.json"),
        format!(r#"{{"goal":"{MARKER}","command":"python3 check.py"}}"#),
    )?;
    fs::write(path.join("initial/f.py"), "x=0")?;
    fs::write(path.join("reference/f.py"), "x=1")?;
    fs::write(
        path.join("hidden/check.py"),
        format!("from f import x\nassert x==1, '{MARKER}'"),
    )
}

#[tokio::test]
async fn previews_do_not_install_and_catalog_never_displays_content() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    let open = || temporary(dir.path(), &server, vault.clone());
    let project = dir.path().join("project");
    let other = dir.path().join("other");
    for path in [&project, &other] {
        fs::create_dir(path)?;
    }
    let source = dir.path().join("source");
    folder(&source)?;
    let access = open();
    let candidate =
        access.prepare_evaluation(&project, Class::Positive, Import::Folder(&source))?;
    assert!(candidate.0.hidden["check.py"].contains(MARKER));
    assert_eq!(candidate.0.initial["f.py"], "x=0");
    assert!(access.evaluations(&project)?.is_empty());
    let entry = access.project_store(&project)?.save_evaluation(
        Split::Holdout,
        Class::Positive,
        &"a".repeat(64),
        &"b".repeat(64),
        &serde_json::to_vec(&candidate.0)?,
    )?;
    drop(access);
    fs::write(source.join("hidden/check.py"), "changed")?;
    let access = open();
    let details = access.show_evaluation(&project, entry.id)?;
    assert_eq!(details.preview.hidden_files, 1);
    assert!(!serde_json::to_string(&details)?.contains(MARKER));
    assert_eq!(
        access.evaluations(&project)?.as_slice(),
        std::slice::from_ref(&entry)
    );
    assert!(access.evaluations(&other)?.is_empty());
    assert!(access.show_evaluation(&other, entry.id).is_err());
    assert!(access.remove_evaluation(&other, entry.id).is_err());
    access.remove_evaluation(&project, entry.id)?;
    assert!(access.show_evaluation(&project, entry.id).is_err());
    assert!(access.evaluations(&project)?.is_empty());
    assert_eq!(fs::read_dir(&project)?.count(), 0);
    assert!(
        server
            .received_requests()
            .await
            .is_some_and(|calls| calls.is_empty())
    );
    Ok(())
}

#[tokio::test]
async fn source_rejects_aliases_overlaps_and_unexpected_fields() -> Test {
    let dir = tempfile::tempdir()?;
    let project = dir.path().join("project");
    fs::create_dir(&project)?;
    let server = MockServer::start().await;
    let access = temporary(dir.path(), &server, Arc::new(FakeStore::default()));
    for (i, (name, text)) in [
        ("hidden/F.py", "test"),
        ("hidden/f.py/test", "test"),
        ("initial/CHECK.PY", "leak"),
        ("reference/ievolve-checks.json", "{}"),
        ("reference/f.py", "x=0"),
        (
            "task.json",
            r#"{"goal":"test","command":"test","split":"practice"}"#,
        ),
        ("task.json", r#"{"goal":"test","command":"test\ntrue"}"#),
    ]
    .iter()
    .enumerate()
    {
        let root = dir.path().join(i.to_string());
        folder(&root)?;
        let path = root.join(name);
        fs::create_dir_all(path.parent().ok_or("missing parent")?)?;
        fs::write(path, text)?;
        assert!(
            access
                .prepare_evaluation(&project, Class::Regression, Import::Folder(&root))
                .is_err(),
            "{name}"
        );
    }
    let source = dir.path().join("negative");
    folder(&source)?;
    assert!(
        access
            .prepare_evaluation(&project, Class::Negative, Import::Folder(&source))
            .is_err()
    );
    fs::remove_file(source.join("hidden/check.py"))?;
    assert!(
        access
            .prepare_evaluation(&project, Class::Positive, Import::Folder(&source))
            .is_err()
    );
    access.prepare_evaluation(&project, Class::Negative, Import::Folder(&source))?;
    Ok(())
}
