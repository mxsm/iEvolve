use super::*;

#[test]
fn a_user_confirms_only_the_selected_canary_after_distinct_task_matches() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    let draft = store.save_pack(example())?;
    assert!(store.approval_target("cart", 1).is_err());
    let run = report(&store, &draft)?;
    let target = store.approval_target("cart", 1)?;
    assert_eq!(target.decision, None);
    assert!(store.confirm_pack(&target, &run).is_err());
    let trial = store.approve_pack(&target, &run, true)?;
    assert_eq!(trial.state, "canary");
    assert_eq!(trial.effect_claim, "positive");
    assert!(store.approve_pack(&target, &run, true).is_err());
    assert_eq!(
        store.active_packs()?.as_slice(),
        std::slice::from_ref(&trial)
    );
    let count = || store.approval_target("cart", 1);
    let initial = count()?;
    assert!(initial.decision.is_some());
    assert_eq!(initial.active, Some(1));
    assert_eq!(initial.uses, 0);
    assert!(store.approve_pack(&initial, &run, true).is_err());
    store.record_pack_trial("cart", 1, "wrong digest", "ignored")?;
    store.record_pack_trial("cart", 2, &trial.content_sha, "ignored")?;
    assert_eq!(count()?, initial);
    for task in ["private task one", "private task one", "two"] {
        store.record_pack_trial("cart", 1, &trial.content_sha, task)?;
    }
    let early = count()?;
    assert_eq!(early.uses, 2);
    assert!(store.confirm_pack(&early, &run).is_err());
    drop(store);

    let store = Store::open_in(dir.path(), &vault)?;
    store.record_pack_trial("cart", 1, &trial.content_sha, "two")?;
    store.record_pack_trial("cart", 1, &trial.content_sha, "three")?;
    assert!(store.confirm_pack(&early, &run).is_err());
    let ready = store.approval_target("cart", 1)?;
    assert_eq!(ready.uses, TRIAL_USES);
    store.db.execute_batch(
        "CREATE TEMP TRIGGER fail_confirm AFTER UPDATE OF state ON pack_version
         BEGIN SELECT RAISE(ABORT,'interrupted'); END;",
    )?;
    assert!(store.confirm_pack(&ready, &run).is_err());
    assert_eq!(store.approval_target("cart", 1)?, ready);
    store.db.execute("DROP TRIGGER fail_confirm", [])?;
    let confirmed = store.confirm_pack(&ready, &run)?;
    assert_eq!(confirmed.state, "active");
    assert_eq!(confirmed.effect_claim, "positive");
    assert!(store.confirm_pack(&ready, &run).is_err());
    store.record_pack_trial("cart", 1, &trial.content_sha, "four")?;
    drop(store);

    let store = Store::open_in(dir.path(), &vault)?;
    assert_eq!(store.active_packs()?, [confirmed]);
    assert_eq!(store.approval_target("cart", 1)?.uses, TRIAL_USES);
    drop(store);
    let db = std::fs::read(dir.path().join("state.db"))?;
    for marker in ["private task one", "private comparison receipts"] {
        assert!(!db.windows(marker.len()).any(|s| s == marker.as_bytes()));
    }
    Ok(())
}

#[test]
fn the_decision_requires_matching_report_benefit_and_bundle() -> Test {
    let dir = tempfile::tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let draft = store.save_pack(example())?;
    let run = report(&store, &draft)?;
    let target = store.approval_target("cart", 1)?;
    let trial = store.approve_pack(&target, &run, true)?;
    for change in [
        "UPDATE approval_report SET report_sha=printf('%064d',0)",
        "UPDATE pack_version SET effect_claim='unproven'",
        "UPDATE pack_version SET state='active'",
        "UPDATE pack_version SET state='suspended'",
        "UPDATE pack SET active_version=NULL",
    ] {
        let tx = store.db.unchecked_transaction()?;
        tx.execute(change, [])?;
        let changed = store.pack_versions()?.pop().ok_or("pack")?;
        assert!(store.approved_id(&changed)?.is_none(), "{change}");
        assert!(store.active_packs()?.is_empty(), "{change}");
        tx.rollback()?;
    }
    assert!(store.approved_id(&trial)?.is_some());
    std::fs::write(dir.path().join("blobs").join(&draft.content_sha), b"wrong")?;
    assert!(matches!(store.active_packs(), Err(StoreError::Corrupt)));
    assert!(store.approval_target("cart", 1).is_err());
    Ok(())
}

#[test]
fn changing_the_report_invalidates_approval_and_starts_a_new_trial() -> Test {
    let dir = tempfile::tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let draft = store.save_pack(example())?;
    let mut first = report(&store, &draft)?;
    let target = store.approval_target("cart", 1)?;
    first.body.push(0);
    assert!(store.approve_pack(&target, &first, true).is_err());
    first.body.pop();
    let revised = store.update_evaluation_run(first.id, first.revision, b"revised", &[])?;
    assert!(store.approve_pack(&target, &first, false).is_err());
    assert!(store.approve_pack(&target, &revised, false).is_err());
    let target = store.approval_target("cart", 1)?;
    assert!(store.approve_pack(&target, &first, false).is_err());
    let trial = store.approve_pack(&target, &revised, false)?;
    assert_eq!(trial.effect_claim, "unproven");
    for task in ["one", "two", "three"] {
        store.record_pack_trial("cart", 1, &draft.content_sha, task)?;
    }
    let ready = store.approval_target("cart", 1)?;
    let changed = store.update_evaluation_run(first.id, revised.revision, b"revised", &[])?;
    assert!(store.confirm_pack(&ready, &revised).is_err());
    assert!(store.active_packs()?.is_empty());
    assert!(store.pinned_pack("cart", 1, &draft.content_sha)?.is_none());
    let next = store.approval_target("cart", 1)?;
    assert!(next.decision.is_none());
    assert!(store.confirm_pack(&next, &changed).is_err());
    store.approve_pack(&next, &changed, false)?;
    let restarted = store.approval_target("cart", 1)?;
    assert_ne!(restarted.decision, ready.decision);
    assert_eq!(restarted.uses, 0);
    store.record_pack_trial("cart", 1, &draft.content_sha, "one")?;
    assert_eq!(store.approval_target("cart", 1)?.uses, 1);
    let replacement = report(&store, &draft)?;
    assert!(store.active_packs()?.is_empty());
    assert!(store.approve_pack(&restarted, &replacement, false).is_err());
    let target = store.approval_target("cart", 1)?;
    store.approve_pack(&target, &replacement, false)?;
    store.remove_evaluation(store.evaluations()?[0].id)?;
    assert!(store.active_packs()?.is_empty());
    assert!(store.approval_target("cart", 1).is_err());
    Ok(())
}

#[test]
fn a_project_decision_does_not_authorize_another_store_or_a_damaged_report() -> Test {
    let dir = tempfile::tempdir()?;
    let other = tempfile::tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    let second = Store::open_in(other.path(), &vault)?;
    let draft = store.save_pack(example())?;
    let run = report(&store, &draft)?;
    let foreign = report(&second, &second.save_pack(example())?)?;
    let target = store.approval_target("cart", 1)?;
    assert!(second.approve_pack(&target, &foreign, false).is_err());
    assert!(second.active_packs()?.is_empty());
    store.approve_pack(&target, &run, false)?;
    store.db.execute(
        "UPDATE evaluation_run SET sealed=zeroblob(length(sealed))",
        [],
    )?;
    assert!(matches!(store.active_packs(), Err(StoreError::Corrupt)));
    assert!(store.pinned_pack("cart", 1, &draft.content_sha).is_err());
    assert!(store.approval_target("cart", 1).is_err());
    Ok(())
}

#[test]
fn changing_or_withdrawing_a_comparison_clears_the_benefit_claim() -> Test {
    for change in ["new", "revision", "withdraw", "delete"] {
        let dir = tempfile::tempdir()?;
        let store = Store::open_in(dir.path(), &Vault::default())?;
        let draft = store.save_pack(example())?;
        let run = report(&store, &draft)?;
        let target = store.approval_target("cart", 1)?;
        let trial = store.approve_pack(&target, &run, true)?;
        assert!(store.approved_id(&trial)?.is_some());
        match change {
            "new" => {
                let later = report(&store, &draft)?;
                assert_eq!(
                    store.approval_target("cart", 1)?.version.effect_claim,
                    "unproven"
                );
                // Removing a newer run cannot resurrect a superseded grant.
                store
                    .db
                    .execute("DELETE FROM evaluation_run WHERE id=?1", [later.id])?;
            }
            "revision" => {
                store.update_evaluation_run(run.id, run.revision, b"changed", &[])?;
                assert_eq!(
                    store.approval_target("cart", 1)?.version.effect_claim,
                    "unproven"
                );
            }
            "withdraw" => store.remove_evaluation(store.evaluations()?[0].id)?,
            _ => {
                store
                    .db
                    .execute("DELETE FROM evaluation_run WHERE id=?1", [run.id])?;
            }
        }
        assert_eq!(
            store.pack_versions()?[0].effect_claim,
            "unproven",
            "{change}"
        );
        assert!(store.approved_id(&trial)?.is_none());
        assert!(store.active_packs()?.is_empty());
    }
    Ok(())
}

#[test]
fn an_unbound_approval_never_selects_even_with_a_valid_report() -> Test {
    let dir = tempfile::tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let draft = store.save_pack(example())?;
    report(&store, &draft)?;
    store.db.execute_batch(
        "INSERT INTO approval(id,pack_id,version,content_sha,scope,decision,decided_by)
         SELECT 'old',pack_id,version,content_sha,'project','approve','user' FROM pack_version;
         UPDATE pack_version SET state='active';
         UPDATE pack SET active_version=1;",
    )?;
    assert!(store.active_packs()?.is_empty());
    assert!(store.pinned_pack("cart", 1, &draft.content_sha)?.is_none());
    Ok(())
}

#[test]
fn a_failed_switch_keeps_the_previous_pointer_version_and_decision() -> Test {
    let dir = tempfile::tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let first = store.save_pack(example())?;
    let first_report = report(&store, &first)?;
    let before = store.approval_target("cart", 1)?;
    let canary = store.approve_pack(&before, &first_report, false)?;
    let new = store.save_pack(Draft {
        version: 2,
        bytes: b"second draft",
        ..example()
    })?;
    let latest = report(&store, &new)?;
    let next = store.approval_target("cart", 2)?;
    store.db.execute_batch(
        "CREATE TEMP TRIGGER fail_switch AFTER UPDATE OF active_version ON pack
         BEGIN SELECT RAISE(ABORT,'interrupted'); END;",
    )?;
    assert!(store.approve_pack(&next, &latest, true).is_err());
    assert_eq!(store.active_packs()?, [canary]);
    assert_eq!(store.approval_target("cart", 2)?, next);
    assert!(
        !store
            .db
            .prepare("SELECT 1 FROM approval WHERE version=2")?
            .exists([])?
    );
    store.db.execute("DROP TRIGGER fail_switch", [])?;
    let selected = store.approve_pack(&next, &latest, true)?;
    assert_eq!(store.active_packs()?, [selected]);
    store.record_pack_trial("cart", 1, &first.content_sha, "stale")?;
    assert_eq!(store.approval_target("cart", 1)?.uses, 0);
    let pin = store
        .pinned_pack("cart", 1, &first.content_sha)?
        .ok_or("pin lost")?;
    assert_eq!(pin.state, "retired");
    Ok(())
}
