use super::{Test, Vault};
use crate::{Store, StoreError, exclusive, memory::Draft, submissions::Submission};
use std::{
    fs,
    path::Path,
    time::{Duration, UNIX_EPOCH},
};

fn age(root: &Path, id: &str, suffix: &str) -> Test {
    fs::OpenOptions::new()
        .write(true)
        .open(root.join(format!("sessions/{id}.{suffix}")))?
        .set_modified(UNIX_EPOCH + Duration::from_secs(1_000_000_000))?;
    Ok(())
}

#[test]
fn expiry_removes_only_inactive_journals_and_preserves_independent_memory() -> Test {
    let dir = tempfile::tempdir()?;
    let other = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    let mut store = Store::open_in(root, &vault)?;
    let retired = store.create_session()?;
    let recent = store.create_session()?;
    let writing = store.create_session()?;
    let controlled = store.create_session()?;
    let queued = store.create_session()?;
    let elsewhere = Store::open_in(other.path(), &vault)?;
    let foreign = elsewhere.create_session()?;
    elsewhere
        .db
        .execute("UPDATE session SET created_at=1", [])?;
    age(other.path(), &foreign, "log")?;
    drop(elsewhere);
    store.remember(
        Draft {
            topic: "Cart".into(),
            text: "Use cents".into(),
            scope: "cart.rs".into(),
            cues: vec![],
        },
        &"".into(),
    )?;
    store.journal(&retired)?.append(b"retired")?;
    for id in [&retired, &queued] {
        Store::save_pending(root, &vault, id, &[Submission::from("follow up")])?;
    }
    store.db.execute("UPDATE session SET created_at=1", [])?;
    for id in [&retired, &writing, &controlled, &queued] {
        age(root, id, "log")?;
    }
    age(root, &retired, "pending")?;
    let controller = exclusive(&root.join(format!("{controlled}.controller")))?;
    let writer = store.control(&writing)?;
    let mut reopened = Store::open_in(root, &vault)?;
    assert!(matches!(
        reopened.journal(&retired),
        Err(StoreError::Missing)
    ));
    assert!(Store::observe(root, &vault, &retired).is_err());
    for suffix in ["log", "pending", "watch"] {
        assert!(
            !root
                .join(format!("sessions/{retired}.{suffix}"))
                .try_exists()?
        );
    }
    assert_eq!(reopened.entries()?[0].draft.text, "Use cents");
    assert_eq!(Store::queued_submissions(root, &vault, &queued)?.len(), 1);
    for id in [&recent, &writing, &controlled, &queued] {
        assert!(Store::observe(root, &vault, id).is_ok());
    }
    assert!(Store::observe(other.path(), &vault, &foreign).is_ok());
    drop((reopened, controller, writer));
    let _again = Store::open_in(root, &vault)?;
    assert!(Store::observe(root, &vault, &controlled).is_err());
    assert!(Store::observe(root, &vault, &writing).is_err());
    assert_eq!(Store::listed_sessions(root)?.len(), 2);
    Ok(())
}

#[test]
fn interrupted_expiry_resumes_without_deleting_an_unrelated_file() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    let store = Store::open_in(root, &vault)?;
    let id = store.create_session()?;
    let log = root.join(format!("sessions/{id}.log"));
    let keep = root.join("sessions/notes.log");
    fs::write(&keep, b"not a session")?;
    store
        .db
        .execute("UPDATE session SET erased=1 WHERE id=?1", [&id])?;
    store
        .db
        .execute("INSERT INTO journal_removal VALUES(?1)", [&id])?;
    fs::remove_file(root.join(format!("sessions/{id}.watch")))?;
    drop(store);
    let reopened = Store::open_in(root, &vault)?;
    assert!(!log.try_exists()?);
    assert_eq!(fs::read(keep)?, b"not a session");
    assert!(
        !reopened
            .db
            .prepare("SELECT 1 FROM journal_removal")?
            .exists([])?
    );
    Ok(())
}

#[test]
fn upgrade_gives_old_sessions_a_full_retention_window() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    let mut store = Store::open_in(root, &vault)?;
    let id = store.create_session()?;
    store.journal(&id)?.append(b"prior session")?;
    age(root, &id, "log")?;
    store.db.execute_batch(
        "ALTER TABLE session DROP COLUMN journal_since;
        UPDATE session SET created_at=1;
        PRAGMA user_version=19;",
    )?;
    drop(store);
    let mut upgraded = Store::open_in(root, &vault)?;
    assert_eq!(
        upgraded.journal(&id)?.records(),
        &[b"prior session".to_vec()]
    );
    upgraded
        .db
        .execute("UPDATE session SET journal_since=1", [])?;
    drop(upgraded);
    let _after = Store::open_in(root, &vault)?;
    assert!(Store::observe(root, &vault, &id).is_err());
    Ok(())
}
