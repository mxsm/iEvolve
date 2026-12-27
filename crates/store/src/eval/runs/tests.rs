use super::*;
use crate::{
    blob::digest,
    eval::{Class, Split},
    packs::Draft,
    tests::Vault,
};
use std::fs;

type Test = Result<(), Box<dyn std::error::Error>>;

fn pack(store: &Store, id: &str, version: u32) -> Result<String, StoreError> {
    Ok(store
        .save_pack(Draft {
            id,
            version,
            title: "Parser",
            bytes: &version.to_be_bytes(),
            offer_id: None,
        })?
        .content_sha)
}

fn task(store: &Store, source: &str, change: &str) -> Result<i64, StoreError> {
    Ok(store
        .save_evaluation(
            Split::Holdout,
            Class::Positive,
            &digest(source.as_bytes()),
            &digest(change.as_bytes()),
            b"hidden task",
        )?
        .id)
}

#[test]
fn a_lease_spans_short_catalog_opens_without_maintenance_or_cross_project_locks() -> Test {
    let dir = tempfile::tempdir()?;
    let other = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    assert!(catalog(root, &vault).is_err());
    assert_eq!(fs::read_dir(root)?.count(), 0);
    let store = Store::open_in(root, &vault)?;
    store.set_collection(true)?;
    store.db.execute(
        "INSERT INTO evidence(session,sequence,collected_at,kind,source,body)
         VALUES(?1,1,0,'goal','user','expired but untouched')",
        [store.create_session()?],
    )?;
    let hash = pack(&store, "parser", 1)?;
    let id = task(&store, "first", "patch")?;
    let untouched = root.join("blobs").join(digest(b"orphan"));
    fs::write(&untouched, b"not yet registered")?;
    drop(store);
    let guard = lease(root)?;
    assert!(matches!(lease(root), Err(StoreError::Busy)));
    let saved =
        catalog(root, &vault)?.new_evaluation_run("parser", 1, &hash, &[id], b"scheduled")?;
    {
        let store = catalog(root, &vault)?;
        assert!(matches!(catalog(root, &vault), Err(StoreError::Busy)));
        assert_eq!(store.evaluation_run(saved.id)?.body, b"scheduled");
        assert!(
            store
                .db
                .prepare("SELECT 1 FROM evidence WHERE collected_at=0")?
                .exists([])?
        );
        assert!(untouched.is_file());
    }
    let second = Store::open_in(other.path(), &vault)?;
    let _other = lease(other.path())?;
    assert!(second.latest_evaluation_run("parser", 1)?.is_none());
    drop(guard);
    let _again = lease(root)?;
    Ok(())
}

#[test]
fn only_unique_authenticated_holdouts_for_the_selected_pack_can_spend_usage() -> Test {
    let dir = tempfile::tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let hash = pack(&store, "parser", 1)?;
    let held = task(&store, "first", "patch")?;
    let practice = store
        .save_evaluation(
            Split::Practice,
            Class::Regression,
            &digest(b"other"),
            &digest(b"edit"),
            b"practice",
        )?
        .id;
    for ids in [
        vec![],
        vec![held, held],
        vec![held, practice],
        vec![held, -1],
    ] {
        assert!(
            store
                .new_evaluation_run("parser", 1, &hash, &ids, b"bad")
                .is_err()
        );
    }
    let reserve =
        |sha: &str, bytes: &[u8]| store.new_evaluation_run("parser", 1, sha, &[held], bytes);
    assert!(reserve(&digest(b"wrong"), b"bad").is_err());
    assert!(reserve(&hash, &[]).is_err());
    assert!(reserve(&hash, &vec![0; MAX_BYTES + 1]).is_err());
    assert!(store.latest_evaluation_run("parser", 1)?.is_none());
    let path = dir.path().join("blobs").join(&hash);
    let bytes = fs::read(&path)?;
    fs::write(&path, b"corrupt pack")?;
    assert!(matches!(reserve(&hash, b"bad"), Err(StoreError::Corrupt)));
    fs::write(path, bytes)?;
    for _ in 0..3 {
        reserve(&hash, b"ok")?;
    }
    assert!(matches!(
        reserve(&hash, b"fourth"),
        Err(StoreError::InvalidEvaluation)
    ));
    let other = task(&store, "new", "new patch")?;
    store.db.execute(
        "UPDATE evaluation SET sealed=zeroblob(length(sealed)) WHERE id=?1",
        [other],
    )?;
    assert!(matches!(
        store.new_evaluation_run("parser", 1, &hash, &[other], b"bad"),
        Err(StoreError::Corrupt)
    ));
    Ok(())
}

#[test]
fn retries_authenticate_the_candidate_before_spending_another_allocation() -> Test {
    let dir = tempfile::tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let hash = pack(&store, "parser", 1)?;
    let a = task(&store, "source", "patch")?;
    let run = store.new_evaluation_run("parser", 1, &hash, &[a], b"initial")?;
    let path = dir.path().join("blobs").join(&hash);
    let bytes = fs::read(&path)?;
    fs::write(&path, b"damaged")?;
    let retry = |revision| store.update_evaluation_run(run.id, revision, b"retry", &[a]);
    assert!(matches!(retry(1), Err(StoreError::Corrupt)));
    fs::write(path, bytes)?;
    retry(1)?;
    retry(2)?;
    assert!(matches!(retry(3), Err(StoreError::InvalidEvaluation)));
    Ok(())
}

#[test]
fn evaluation_uses_counts_the_whole_family_without_reserving_a_slot() -> Test {
    let dir = tempfile::tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let v1 = pack(&store, "parser", 1)?;
    let v2 = pack(&store, "parser", 2)?;
    let a = task(&store, "source-a", "patch-a")?;
    let b = task(&store, "source-b", "patch-b")?;
    let practice = store
        .save_evaluation(
            Split::Practice,
            Class::Positive,
            &digest(b"practice"),
            &digest(b"practice patch"),
            b"practice",
        )?
        .id;
    assert!(matches!(
        store.evaluation_uses("parser", practice),
        Err(StoreError::InvalidEvaluation)
    ));
    assert_eq!(store.evaluation_uses("parser", a)?, 0);
    store.new_evaluation_run("parser", 1, &v1, &[a], b"first")?;
    assert_eq!(store.evaluation_uses("parser", b)?, 0);
    let saved = store.new_evaluation_run("parser", 2, &v2, &[b], b"second")?;
    store.update_evaluation_run(saved.id, saved.revision, b"retry", &[b, b])?;
    assert_eq!(store.evaluation_uses("parser", b)?, 2);
    store.remove_evaluation(a)?;
    store.remove_evaluation(b)?;
    assert!(matches!(
        store.evaluation_uses("parser", a),
        Err(StoreError::InvalidEvaluation)
    ));
    let linked = task(&store, "source-a", "patch-b")?;
    store.db.execute_batch("PRAGMA query_only=ON;")?;
    assert_eq!(store.evaluation_uses("parser", linked)?, 3);
    assert_eq!(store.evaluation_uses("other", linked)?, 0);
    Ok(())
}

#[test]
fn reimport_can_link_two_previously_distinct_usage_histories() -> Test {
    let dir = tempfile::tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let hash = pack(&store, "parser", 1)?;
    let a = task(&store, "source-a", "patch-a")?;
    let b = task(&store, "source-b", "patch-b")?;
    store.new_evaluation_run("parser", 1, &hash, &[a, b], b"initial")?;
    store.remove_evaluation(a)?;
    store.remove_evaluation(b)?;
    let linked = task(&store, "source-a", "patch-b")?;
    store.new_evaluation_run("parser", 1, &hash, &[linked], b"third")?;
    store.remove_evaluation(linked)?;
    let remaining = task(&store, "source-b", "patch-a")?;
    assert!(matches!(
        store.new_evaluation_run("parser", 1, &hash, &[remaining], b"fourth"),
        Err(StoreError::InvalidEvaluation)
    ));
    Ok(())
}

#[test]
fn stale_revisions_and_failed_commits_never_spend_retries() -> Test {
    let dir = tempfile::tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let hash = pack(&store, "parser", 1)?;
    let a = task(&store, "first", "patch")?;
    let b = task(&store, "second", "other")?;
    let c = task(&store, "third", "another")?;
    let saved = store.new_evaluation_run("parser", 1, &hash, &[b, a], b"scheduled")?;
    assert_eq!(saved.revision, 1);
    assert!(saved.id > 0 && saved.created_at > 0);
    let update =
        |rev, tasks: &[i64]| store.update_evaluation_run(saved.id, rev, b"progress", tasks);
    let first = update(1, &[])?;
    assert_eq!(
        (first.id, first.created_at, first.revision),
        (saved.id, saved.created_at, 2)
    );
    assert!(update(1, &[a]).is_err());
    assert!(update(2, &[a, c]).is_err());
    assert!(
        store
            .update_evaluation_run(saved.id, 2, &vec![0; MAX_BYTES + 1], &[a])
            .is_err()
    );
    store.db.execute_batch(
        "CREATE TEMP TRIGGER fail_update BEFORE UPDATE OF sealed ON evaluation_run
         BEGIN SELECT RAISE(ABORT,'interrupted'); END;",
    )?;
    assert!(update(2, &[a]).is_err());
    store.db.execute_batch("DROP TRIGGER fail_update;")?;
    assert_eq!(store.evaluation_run(saved.id)?.revision, 2);
    update(2, &[a, a])?;
    update(3, &[a])?;
    assert!(update(4, &[b, a]).is_err());
    update(4, &[b])?;
    update(5, &[b])?;
    assert!(update(6, &[b]).is_err());
    update(6, &[])?;
    assert_eq!(
        store
            .latest_evaluation_run("parser", 1)?
            .ok_or("missing")?
            .revision,
        7
    );
    Ok(())
}

#[test]
fn removing_a_task_withdraws_its_reports_but_reimports_share_the_family_limit() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    let v1 = pack(&store, "parser", 1)?;
    let v2 = pack(&store, "parser", 2)?;
    let other = pack(&store, "other", 1)?;
    let a = task(&store, "source-a", "patch-a")?;
    let b = task(&store, "source-b", "patch-b")?;
    let older = store.new_evaluation_run("parser", 1, &v1, &[b], b"older")?;
    let report = store.new_evaluation_run("parser", 1, &v1, &[a, b], b"latest")?;
    store.remove_evaluation(a)?;
    assert!(store.latest_evaluation_run("parser", 1)?.is_none());
    assert_eq!(store.evaluation_run(older.id)?.body, b"older");
    assert!(store.evaluation_run(report.id).is_err());
    assert!(
        store
            .update_evaluation_run(report.id, 1, b"withdrawn", &[])
            .is_err()
    );
    drop(store);
    let store = catalog(dir.path(), &vault)?;
    let same_origin = task(&store, "source-a", "patch-c")?;
    store.new_evaluation_run("parser", 2, &v2, &[same_origin], b"second")?;
    store.remove_evaluation(same_origin)?;
    let same_change = task(&store, "source-c", "patch-c")?;
    store.new_evaluation_run("parser", 2, &v2, &[same_change], b"third")?;
    assert!(
        store
            .new_evaluation_run("parser", 1, &v1, &[same_change], b"fourth")
            .is_err()
    );
    store.new_evaluation_run("other", 1, &other, &[same_change], b"independent")?;
    store.remove_evaluation(same_change)?;
    let original = task(&store, "source-a", "patch-a")?;
    assert!(
        store
            .new_evaluation_run("parser", 1, &v1, &[original], b"fourth")
            .is_err()
    );
    assert!(store.evaluation_run(report.id).is_err());
    Ok(())
}

#[test]
fn ciphertext_is_bound_to_the_run_revision_date_and_members() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    let hash = pack(&store, "parser", 1)?;
    let a = task(&store, "first", "patch")?;
    let b = task(&store, "second", "other")?;
    let marker = b"private schedule with references";
    let first = store.new_evaluation_run("parser", 1, &hash, &[a], marker)?;
    let second = store.new_evaluation_run("parser", 1, &hash, &[a], marker)?;
    drop(store);
    assert!(
        !fs::read(dir.path().join("state.db"))?
            .windows(marker.len())
            .any(|w| w == marker)
    );
    let store = catalog(dir.path(), &vault)?;
    assert_eq!(store.evaluation_run(first.id)?.body, marker);
    for sql in [
        "UPDATE evaluation_run SET revision=revision+1 WHERE id=?1",
        "UPDATE evaluation_run SET created_at=created_at-1 WHERE id=?1",
        "UPDATE evaluation_run SET sealed=(SELECT sealed FROM evaluation_run WHERE id=?2) WHERE id=?1",
        "UPDATE evaluation_run_task SET task=?3 WHERE run=?1",
    ] {
        store.db.execute_batch("SAVEPOINT damage")?;
        let args = [first.id, second.id, b];
        let mut stmt = store.db.prepare(sql)?;
        let count = stmt.parameter_count();
        stmt.execute(rusqlite::params_from_iter(&args[..count]))?;
        assert!(matches!(
            store.evaluation_run(first.id),
            Err(StoreError::Corrupt)
        ));
        store
            .db
            .execute_batch("ROLLBACK TO damage; RELEASE damage")?;
    }
    store.db.execute(
        "UPDATE evaluation_run SET sealed=zeroblob(length(sealed)) WHERE id=?1",
        [first.id],
    )?;
    assert!(matches!(
        store.update_evaluation_run(first.id, 1, b"overwrite", &[]),
        Err(StoreError::Corrupt)
    ));
    Ok(())
}
