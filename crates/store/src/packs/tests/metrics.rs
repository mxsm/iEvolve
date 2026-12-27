use super::*;
use tempfile::tempdir;

fn trial(store: &Store) -> Result<(Version, String), Box<dyn std::error::Error>> {
    grant(store, &store.save_pack(example())?, false)?;
    let version = store.active_packs()?.pop().ok_or("canary")?;
    let approval = store.approved_id(&version)?.ok_or("approval")?;
    Ok((version, approval))
}

fn triggered() -> Measurements {
    Measurements {
        triggered: true,
        skips: 1,
        findings: 2,
        extra_ms: 13,
        extra_tokens: 21,
        estimated_tokens: 5,
        unchanged: Some(true),
    }
}

#[test]
fn an_external_receipt_is_immutable_and_an_idle_pack_leaves_no_observation() -> Test {
    let dir = tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let (v, approval) = trial(&store)?;
    let idle = Measurements {
        extra_ms: 50,
        ..Default::default()
    };
    store.record_pack_use(&v, &approval, "idle", &idle)?;
    assert!(store.pack_uses("cart")?.is_empty());
    let receipt = "external-task";
    store.record_pack_use(&v, &approval, receipt, &triggered())?;
    let number = store.pack_uses("cart")?[0].number;
    let original = store.mark_pack_wrong("cart", number)?;
    store.record_pack_use(&v, &approval, receipt, &triggered())?;
    store.record_pack_use(
        &v,
        &approval,
        receipt,
        &Measurements {
            unchanged: Some(false),
            ..triggered()
        },
    )?;
    assert_eq!(store.pack_uses("cart")?, [original]);
    Ok(())
}

#[test]
fn feedback_is_explicit_and_cannot_target_a_skip_or_a_different_pack() -> Test {
    let dir = tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let (v, approval) = trial(&store)?;
    store.save_pack(Draft {
        id: "other",
        ..example()
    })?;
    let skip = Measurements {
        skips: 1,
        unchanged: Some(true),
        ..Default::default()
    };
    store.record_pack_use(&v, &approval, "skip", &skip)?;
    let skipped = store.pack_uses("cart")?.pop().ok_or("skip")?;
    assert_eq!(skipped.measured.unchanged, None);
    assert!(!skipped.misfire());
    for number in [-1, 0, skipped.number, skipped.number + 1] {
        assert!(store.mark_pack_wrong("cart", number).is_err());
    }
    store.record_pack_use(&v, &approval, "hit", &triggered())?;
    let uses = store.pack_uses("cart")?;
    assert_eq!(uses[1], skipped);
    let hit = &uses[0];
    assert!(hit.number > skipped.number && !hit.wrong && hit.misfire());
    assert!(store.mark_pack_wrong("other", hit.number).is_err());
    let wrong = store.mark_pack_wrong("cart", hit.number)?;
    assert!(wrong.wrong && wrong.misfire());
    assert_eq!(store.mark_pack_wrong("cart", hit.number)?, wrong);
    assert_eq!(
        store
            .pack_uses("cart")?
            .iter()
            .filter(|u| u.misfire())
            .count(),
        1
    );
    let resumed = Measurements {
        triggered: true,
        ..Default::default()
    };
    store.record_pack_use(&v, &approval, "skip", &resumed)?;
    store.record_pack_use(&v, &approval, "skip", &skip)?;
    let merged = store.pack_uses("cart")?.pop().ok_or("resumed")?;
    assert_eq!(merged.number, skipped.number);
    assert!(merged.measured.triggered && !merged.misfire());
    assert_eq!(merged.measured.skips, 2);
    assert_eq!(store.approval_target("cart", 1)?.uses, 0);
    Ok(())
}

#[test]
fn a_failed_write_never_leaves_an_empty_row_or_loses_earlier_feedback() -> Test {
    let dir = tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let (v, approval) = trial(&store)?;
    store.record_pack_use(&v, &approval, "native", &triggered())?;
    let number = store.pack_uses("cart")?[0].number;
    let original = store.mark_pack_wrong("cart", number)?;
    store.db.execute_batch(
        "CREATE TEMP TRIGGER fail_metrics BEFORE UPDATE ON pack_use
         BEGIN SELECT RAISE(ABORT, 'interrupted'); END;",
    )?;
    for task in ["new", "native"] {
        assert!(
            store
                .record_pack_use(&v, &approval, task, &triggered())
                .is_err()
        );
    }
    assert_eq!(store.pack_uses("cart")?, [original]);
    Ok(())
}

#[test]
fn resumption_saturates_counters_and_preserves_the_serial_and_feedback() -> Test {
    let dir = tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    let (v, approval) = trial(&store)?;
    let key = "synthetic private task/path.rs";
    store.record_pack_use(&v, &approval, key, &triggered())?;
    let first = store.pack_uses("cart")?.pop().ok_or("use")?;
    store.mark_pack_wrong("cart", first.number)?;
    drop(store);

    let store = Store::open_in(dir.path(), &vault)?;
    for unchanged in [Some(false), None, Some(true)] {
        let segment = Measurements {
            extra_ms: u64::MAX,
            unchanged,
            ..triggered()
        };
        store.record_pack_use(&v, &approval, key, &segment)?;
    }
    let [saved] = store
        .pack_uses("cart")?
        .try_into()
        .map_err(|_| "one task")?;
    assert_eq!(saved.number, first.number);
    assert_eq!(saved.created_at, first.created_at);
    assert!(saved.wrong && saved.misfire());
    assert_eq!(
        saved.measured,
        Measurements {
            triggered: true,
            skips: 4,
            findings: 8,
            extra_ms: u64::MAX,
            extra_tokens: 84,
            estimated_tokens: 20,
            unchanged: Some(false),
        }
    );
    assert!(!serde_json::to_string(&saved)?.contains(key));
    drop(store);
    let bytes = std::fs::read(dir.path().join("state.db"))?;
    for marker in [key, "estimated_tokens", "extra_ms"] {
        assert!(!bytes.windows(marker.len()).any(|w| w == marker.as_bytes()));
    }
    Ok(())
}

#[test]
fn the_exact_live_project_decision_owns_each_task_observation() -> Test {
    let dir = tempdir()?;
    let other = tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    let second = Store::open_in(other.path(), &vault)?;
    let (v, approval) = trial(&store)?;
    let (foreign, _) = trial(&second)?;
    assert!(
        second
            .record_pack_use(&foreign, &approval, "hit", &triggered())
            .is_err()
    );
    assert!(second.pack_uses("cart")?.is_empty());
    let mut wrong = v.clone();
    wrong.content_sha = crate::blob::digest(b"other");
    assert!(
        store
            .record_pack_use(&wrong, &approval, "hit", &triggered())
            .is_err()
    );
    assert!(
        store
            .record_pack_use(&v, &approval, " ", &triggered())
            .is_err()
    );
    store.record_pack_use(&v, &approval, "hit", &triggered())?;
    let new_report = report(&store, &v)?;
    assert!(
        store
            .record_pack_use(&v, &approval, "hit", &triggered())
            .is_err()
    );
    let target = store.approval_target("cart", 1)?;
    let newer = store.approve_pack(&target, &new_report, true)?;
    let fresh = store.approved_id(&newer)?.ok_or("new approval")?;
    assert!(
        store
            .record_pack_use(&newer, &approval, "hit", &triggered())
            .is_err()
    );
    store.record_pack_use(&newer, &fresh, "hit", &triggered())?;
    store.disable_pack("cart")?;
    assert!(
        store
            .record_pack_use(&newer, &fresh, "hit", &triggered())
            .is_err()
    );
    store.db.execute_batch("PRAGMA query_only=ON;")?;
    let uses = store.pack_uses("cart")?;
    assert_eq!(uses.len(), 2);
    assert_eq!(uses[0].effect_claim, "positive");
    assert_eq!(uses[1].effect_claim, "unproven");
    Ok(())
}

#[test]
fn a_damaged_observation_cannot_be_displayed_merged_or_marked() -> Test {
    let dir = tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let (v, approval) = trial(&store)?;
    for key in ["first", "second"] {
        store.record_pack_use(
            &v,
            &approval,
            key,
            &Measurements {
                unchanged: Some(false),
                ..triggered()
            },
        )?;
    }
    store.db.execute(
        "UPDATE pack_use SET sealed=(SELECT sealed FROM pack_use WHERE number=1) WHERE number=2",
        [],
    )?;
    assert!(matches!(store.pack_uses("cart"), Err(StoreError::Corrupt)));
    assert!(matches!(
        store.mark_pack_wrong("cart", 2),
        Err(StoreError::Corrupt)
    ));
    assert!(matches!(
        store.record_pack_use(&v, &approval, "second", &triggered()),
        Err(StoreError::Corrupt)
    ));
    Ok(())
}
