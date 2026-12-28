use super::*;
use secrecy::SecretString;
use tempfile::tempdir;

fn draft(store: &Store, version: u32) -> Result<Version, StoreError> {
    store.save_pack(Draft {
        version,
        ..example()
    })
}

#[test]
fn rollback_follows_approval_order_and_keeps_live_task_pins() -> Test {
    let dir = tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    let one = draft(&store, 1)?;
    let two = draft(&store, 2)?;
    let three = draft(&store, 3)?;
    let ignored = draft(&store, 4)?;
    grant(&store, &three, true)?;
    grant(&store, &one, false)?;
    store.record_pack_trial("cart", 1, &one.content_sha, "matched")?;
    let trial = store.approval_target("cart", 1)?;
    let latest = report(&store, &two)?;
    let target = store.approval_target("cart", 2)?;
    store.approve_pack(&target, &latest, true)?;
    let rollback = store.rollback_pack("cart")?;
    assert_eq!(rollback.selected, Some(1));
    assert_eq!(rollback.version, 2);
    assert_eq!(rollback.actor, "user");
    assert_eq!(rollback.report, Some(latest.id));
    assert_eq!(rollback.report_revision, Some(latest.revision));
    assert_eq!(rollback.effect_claim, "positive");
    assert_eq!(rollback.selected_effect_claim.as_deref(), Some("unproven"));
    assert_eq!(store.active_packs()?[0].state, "canary");
    let restored = store.approval_target("cart", 1)?;
    assert_eq!(restored.decision, trial.decision);
    assert_eq!(restored.uses, 1);
    assert_eq!(store.rollback_pack("cart")?.selected, Some(3));
    assert_eq!(store.active_packs()?[0].state, "active");
    assert_eq!(store.rollback_pack("cart")?.selected, None);
    assert!(store.rollback_pack("cart").is_err());
    drop(store);
    let store = Store::open_in(dir.path(), &vault)?;
    assert!(store.active_packs()?.is_empty());
    for v in [one, two, three] {
        assert!(
            store
                .pinned_pack("cart", v.version, &v.content_sha)?
                .is_some()
        );
    }
    assert!(
        store
            .pinned_pack("cart", 4, &ignored.content_sha)?
            .is_none()
    );
    let history = store.pack_decisions("cart")?;
    assert_eq!(history[4], rollback);
    assert_eq!(
        history
            .iter()
            .map(|d| d.action.as_str())
            .collect::<Vec<_>>(),
        [
            "approve", "confirm", "approve", "approve", "rollback", "rollback", "rollback"
        ]
    );
    Ok(())
}

#[test]
fn disable_withdraws_pins_and_rollback_skips_stale_and_suspended_grants() -> Test {
    let dir = tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let original = draft(&store, 1)?;
    grant(&store, &original, false)?;
    let disabled = draft(&store, 2)?;
    grant(&store, &disabled, true)?;
    let decision = store.disable_pack("cart")?;
    assert_eq!(decision.action, "disable");
    assert_eq!(decision.selected, None);
    assert!(store.active_packs()?.is_empty());
    assert!(store.disable_pack("cart").is_err());
    assert!(
        store
            .pinned_pack("cart", 2, &disabled.content_sha)?
            .is_none()
    );
    let stale = draft(&store, 3)?;
    grant(&store, &stale, false)?;
    let latest = draft(&store, 4)?;
    grant(&store, &latest, true)?;
    report(&store, &stale)?;
    assert_eq!(store.rollback_pack("cart")?.selected, Some(1));
    assert_eq!(store.active_packs()?[0].version, 1);
    assert!(
        store
            .pinned_pack("cart", 2, &disabled.content_sha)?
            .is_none()
    );
    assert!(store.pinned_pack("cart", 3, &stale.content_sha)?.is_none());
    Ok(())
}

#[test]
fn rejected_drafts_keep_encrypted_reasons_and_never_change_the_selection() -> Test {
    let dir = tempdir()?;
    let second = tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    let first = draft(&store, 1)?;
    grant(&store, &first, false)?;
    let second_draft = draft(&store, 2)?;
    let secret = SecretString::from("synthetic-secret-value");
    let reject = |v, text| store.reject_pack_version("cart", v, text, &secret);
    for reason in ["", "bad\nline", "synthetic-secret-value", "[REDACTED]"] {
        assert!(reject(2, reason).is_err());
    }
    assert!(reject(1, "Already active").is_err());
    let reason = "Private regression rationale.";
    let decision = reject(2, reason)?;
    assert_eq!(decision.action, "reject");
    assert_eq!(decision.selected, Some(1));
    assert_eq!(decision.reason.as_deref(), Some(reason));
    assert_eq!(decision.content_sha, second_draft.content_sha);
    assert!(reject(2, "Replace").is_err());
    assert_eq!(store.active_packs()?[0].version, 1);
    assert_eq!(store.pack_versions()?[0].state, "rejected");
    drop(store);
    let bytes = std::fs::read(dir.path().join("state.db"))?;
    assert!(!bytes.windows(reason.len()).any(|w| w == reason.as_bytes()));
    let store = Store::open_in(dir.path(), &vault)?;
    assert_eq!(store.pack_decisions("cart")?.last(), Some(&decision));
    let other = Store::open_in(second.path(), &vault)?;
    draft(&other, 1)?;
    assert!(other.pack_decisions("cart")?.is_empty());
    Ok(())
}

#[test]
fn a_failed_switch_keeps_both_the_pointer_and_authenticated_history() -> Test {
    let dir = tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    grant(&store, &draft(&store, 1)?, true)?;
    grant(&store, &draft(&store, 2)?, false)?;
    let before = store.pack_decisions("cart")?;
    store.db.execute_batch(
        "CREATE TEMP TRIGGER abort_audit AFTER INSERT ON pack_decision
         BEGIN SELECT RAISE(ABORT,'stop'); END;",
    )?;
    assert!(store.rollback_pack("cart").is_err());
    assert!(store.disable_pack("cart").is_err());
    assert_eq!(store.active_packs()?[0].version, 2);
    assert_eq!(store.pack_decisions("cart")?, before);
    store.db.execute_batch(
        "DROP TRIGGER abort_audit;
         UPDATE pack_decision SET sealed=(SELECT sealed FROM pack_decision WHERE seq=1) WHERE seq=2;",
    )?;
    assert!(matches!(
        store.pack_decisions("cart"),
        Err(StoreError::Corrupt)
    ));
    Ok(())
}

#[test]
fn approved_trials_are_protected_from_both_rejection_entry_points() -> Test {
    for via_queue in [true, false] {
        let dir = tempdir()?;
        let store = Store::open_in(dir.path(), &Vault::default())?;
        let (trial, _) = reviewed(&store, 1)?;
        grant(&store, &trial, false)?;
        let (pending, proof) = reviewed(&store, 2)?;
        let key = "".into();
        let reason = "Too specific.";
        assert!(
            store
                .reject_pack(trial.offer_id.ok_or("trial")?, reason, &key)
                .is_err()
        );
        assert!(store.reject_pack_version("cart", 1, reason, &key).is_err());
        if via_queue {
            store.reject_pack(pending.offer_id.ok_or("offer")?, reason, &key)?;
        } else {
            store.reject_pack_version("cart", 2, reason, &key)?;
        }
        let records = store.pack_decisions("cart")?;
        assert_eq!(records.len(), 2);
        assert_eq!(records[1].review, pending.review_id);
        assert!(records[1].evidence.contains(&proof));
        assert_eq!(records[1].reason.as_deref(), Some(reason));
        assert_eq!(store.rejected_packs()?[0].reason, reason);
        assert_eq!(store.pack_proposals()?.len(), 1);
        assert_eq!(store.active_packs()?[0].version, 1);
        assert_eq!(store.pack_versions()?[0].state, "rejected");
    }
    Ok(())
}

#[test]
fn an_upgrade_snapshots_earlier_approvals_once_and_survives_source_removal() -> Test {
    let dir = tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    let (old, source) = reviewed(&store, 1)?;
    grant(&store, &old, true)?;
    let history = store.pack_decisions("cart")?;
    assert_eq!(history.len(), 2);
    store.db.execute_batch(
        "ALTER TABLE session DROP COLUMN journal_since;
         DROP TRIGGER withdraw_pack_source;
         DROP TABLE pack_withdrawal;
         DROP TABLE pack_use;
         DROP TABLE pack_decision;
         DROP TABLE pack_decision_import;
         PRAGMA user_version=16;",
    )?;
    drop(store);
    let store = crate::eval::runs::catalog(dir.path(), &vault)?;
    assert_eq!(store.pack_decisions("cart")?, history);
    assert_eq!(store.active_packs()?[0].version, 1);
    store
        .db
        .execute("DELETE FROM evidence WHERE id=?1", [source])?;
    store.remove_evaluation(store.evaluations()?[0].id)?;
    drop(store);
    let store = Store::open_in(dir.path(), &vault)?;
    store.db.execute_batch("PRAGMA query_only=ON;")?;
    let decisions = store.pack_decisions("cart")?;
    assert_eq!(decisions[..history.len()], history);
    assert_eq!(decisions.len(), 3);
    let last = &decisions[2];
    assert_eq!(last.actor, "rule");
    assert_eq!(last.reason.as_deref(), Some("evidence_removed"));
    assert_eq!(last.evidence, history[0].evidence);
    assert_eq!(last.report, history[0].report);
    assert_eq!(last.report_revision, history[0].report_revision);
    assert_eq!(store.pack_notices()?[0].reason, "evidence_removed");
    assert!(store.active_packs()?.is_empty());
    Ok(())
}

#[test]
fn a_withdrawn_review_cannot_be_restored_by_rollback() -> Test {
    let dir = tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let (withdrawn, source) = reviewed(&store, 1)?;
    grant(&store, &withdrawn, true)?;
    let (current, _) = reviewed(&store, 2)?;
    grant(&store, &current, false)?;
    store
        .db
        .execute("DELETE FROM evidence WHERE id=?1", [source])?;
    assert_eq!(store.active_packs()?[0].version, 2);
    assert_eq!(
        store.pack_version("cart", 1)?.ok_or("old")?.state,
        "suspended"
    );
    assert_eq!(store.rollback_pack("cart")?.selected, None);
    assert!(store.active_packs()?.is_empty());
    assert!(
        store
            .pinned_pack("cart", 1, &withdrawn.content_sha)?
            .is_none()
    );
    assert!(
        store
            .pinned_pack("cart", 2, &current.content_sha)?
            .is_some()
    );
    assert!(store.pack_decisions("cart")?[0].evidence.contains(&source));
    Ok(())
}
