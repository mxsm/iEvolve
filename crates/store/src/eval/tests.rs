use super::{Class::*, Split, Split::*};
use crate::{
    Store, StoreError,
    blob::digest,
    evidence::Kind,
    memory::Draft,
    queue::{Control, Kind as Work},
    tests::Vault,
};
use tempfile::tempdir;

type Test = Result<(), Box<dyn std::error::Error>>;

fn note() -> Draft {
    Draft {
        topic: "Language".into(),
        scope: "project".into(),
        text: "Use Rust.".into(),
        cues: vec![],
    }
}

fn save_task(
    store: &Store,
    session: &str,
    split: Split,
    task: &str,
) -> Result<super::Entry, StoreError> {
    store.save_task_evaluation(
        split,
        Positive,
        &digest(task.as_bytes()),
        &digest(format!("change/{task}").as_bytes()),
        task.as_bytes(),
        session,
    )
}

#[test]
fn holdout_excludes_the_whole_session_from_learning_but_preserves_user_export() -> Test {
    let root = tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(root.path(), &vault)?;
    let session = store.create_session()?;
    let other = store.create_session()?;
    store.set_collection(true)?;
    store.queue_control(Control::Enable)?;
    let key = "".into();
    let proof = store
        .collect(&session, 1, Kind::Correction, "private.rs", &key)?
        .ok_or("missing input")?;
    let held = save_task(&store, &session, Holdout, "first")?;
    assert_eq!(save_task(&store, &session, Holdout, "first")?, held);
    store.remove_evaluation(held.id)?;
    drop(store);

    let store = Store::open_in(root.path(), &vault)?;
    assert!(store.is_holdout_session(&session)?);
    assert!(!store.is_holdout_session(&other)?);
    assert!(save_task(&store, &session, Practice, "another").is_err());
    assert_eq!(store.evidence(None)?[0].text, "private.rs");
    assert!(store.note(note(), &session, &key).is_err());
    assert!(store.from_evidence(proof, note(), &key).is_err());
    assert!(store.entries()?.is_empty());
    assert!(!store.enqueue(&session, Work::Review, 2)?);
    assert!(store.schedule_review()?.is_none());
    assert!(store.schedule_consolidation(true)?.is_none());

    let public = store
        .collect(&other, 1, Kind::Correction, "other.rs", &key)?
        .ok_or("missing input")?;
    let review = store.schedule_review()?.ok_or("review")?;
    assert_eq!(review.run, other);
    assert!(
        !store
            .review_page(&review, false)?
            .prompt()?
            .contains("private.rs")
    );
    let job = store.schedule_consolidation(true)?.ok_or("round")?;
    assert!(
        store
            .db
            .execute(
                "INSERT INTO consolidation_input(job,evidence) VALUES(?1,?2)",
                [job.id, proof],
            )
            .is_err()
    );
    let input = store.consolidation_input(&job)?;
    assert_eq!(input.len(), 1);
    assert_eq!(input[0].id, public);
    store.from_evidence(public, note(), &key)?;
    Ok(())
}

#[test]
fn holdout_rejects_a_session_already_used_for_learning_or_practice() -> Test {
    for used in [
        "note",
        "memory",
        "consolidation",
        "review",
        "pack",
        "practice",
    ] {
        let root = tempdir()?;
        let store = Store::open_in(root.path(), &Vault::default())?;
        let session = store.create_session()?;
        store.set_collection(true)?;
        store.queue_control(Control::Enable)?;
        let key = "".into();
        let proof = store
            .collect(&session, 1, Kind::Correction, "other.rs", &key)?
            .ok_or("input")?;
        match used {
            "note" => {
                store.note(note(), &session, &key)?;
            }
            "memory" => {
                store.from_evidence(proof, note(), &key)?;
            }
            "consolidation" => {
                store.schedule_consolidation(true)?.ok_or("round")?;
            }
            "review" => {
                store.schedule_review()?.ok_or("review")?;
            }
            "pack" => {
                store.save_pack(crate::packs::Draft {
                    id: "draft",
                    title: "Draft",
                    version: 1,
                    bytes: b"bundle",
                    offer_id: None,
                })?;
                store
                    .db
                    .execute("INSERT INTO pack_evidence VALUES('draft',1,?1)", [proof])?;
            }
            "practice" => {
                let saved = save_task(&store, &session, Practice, "practice")?;
                store.remove_evaluation(saved.id)?;
            }
            _ => return Err("unexpected source".into()),
        }
        store.queue_control(Control::Clear)?;
        assert!(
            matches!(
                save_task(&store, &session, Holdout, "another"),
                Err(StoreError::InvalidEvaluation)
            ),
            "{used}"
        );
        assert!(!store.is_holdout_session(&session)?);
        assert!(!store.reserved_evaluation(&digest(b"another"))?);
        save_task(&store, &session, Practice, "another")?;
    }
    Ok(())
}

#[test]
fn holdout_assignment_is_atomic_and_requires_a_live_project_session() -> Test {
    let root = tempdir()?;
    let store = Store::open_in(root.path(), &Vault::default())?;
    let session = store.create_session()?;
    let erased = store.create_session()?;
    store
        .db
        .execute("UPDATE session SET erased=1 WHERE id=?1", [&erased])?;
    assert!(save_task(&store, &erased, Holdout, "invalid").is_err());
    assert!(save_task(&store, &"a".repeat(32), Holdout, "invalid").is_err());
    store.db.execute_batch(
        "CREATE TEMP TRIGGER fail_holdout BEFORE UPDATE OF sealed ON evaluation
         BEGIN SELECT RAISE(ABORT,'interrupted'); END;",
    )?;
    assert!(matches!(
        save_task(&store, &session, Holdout, "first"),
        Err(StoreError::Sql(_))
    ));
    assert!(!store.is_holdout_session(&session)?);
    assert!(!store.reserved_evaluation(&digest(b"first"))?);
    store.db.execute("DROP TRIGGER fail_holdout", [])?;
    save_task(&store, &session, Practice, "first")?;
    Ok(())
}

#[test]
fn saved_tasks_are_private_to_their_project_and_list_only_metadata() -> Test {
    let root = tempdir()?;
    let other = tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(root.path(), &vault)?;
    let source = digest(b"commit");
    let change = digest(b"diff");
    let bytes = b"private prompt in private/path.rs\0\xff";
    let first = store.save_evaluation(Holdout, Regression, &source, &change, bytes)?;
    assert_eq!(
        serde_json::to_value(&first)?,
        serde_json::json!({
            "id": first.id, "split": "holdout", "class": "regression", "created_at": first.created_at
        })
    );
    assert!(first.id > 0 && first.created_at > 0);
    drop(store);
    let db = std::fs::read(root.path().join("state.db"))?;
    for secret in ["private prompt", "private/path.rs"] {
        assert!(!db.windows(secret.len()).any(|w| w == secret.as_bytes()));
    }

    let store = Store::open_in(root.path(), &vault)?;
    assert_eq!(
        store.evaluations()?.as_slice(),
        std::slice::from_ref(&first)
    );
    assert_eq!(store.evaluation(first.id)?, (first.clone(), bytes.to_vec()));
    assert_eq!(
        store.save_evaluation(Holdout, Regression, &source, &change, bytes)?,
        first
    );
    let second = Store::open_in(other.path(), &vault)?;
    assert!(second.evaluations()?.is_empty());
    assert!(second.evaluation(first.id).is_err());
    assert!(!second.reserved_evaluation(&source)?);
    second.save_evaluation(Practice, Positive, &source, &change, bytes)?;
    Ok(())
}

#[test]
fn practice_reads_only_live_tasks_and_never_opens_a_corrupt_holdout() -> Test {
    let root = tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(root.path(), &vault)?;
    let session = store.create_session()?;
    let first = save_task(&store, &session, Practice, "first")?;
    let held = save_task(&store, &store.create_session()?, Holdout, "private")?;
    let removed = save_task(&store, &session, Practice, "removed")?;
    let last = store.save_evaluation(
        Practice,
        Negative,
        &digest(b"source"),
        &digest(b"change"),
        b"last",
    )?;
    let version = store.save_pack(crate::packs::Draft {
        id: "candidate",
        version: 1,
        title: "Candidate",
        bytes: b"bundle",
        offer_id: None,
    })?;
    store.remove_evaluation(removed.id)?;
    assert_eq!(store.practice_tasks()?, [first.clone(), last.clone()]);
    assert!(matches!(
        store.practice_input(held.id),
        Err(StoreError::InvalidEvaluation)
    ));
    store.db.execute(
        "UPDATE evaluation SET sealed=zeroblob(length(sealed)) WHERE id=?1",
        [held.id],
    )?;
    assert!(matches!(
        store.evaluation(held.id),
        Err(StoreError::Corrupt)
    ));
    store.db.execute_batch("PRAGMA query_only=ON;")?;
    assert_eq!(store.practice_tasks()?, [first.clone(), last.clone()]);
    assert_eq!(store.practice_input(last.id)?, (last, b"last".to_vec()));
    for id in [held.id, removed.id] {
        assert!(matches!(
            store.practice_input(id),
            Err(StoreError::InvalidEvaluation)
        ));
    }
    drop(store);

    let read = |id| super::practice_inputs(root.path(), &vault, id, "candidate", 1);
    let inputs = read(first.id)?;
    assert_eq!(inputs.entry, first);
    assert_eq!(inputs.task, b"first");
    assert_eq!(inputs.version, version);
    assert_eq!(inputs.pack, b"bundle");
    assert!(matches!(read(held.id), Err(StoreError::InvalidEvaluation)));
    assert!(matches!(
        read(removed.id),
        Err(StoreError::InvalidEvaluation)
    ));
    Ok(())
}

#[test]
fn failure_to_store_ciphertext_rolls_back_the_task_and_both_assignments() -> Test {
    let root = tempdir()?;
    let store = Store::open_in(root.path(), &Vault::default())?;
    let source = digest(b"source");
    let change = digest(b"change");
    store.db.execute_batch(
        "CREATE TEMP TRIGGER fail_save BEFORE UPDATE OF sealed ON evaluation
         BEGIN SELECT RAISE(ABORT,'interrupted'); END;",
    )?;
    assert!(matches!(
        store.save_evaluation(Holdout, Regression, &source, &change, b"task"),
        Err(StoreError::Sql(_))
    ));
    assert!(store.evaluations()?.is_empty());
    assert!(!store.reserved_evaluation(&source)?);
    assert!(!store.reserved_evaluation(&change)?);
    store.db.execute("DROP TRIGGER fail_save", [])?;
    store.save_evaluation(Practice, Regression, &source, &change, b"task")?;
    Ok(())
}

#[test]
fn conflicts_cannot_replace_a_task_or_reserve_unrelated_fingerprints() -> Test {
    let root = tempdir()?;
    let store = Store::open_in(root.path(), &Vault::default())?;
    let source = digest(b"first");
    let change = digest(b"patch");
    let other = digest(b"second");
    let edit = digest(b"edit");
    let first = store.save_evaluation(Practice, Positive, &source, &change, b"task")?;
    for (split, class, origin, patch, bytes) in [
        (Holdout, Positive, &source, &edit, b"next"),
        (Holdout, Positive, &other, &change, b"next"),
        (Practice, Negative, &source, &change, b"task"),
        (Practice, Positive, &source, &change, b"next"),
        (Practice, Positive, &other, &change, b"next"),
        (Practice, Positive, &source, &edit, b"next"),
    ] {
        assert!(matches!(
            store.save_evaluation(split, class, origin, patch, bytes),
            Err(StoreError::InvalidEvaluation)
        ));
    }
    for fingerprint in [&source, &change, &other, &edit] {
        assert!(!store.reserved_evaluation(fingerprint)?);
    }
    let second = store.save_evaluation(Practice, Negative, &other, &edit, b"next")?;
    assert_eq!(store.evaluations()?, [first, second]);
    Ok(())
}

#[test]
fn removing_tasks_preserves_both_split_assignments_across_restart() -> Test {
    let root = tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(root.path(), &vault)?;
    let source = digest(b"origin");
    let change = digest(b"patch");
    let other = digest(b"other");
    let edit = digest(b"edit");
    let first = store.save_evaluation(Holdout, Negative, &source, &change, b"task")?;
    let second = store.save_evaluation(Practice, Positive, &other, &edit, b"practice")?;
    assert!(store.reserved_evaluation(&source)?);
    assert!(store.reserved_evaluation(&change)?);
    store.remove_evaluation(first.id)?;
    store.remove_evaluation(second.id)?;
    drop(store);

    let store = Store::open_in(root.path(), &vault)?;
    assert!(store.evaluation(first.id).is_err());
    assert!(store.remove_evaluation(first.id).is_err());
    assert!(store.evaluations()?.is_empty());
    assert!(store.reserved_evaluation(&source)?);
    assert!(store.reserved_evaluation(&change)?);
    assert!(!store.reserved_evaluation(&other)?);
    assert!(!store.reserved_evaluation(&edit)?);
    let fresh = digest(b"fresh");
    for (split, origin, patch) in [
        (Practice, &source, &fresh),
        (Practice, &fresh, &change),
        (Holdout, &other, &fresh),
        (Holdout, &fresh, &edit),
    ] {
        assert!(matches!(
            store.save_evaluation(split, Regression, origin, patch, b"edited"),
            Err(StoreError::InvalidEvaluation)
        ));
    }
    assert!(!store.reserved_evaluation(&fresh)?);
    let restored = store.save_evaluation(Holdout, Negative, &source, &change, b"task")?;
    assert!(restored.id > second.id);
    Ok(())
}

#[test]
fn invalid_digests_and_unbounded_payloads_cannot_reserve_a_split() -> Test {
    let root = tempdir()?;
    let store = Store::open_in(root.path(), &Vault::default())?;
    let valid = digest(b"value");
    for invalid in [
        "raw path",
        &"A".repeat(64),
        &"a".repeat(63),
        &"g".repeat(64),
    ] {
        assert!(store.reserved_evaluation(invalid).is_err());
        for (source, change) in [(invalid, valid.as_str()), (valid.as_str(), invalid)] {
            assert!(
                store
                    .save_evaluation(Holdout, Negative, source, change, b"x")
                    .is_err()
            );
        }
    }
    for bytes in [vec![], vec![0; 16 * 1024 * 1024 + 1]] {
        assert!(
            store
                .save_evaluation(Holdout, Negative, &valid, &digest(b"patch"), &bytes)
                .is_err()
        );
    }
    assert!(!store.reserved_evaluation(&valid)?);
    assert!(store.evaluations()?.is_empty());
    Ok(())
}

#[test]
fn authentication_binds_the_content_to_the_catalog_entry() -> Test {
    let root = tempdir()?;
    let store = Store::open_in(root.path(), &Vault::default())?;
    let source = digest(b"source");
    let change = digest(b"patch");
    let first = store.save_evaluation(Holdout, Negative, &source, &change, b"task")?;
    let second =
        store.save_evaluation(Holdout, Negative, &digest(b"2"), &digest(b"3"), b"other")?;
    store.db.execute(
        "UPDATE evaluation SET sealed=(SELECT sealed FROM evaluation WHERE id=?2) WHERE id=?1",
        (first.id, second.id),
    )?;
    assert!(matches!(
        store.evaluation(first.id),
        Err(StoreError::Corrupt)
    ));
    assert!(matches!(
        store.save_evaluation(Holdout, Negative, &source, &change, b"task"),
        Err(StoreError::Corrupt)
    ));
    store.db.execute(
        "UPDATE evaluation SET class='positive' WHERE id=?1",
        [second.id],
    )?;
    assert!(matches!(
        store.evaluation(second.id),
        Err(StoreError::Corrupt)
    ));
    Ok(())
}
