use super::*;
use crate::tests::Vault;

mod approval;
mod decisions;
mod metrics;
mod monitoring;

type Test = Result<(), Box<dyn std::error::Error>>;

fn example() -> Draft<'static> {
    Draft {
        id: "cart",
        title: "Cart compatibility",
        version: 1,
        bytes: b"sample bundle with private instructions",
        offer_id: None,
    }
}

pub(super) fn report(
    store: &Store,
    version: &Version,
) -> Result<crate::eval::runs::Saved, StoreError> {
    use crate::{
        blob::digest,
        eval::{Class, Split},
    };
    let task = store.save_evaluation(
        Split::Holdout,
        Class::Positive,
        &digest(format!("source/{}", version.version).as_bytes()),
        &digest(format!("change/{}", version.version).as_bytes()),
        b"private task",
    )?;
    store.new_evaluation_run(
        &version.id,
        version.version,
        &version.content_sha,
        &[task.id],
        b"private comparison receipts",
    )
}

#[test]
fn a_version_is_immutable_encrypted_and_local_to_one_project() -> Test {
    let dir = tempfile::tempdir()?;
    let other = tempfile::tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    let first = example();
    let saved = store.save_pack(first)?;
    assert_eq!(saved, store.save_pack(first)?);
    assert_eq!(saved.source, "user");
    assert_eq!(saved.effect_claim, "unproven");
    assert_eq!(saved.state, "draft");
    assert_eq!(saved.parent_version, None);
    assert_eq!(saved.content_sha, crate::blob::digest(first.bytes));
    let path = dir.path().join("blobs").join(&saved.content_sha);
    let encrypted = std::fs::read(&path)?;
    assert!(
        !encrypted
            .windows(first.bytes.len())
            .any(|v| v == first.bytes)
    );
    let conflicting = Draft {
        bytes: b"changed",
        ..first
    };
    assert!(store.save_pack(conflicting).is_err());
    let second = store.save_pack(Draft {
        version: 5,
        ..conflicting
    })?;
    assert_eq!(second.parent_version, Some(1));
    assert!(
        store
            .save_pack(Draft {
                version: 3,
                ..first
            })
            .is_err()
    );
    drop(store);
    let store = Store::open_in(dir.path(), &vault)?;
    assert_eq!(store.pack_versions()?, [second.clone(), saved]);
    assert_eq!(store.pack_content("cart", 1)?, first.bytes);
    assert_eq!(store.pack_content("cart", 5)?, conflicting.bytes);
    let foreign = Store::open_in(other.path(), &vault)?;
    assert!(foreign.pack_versions()?.is_empty());
    assert!(foreign.pack_content("cart", 1).is_err());
    std::fs::copy(dir.path().join("blobs").join(second.content_sha), &path)?;
    assert!(store.pack_content("cart", 1).is_err());
    assert!(store.save_pack(first).is_err());
    Ok(())
}

#[test]
fn failed_catalog_write_leaves_no_registered_bundle_or_partial_version() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    let draft = example();
    assert!(
        store
            .save_pack(Draft {
                offer_id: Some(99),
                ..draft
            })
            .is_err()
    );
    store.db.execute_batch(
        "CREATE TEMP TRIGGER abort_save AFTER INSERT ON pack_version
        BEGIN SELECT RAISE(ABORT,'interrupted'); END;",
    )?;
    assert!(store.save_pack(draft).is_err());
    assert!(store.pack_versions()?.is_empty());
    assert!(!store.db.prepare("SELECT 1 FROM pack")?.exists([])?);
    let sha = crate::blob::digest(draft.bytes);
    assert!(store.read_blob(&sha).is_err());
    drop(store);
    let reopened = Store::open_in(dir.path(), &vault)?;
    assert!(!dir.path().join("blobs").join(sha).exists());
    assert_eq!(reopened.save_pack(draft)?.version, 1);
    Ok(())
}

pub(super) fn grant(store: &Store, saved: &Version, confirm: bool) -> Test {
    let run = match store.latest_evaluation_run(&saved.id, saved.version)? {
        Some(run) => run,
        None => report(store, saved)?,
    };
    let snapshot = || store.approval_target(&saved.id, saved.version);
    // Exercise decisions that share a second without changing earlier history.
    store.db.execute_batch(
        "CREATE TEMP TRIGGER stamp_decision AFTER INSERT ON approval
         BEGIN UPDATE approval SET created_at=1 WHERE id=NEW.id; END;",
    )?;
    store.approve_pack(&snapshot()?, &run, false)?;
    store.db.execute("DROP TRIGGER stamp_decision", [])?;
    if confirm {
        for task in ["first", "second", "third"] {
            store.record_pack_trial(&saved.id, saved.version, &saved.content_sha, task)?;
        }
        store.confirm_pack(&snapshot()?, &run)?;
    }
    Ok(())
}

fn decide(store: &Store, saved: &Version, decision: &str) -> Test {
    store.db.execute(
        "INSERT INTO approval(id,pack_id,version,content_sha,scope,decision,decided_by,created_at)
         VALUES(hex(randomblob(16)),?1,?2,?3,'project',?4,
                CASE WHEN ?4='suspend' THEN 'rule' ELSE 'user' END,1)",
        (&saved.id, saved.version, &saved.content_sha, decision),
    )?;
    Ok(())
}

fn activate(store: &Store, saved: &Version) -> Test {
    store.db.execute(
        "UPDATE pack_version SET state=CASE WHEN version=?2 THEN 'active' ELSE 'retired' END
         WHERE pack_id=?1 AND (version=?2 OR state IN ('canary','active'))",
        (&saved.id, saved.version),
    )?;
    store.db.execute(
        "UPDATE pack SET active_version=?2 WHERE id=?1",
        (&saved.id, saved.version),
    )?;
    Ok(())
}

#[test]
fn only_the_selected_version_with_project_approval_can_start_a_task() -> Test {
    let dir = tempfile::tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let first = store.save_pack(example())?;
    let next = store.save_pack(Draft {
        version: 2,
        ..example()
    })?;
    // Even identical content in another version has its own approval.
    grant(&store, &next, false)?;
    activate(&store, &first)?;
    assert!(store.active_packs()?.is_empty());
    grant(&store, &first, false)?;
    store
        .db
        .execute("UPDATE approval SET scope='other' WHERE version=1", [])?;
    assert!(store.active_packs()?.is_empty());
    assert!(store.pinned_pack("cart", 1, &first.content_sha)?.is_none());
    store
        .db
        .execute("UPDATE approval SET scope='project'", [])?;
    for state in [
        "draft",
        "practiced",
        "behavior_verified",
        "suspended",
        "rejected",
        "retired",
    ] {
        store
            .db
            .execute("UPDATE pack_version SET state=?1 WHERE version=1", [state])?;
        assert!(store.active_packs()?.is_empty(), "{state}");
        assert!(
            store.pinned_pack("cart", 1, &first.content_sha)?.is_none(),
            "{state}"
        );
    }
    store
        .db
        .execute("UPDATE pack_version SET state='canary'", [])?;
    let mut expected = first.clone();
    expected.state = "canary".into();
    assert_eq!(store.active_packs()?, [expected.clone()]);
    assert_eq!(
        store.pinned_pack("cart", 1, &first.content_sha)?,
        Some(expected)
    );
    // Simulate a corrupt approval without committing a broken foreign key.
    let tx = store.db.unchecked_transaction()?;
    tx.execute_batch(
        "PRAGMA defer_foreign_keys=ON;
         UPDATE approval SET content_sha=printf('%064d',0) WHERE version=1;",
    )?;
    assert!(store.active_packs()?.is_empty());
    assert!(store.pinned_pack("cart", 1, &first.content_sha)?.is_none());
    tx.rollback()?;
    assert!(matches!(
        store.pinned_pack("cart", 1, &crate::blob::digest(b"other")),
        Err(StoreError::Corrupt)
    ));
    assert!(matches!(
        store.pinned_pack("cart", 3, &first.content_sha),
        Err(StoreError::Corrupt)
    ));
    store
        .db
        .execute("UPDATE pack SET active_version=NULL", [])?;
    assert!(store.active_packs()?.is_empty());
    assert!(store.pinned_pack("cart", 1, &first.content_sha)?.is_none());
    Ok(())
}

#[test]
fn a_pin_survives_replacement_and_rollback_but_never_revocation() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    let first = store.save_pack(example())?;
    grant(&store, &first, true)?;
    let next = store.save_pack(Draft {
        version: 2,
        bytes: b"replacement",
        ..example()
    })?;
    grant(&store, &next, true)?;
    drop(store);

    let store = Store::open_in(dir.path(), &vault)?;
    assert_eq!(store.active_packs()?[0].version, 2);
    let original = store
        .pinned_pack("cart", 1, &first.content_sha)?
        .ok_or("pin lost")?;
    assert_eq!(original.content_sha, first.content_sha);
    decide(&store, &next, "rollback")?;
    activate(&store, &first)?;
    assert_eq!(store.active_packs()?[0].version, 1);
    assert!(store.pinned_pack("cart", 2, &next.content_sha)?.is_some());

    decide(&store, &first, "rollback")?;
    store.db.execute_batch(
        "UPDATE pack SET active_version=NULL;
         UPDATE pack_version SET state='retired';",
    )?;
    assert!(store.active_packs()?.is_empty());
    assert!(store.pinned_pack("cart", 1, &first.content_sha)?.is_some());
    activate(&store, &first)?;
    for decision in ["suspend", "reject"] {
        decide(&store, &first, decision)?;
        decide(&store, &first, "rollback")?;
        assert!(store.active_packs()?.is_empty());
        assert!(store.pinned_pack("cart", 1, &first.content_sha)?.is_none());
        grant(&store, &first, true)?;
        assert_eq!(store.active_packs()?.len(), 1);
    }
    Ok(())
}

pub(super) fn reviewed(
    store: &Store,
    number: u32,
) -> Result<(Version, i64), Box<dyn std::error::Error>> {
    use crate::{consolidation::Quote, evidence::Kind, queue::Control, retrospective::Finding};
    store.set_collection(true)?;
    store.queue_control(Control::Enable)?;
    let session = store.create_session()?;
    let text = "Fix code.rs.";
    let id = store
        .collect(&session, 1, Kind::Correction, text, &"".into())?
        .ok_or("source")?;
    store.collect(
        &session,
        2,
        Kind::Correction,
        "Additional context.",
        &"".into(),
    )?;
    let job = store.schedule_review()?.ok_or("job")?;
    let finding = Finding {
        cause: "Check failed.".into(),
        quotes: vec![Quote {
            id,
            quote: text.into(),
        }],
    };
    assert!(store.save_review(store.review_page(&job, false)?, Some(finding))?);
    assert!(store.offer_pack(
        job.id,
        &crate::blob::digest(format!("check/{number}.rs").as_bytes())
    )?);
    let offer = store.pack_proposals()?.pop().ok_or("offer")?;
    let saved = store.save_pack(Draft {
        offer_id: Some(offer.id),
        version: number,
        ..example()
    })?;
    Ok((saved, id))
}

#[test]
fn a_reviewed_pack_loses_authority_if_any_source_is_removed_or_the_offer_is_rejected() -> Test {
    for reject in [false, true] {
        let dir = tempfile::tempdir()?;
        let store = Store::open_in(dir.path(), &Vault::default())?;
        let (saved, id) = reviewed(&store, 1)?;
        grant(&store, &saved, true)?;
        assert_eq!(store.active_packs()?.len(), 1);
        if reject {
            let offer = saved.offer_id.ok_or("offer")?;
            assert!(
                store
                    .reject_pack(offer, "Already covered.", &"".into())
                    .is_err()
            );
            assert_eq!(store.active_packs()?.len(), 1);
            // An earlier database may already contain a rejection of an active offer.
            store.db.execute(
                "INSERT INTO pack_rejection SELECT digest,X'00' FROM pack_offer WHERE id=?1",
                [offer],
            )?;
        } else {
            store.db.execute("DELETE FROM evidence WHERE id=?1", [id])?;
            assert!(
                store
                    .db
                    .prepare("SELECT 1 FROM pack_evidence")?
                    .exists([])?
            );
        }
        assert!(store.active_packs()?.is_empty());
        assert!(store.pinned_pack("cart", 1, &saved.content_sha)?.is_none());
    }
    Ok(())
}

#[test]
fn cached_answers_are_stable_project_local_and_bound_to_their_key() -> Test {
    let dir = tempfile::tempdir()?;
    let other = tempfile::tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    let key = crate::blob::digest(b"first");
    let second = crate::blob::digest(b"second");
    assert_eq!(store.pack_answer(&key)?, None);
    store.cache_pack_answer(&key, "yes")?;
    store.cache_pack_answer(&key, "no")?;
    store.cache_pack_answer(&second, "uncertain")?;
    drop(store);
    let store = Store::open_in(dir.path(), &vault)?;
    assert_eq!(store.pack_answer(&key)?.as_deref(), Some("yes"));
    assert_eq!(store.pack_answer(&second)?.as_deref(), Some("uncertain"));
    let foreign = Store::open_in(other.path(), &vault)?;
    assert_eq!(foreign.pack_answer(&key)?, None);
    foreign.cache_pack_answer(&key, "no")?;
    assert_eq!(foreign.pack_answer(&key)?.as_deref(), Some("no"));
    store.db.execute(
        "UPDATE pack_answer SET answer=(SELECT answer FROM pack_answer WHERE digest=?1)
         WHERE digest=?2",
        (&second, &key),
    )?;
    assert!(matches!(store.pack_answer(&key), Err(StoreError::Corrupt)));
    Ok(())
}

#[test]
fn the_cache_rejects_raw_questions_and_unstructured_answers() -> Test {
    let dir = tempfile::tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    for key in [
        "private question".to_owned(),
        "f".repeat(63),
        "A".repeat(64),
        "g".repeat(64),
    ] {
        assert!(store.pack_answer(&key).is_err());
        assert!(store.cache_pack_answer(&key, "no").is_err());
    }
    let key = crate::blob::digest(b"valid");
    assert!(
        store
            .cache_pack_answer(&key, "yes with extra text")
            .is_err()
    );
    assert_eq!(store.pack_answer(&key)?, None);
    Ok(())
}
