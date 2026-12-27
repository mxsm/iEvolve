use super::{Class::*, Split::*};
use crate::{Store, StoreError, blob::digest, tests::Vault};
use tempfile::tempdir;

type Test = Result<(), Box<dyn std::error::Error>>;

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
