use super::*;
use tempfile::tempdir;

type ResultOf<T> = Result<T, Box<dyn std::error::Error>>;

fn select(store: &Store, active: bool) -> ResultOf<(Version, String)> {
    grant(store, &store.save_pack(example())?, active)?;
    let v = store.active_packs()?.pop().ok_or("selected pack")?;
    let approval = store.approved_id(&v)?.ok_or("approval")?;
    Ok((v, approval))
}

fn hit(misfire: bool) -> Measurements {
    Measurements {
        triggered: true,
        unchanged: Some(misfire),
        ..Default::default()
    }
}

#[test]
fn automatic_and_explicit_misfires_count_once_and_suspend_in_the_feedback_transaction() -> Test {
    for active in [false, true] {
        let dir = tempdir()?;
        let vault = Vault::default();
        let store = Store::open_in(dir.path(), &vault)?;
        let (v, approval) = select(&store, active)?;
        let threshold = if active { 4 } else { 2 };
        for i in 1..threshold {
            store.record_pack_use(&v, &approval, &format!("bad-{i}"), &hit(true))?;
            let n = store.pack_uses("cart")?[0].number;
            store.mark_pack_wrong("cart", n)?;
        }
        assert_eq!(store.active_packs()?.len(), 1);
        store.record_pack_use(&v, &approval, "last", &hit(false))?;
        let last = store.pack_uses("cart")?[0].number;
        store.db.execute_batch(
            "CREATE TEMP TRIGGER fail_rule BEFORE INSERT ON pack_decision
             BEGIN SELECT RAISE(ABORT,'interrupted'); END;",
        )?;
        assert!(store.mark_pack_wrong("cart", last).is_err());
        assert!(!store.pack_uses("cart")?[0].wrong);
        assert_eq!(store.active_packs()?.len(), 1);
        store.db.execute("DROP TRIGGER fail_rule", [])?;
        store.mark_pack_wrong("cart", last)?;
        store.mark_pack_wrong("cart", last)?;
        assert!(store.active_packs()?.is_empty());
        assert!(store.pinned_pack("cart", 1, &v.content_sha)?.is_none());
        let notices = store.pack_notices()?;
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].reason, "misfires");
        drop(store);
        let store = crate::eval::runs::catalog(dir.path(), &vault)?;
        store.db.execute_batch("PRAGMA query_only=ON;")?;
        assert_eq!(store.pack_notices()?, notices);
        let decisions = store.pack_decisions("cart")?;
        assert_eq!(decisions.iter().filter(|d| d.actor == "rule").count(), 1);
        let last = decisions.last().ok_or("suspension")?;
        assert_eq!(last.action, "disable");
        assert_eq!(last.reason.as_deref(), Some("misfires"));
        assert_eq!(last.approval_id, Some(approval));
        assert_eq!(last.report, decisions[0].report);
    }
    Ok(())
}

#[test]
fn only_recent_triggers_count_including_old_skips_that_later_trigger() -> Test {
    for (active, window, threshold) in [(false, 10, 2), (true, 20, 4)] {
        let dir = tempdir()?;
        let store = Store::open_in(dir.path(), &Vault::default())?;
        let (v, approval) = select(&store, active)?;
        let skip = Measurements {
            skips: 1,
            ..Default::default()
        };
        store.record_pack_use(&v, &approval, "late", &skip)?;
        store.record_pack_use(&v, &approval, "old", &hit(false))?;
        let old = store.pack_uses("cart")?[0].number;
        for i in 0..window {
            store.record_pack_use(
                &v,
                &approval,
                &format!("t{i}"),
                &hit(i > window - threshold),
            )?;
        }
        store.mark_pack_wrong("cart", old)?;
        for i in 0..window {
            store.record_pack_use(&v, &approval, &format!("skip-{i}"), &skip)?;
        }
        assert_eq!(store.active_packs()?.len(), 1);
        store.record_pack_use(&v, &approval, "late", &hit(true))?;
        assert!(store.active_packs()?.is_empty());
        assert_eq!(store.pack_notices()?[0].reason, "misfires");
    }
    Ok(())
}

#[test]
fn attributed_failure_requires_the_exact_live_selection_and_a_replacement_resolves_the_notice()
-> Test {
    let dir = tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let (v, approval) = select(&store, false)?;
    let sha = &v.content_sha;
    assert!(!store.suspend_pack_failure("cart", 1, "other", &approval)?);
    assert!(!store.suspend_pack_failure("cart", 1, sha, "stale")?);
    assert!(!store.suspend_pack_failure("cart", 2, sha, &approval)?);
    assert!(store.suspend_pack_failure("cart", 1, sha, &approval)?);
    assert!(!store.suspend_pack_failure("cart", 1, sha, &approval)?);
    assert_eq!(store.pack_notices()?[0].reason, "pack_failure");
    let run = report(&store, &v)?;
    let refreshed = store.approval_target("cart", 1)?;
    assert!(store.approve_pack(&refreshed, &run, true).is_err());
    let next = store.save_pack(Draft {
        version: 2,
        ..example()
    })?;
    let report = report(&store, &next)?;
    store.approve_pack(&store.approval_target("cart", 2)?, &report, false)?;
    assert!(store.pack_notices()?.is_empty());
    assert_eq!(store.rollback_pack("cart")?.selected, None);
    assert!(store.pack_notices()?.is_empty());
    Ok(())
}

#[test]
fn retirement_advice_observes_the_age_and_the_last_twenty_triggers_without_suspending() -> Test {
    let dir = tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    // This fixture grants the pack at Unix second 1.
    let (v, approval) = select(&store, true)?;
    assert_eq!(store.pack_notices()?[0].reason, "inactive");
    let finding = Measurements {
        findings: 1,
        ..hit(false)
    };
    store.record_pack_use(&v, &approval, "found", &finding)?;
    assert!(store.pack_notices()?.is_empty());
    for i in 0..19 {
        store.record_pack_use(&v, &approval, &format!("t{i}"), &hit(false))?;
    }
    assert!(store.pack_notices()?.is_empty());
    store.record_pack_use(&v, &approval, "twentieth", &hit(false))?;
    assert_eq!(store.pack_notices()?[0].reason, "no_findings");
    assert_eq!(store.active_packs()?.len(), 1);
    store.record_pack_use(&v, &approval, "twentieth", &finding)?;
    assert!(store.pack_notices()?.is_empty());
    store.disable_pack("cart")?;
    assert!(store.pack_notices()?.is_empty());
    Ok(())
}

fn fill_project(store: &Store) -> Test {
    for i in 0..PACK_LIMIT {
        let draft = store.save_pack(Draft {
            id: &format!("p{i}"),
            ..example()
        })?;
        grant(store, &draft, i % 2 == 0)?;
    }
    Ok(())
}

#[test]
fn a_full_project_allows_replacement_but_never_an_extra_selection() -> Test {
    let dir = tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    assert_eq!(PACK_LIMIT, 20);
    fill_project(&store)?;
    let extra = store.save_pack(example())?;
    let run = report(&store, &extra)?;
    let target = store.approval_target("cart", 1)?;
    assert!(matches!(
        store.approve_pack(&target, &run, false),
        Err(StoreError::PackLimit)
    ));
    assert!(store.pack_decisions("cart")?.is_empty());
    let replacement = store.save_pack(Draft {
        id: "p0",
        version: 2,
        ..example()
    })?;
    grant(&store, &replacement, false)?;
    assert_eq!(store.active_packs()?.len(), PACK_LIMIT);
    store.disable_pack("p0")?;
    store.approve_pack(&target, &run, false)?;
    assert_eq!(store.active_packs()?.len(), PACK_LIMIT);
    Ok(())
}

#[test]
fn a_stale_selection_frees_its_slot_and_rollback_cannot_overfill_the_project() -> Test {
    let dir = tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    fill_project(&store)?;
    let replacement = store.save_pack(Draft {
        id: "p0",
        version: 2,
        ..example()
    })?;
    grant(&store, &replacement, false)?;
    let revised = report(&store, &replacement)?;
    let stale = store.approval_target("p0", 2)?;
    assert_eq!(stale.active, Some(2));
    assert!(stale.decision.is_none());
    assert_eq!(store.active_packs()?.len(), PACK_LIMIT - 1);

    let extra = store.save_pack(example())?;
    let run = report(&store, &extra)?;
    store.approve_pack(&store.approval_target("cart", 1)?, &run, false)?;
    assert_eq!(store.active_packs()?.len(), PACK_LIMIT);
    let history = store.pack_decisions("p0")?;
    assert!(matches!(
        store.approve_pack(&stale, &revised, false),
        Err(StoreError::PackLimit)
    ));
    assert!(matches!(
        store.rollback_pack("p0"),
        Err(StoreError::PackLimit)
    ));
    assert_eq!(store.pack_decisions("p0")?, history);
    assert_eq!(store.approval_target("p0", 2)?, stale);
    store.disable_pack("cart")?;
    assert_eq!(store.rollback_pack("p0")?.selected, Some(1));
    assert_eq!(store.active_packs()?.len(), PACK_LIMIT);
    Ok(())
}

#[test]
fn forgetting_evidence_and_sealing_the_suspension_are_one_operation() -> Test {
    let dir = tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    let (draft, source) = reviewed(&store, 1)?;
    grant(&store, &draft, true)?;
    let grant = store.pack_decisions("cart")?.remove(0);
    let memory = store.from_evidence(
        source,
        crate::memory::Draft {
            topic: "Compatibility".into(),
            scope: "project".into(),
            text: "Fix code.rs.".into(),
            cues: vec![],
        },
        &"".into(),
    )?;
    let plan = store.deletion(memory)?;
    assert!(plan.evidence.contains(&source));
    store.db.execute_batch(
        "CREATE TEMP TRIGGER fail_history BEFORE INSERT ON pack_decision
         BEGIN SELECT RAISE(ABORT,'interrupted'); END;",
    )?;
    assert!(store.forget(&plan, false).is_err());
    assert_eq!(store.active_packs()?.len(), 1);
    assert_eq!(store.deletion(memory)?, plan);
    store.db.execute("DROP TRIGGER fail_history", [])?;
    store.forget(&plan, false)?;
    let history = store.pack_decisions("cart")?;
    assert_eq!(history.len(), 3);
    assert_eq!(history[2].evidence, grant.evidence);
    assert_eq!(history[2].approval_id, grant.approval_id);
    assert_eq!(store.pack_notices()?[0].reason, "evidence_removed");
    assert!(store.approval_target("cart", 1).is_err());
    drop(store);
    let store = crate::eval::runs::catalog(dir.path(), &vault)?;
    assert_eq!(store.pack_decisions("cart")?, history);
    assert!(store.active_packs()?.is_empty());
    Ok(())
}

#[test]
fn an_upgrade_closes_reviews_that_lost_sources_before_suspension_was_supported() -> Test {
    let dir = tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    let (draft, source) = reviewed(&store, 1)?;
    grant(&store, &draft, true)?;
    store.db.execute_batch(
        "ALTER TABLE session DROP COLUMN journal_since;
         DROP TRIGGER withdraw_pack_source;
         DROP TABLE pack_withdrawal;
         PRAGMA user_version=18;",
    )?;
    store
        .db
        .execute("DELETE FROM evidence WHERE id=?1", [source])?;
    drop(store);
    let store = crate::eval::runs::catalog(dir.path(), &vault)?;
    assert_eq!(store.pack_versions()?[0].state, "suspended");
    assert_eq!(store.pack_notices()?[0].reason, "evidence_removed");
    assert!(store.pack_decisions("cart")?[2].evidence.contains(&source));
    Ok(())
}
