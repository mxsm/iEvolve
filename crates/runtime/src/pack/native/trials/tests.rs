use super::{
    super::{Pinned, entry, pin},
    TrialUses,
};
use crate::{
    CloudAccess, Control, PermissionMode, SessionOptions, Writes,
    access::{
        NAME,
        tests::{
            FakeStore, answer_with_calls,
            pins::{activate, canary},
            temporary,
        },
    },
    pack::Version,
};
use ievolve_core::AgentEvent;
use ievolve_policy::Moment;
use ievolve_store::credentials::Credentials;
use ievolve_supervisor::Session;
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};
use wiremock::{Mock, MockServer, matchers::method};

type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn fixture(dir: &Path, server: &MockServer) -> Test<(CloudAccess, PathBuf, Version)> {
    sample(dir, server, false)
}

fn sample(
    dir: &Path,
    server: &MockServer,
    classify: bool,
) -> Test<(CloudAccess, PathBuf, Version)> {
    let root = dir.join("repo");
    fs::create_dir(&root)?;
    fs::write(root.join("cart.js"), "export const total = 0;")?;
    let source = dir.join("cart-review");
    fs::create_dir_all(source.join("cases"))?;
    fs::write(
        source.join("SKILL.md"),
        "---\nname: cart-review\ndescription: Review the cart.\n---\nAmounts are integer cents.",
    )?;
    fs::write(source.join("checks.toml"), "[checks]")?;
    fs::write(
        source.join("cases/public.toml"),
        if classify {
            "paths = ['invoice.js']\napplies = true"
        } else {
            "paths = ['cart.js']\napplies = true"
        },
    )?;
    fs::write(
        source.join("cases/other.toml"),
        "paths = ['other.js']\napplies = false",
    )?;
    fs::write(
        source.join("policy.toml"),
        format!(
            "schema = 1
id = 'cart-review'
version = 1
title = 'Review amounts'
[match]
{}
[budget]
extra_tokens = 4000
extra_seconds = 60
[[action]]
at = 'run_start'
do = 'load_skill'
",
            if classify {
                "paths = ['invoice.js']\nquestion = 'Does this affect cart totals?'\n[none_of]\npaths = ['other.js']"
            } else {
                "paths = ['cart.js']"
            }
        ),
    )?;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &"synthetic-only-credential".into())?;
    let access = temporary(dir, server, vault);
    access.set(&root, true)?;
    let version = access.add_pack(&root, &source)?;
    canary(&access, &root, &version)?;
    Ok((access, root, version))
}

#[tokio::test]
async fn pack_trial_reapproval_rejects_old_and_resumed_matches_for_identical_bytes() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, root, version) = fixture(dir.path(), &server)?;
    let state = access.consent.state_root(&root, false)?;
    let mut session = Session::open(&state, &*access.credentials, None)?;
    let id = session.id().to_owned();
    let pinned = pin(&access, &root, &mut session)?;
    let pack = pinned.first().ok_or("missing pin")?;
    let event = entry(
        &pack.pin,
        &pack.benefit,
        Moment::RunStart,
        "path",
        "match",
        "apply",
    );
    let mut in_flight = TrialUses::new(&pinned);
    in_flight.observe(&event);
    drop(session);

    canary(&access, &root, &version)?;
    in_flight.record(&access, &root, "native-original")?;
    let mut session = Session::open(&state, &*access.credentials, Some(&id))?;
    let restored = pin(&access, &root, &mut session)?;
    assert!(restored.is_empty());
    let mut resumed = TrialUses::new(&restored);
    resumed.observe(&event);
    resumed.record(&access, &root, "native-original")?;
    session.finish_packs()?;
    let uses = || -> Test<u32> {
        Ok(access
            .project_store(&root)?
            .approval_target(&version.id, version.version)?
            .uses)
    };
    assert_eq!(uses()?, 0);
    // Disposable practice and evaluation candidates use the same bytes
    // without the real task's approval binding.
    let saved = access.show_pack(&root, &version.id, Some(version.version))?;
    let mut candidate = TrialUses::new(&[Pinned::candidate(&saved)?]);
    candidate.observe(&event);
    candidate.record(&access, &root, "disposable")?;
    assert_eq!(uses()?, 0);
    assert!(access.pack_uses(&root, &version.id)?.is_empty());
    let current = pin(&access, &root, &mut session)?;
    let mut wrong = TrialUses::new(&current);
    let mut mismatch = event.clone();
    mismatch.content_sha = "0".repeat(64);
    wrong.observe(&mismatch);
    wrong.record(&access, &root, "native-mismatch")?;
    assert_eq!(uses()?, 0);
    assert!(access.pack_uses(&root, &version.id)?.is_empty());
    let mut fresh = TrialUses::new(&current);
    fresh.observe(&event);
    fresh.record(&access, &root, "native-new")?;
    assert_eq!(uses()?, 1);
    let history = access.pack_uses(&root, &version.id)?;
    assert_eq!(history.len(), 1);
    assert!(history[0].measured.triggered);
    assert_eq!(history[0].measured.unchanged, None);
    assert!(!history[0].misfire());
    Ok(())
}

#[tokio::test]
async fn pack_trial_resume_rejects_reapproved_active_and_legacy_unbound_pins() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, root, version) = fixture(dir.path(), &server)?;
    activate(&access, &root, &version)?;
    let state = access.consent.state_root(&root, false)?;
    let mut session = Session::open(&state, &*access.credentials, None)?;
    let id = session.id().to_owned();
    let active = pin(&access, &root, &mut session)?;
    let old_pin = active.first().ok_or("missing active pack")?.pin.clone();
    drop(session);

    let mut session = Session::open(&state, &*access.credentials, Some(&id))?;
    assert_eq!(pin(&access, &root, &mut session)?.len(), 1);
    drop(session);
    canary(&access, &root, &version)?;
    let mut session = Session::open(&state, &*access.credentials, Some(&id))?;
    assert!(pin(&access, &root, &mut session)?.is_empty());
    session.finish_packs()?;
    session.pin_packs(vec![old_pin])?;
    assert!(pin(&access, &root, &mut session)?.is_empty());
    session.finish_packs()?;
    session.pin_packs(vec![])?;
    assert!(pin(&access, &root, &mut session)?.is_empty());
    session.finish_packs()?;
    assert_eq!(pin(&access, &root, &mut session)?.len(), 1);
    Ok(())
}

#[tokio::test]
async fn pack_monitoring_reports_model_drift_without_dispatch_or_reading_an_older_report() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, root, version) = fixture(dir.path(), &server)?;
    let first = access.inspect_packs(&root)?;
    assert_eq!(first.len(), 1);
    let listed = &first[0];
    assert_eq!(listed.entry.id, version.id);
    assert_eq!(listed.evaluation_model.as_deref(), Some(crate::LOCAL_MODEL));
    assert_eq!(listed.model_mismatch, Some(true));
    let shown = access.inspect_pack(&root, &version.id, None)?;
    assert_eq!(shown.model_mismatch, Some(true));
    assert_eq!(shown.current_model, listed.current_model);
    let text = serde_json::to_string(&shown)?;
    assert!(!text.contains("receipts") && !text.contains("private comparison"));
    let local = access.with_model(crate::select(crate::LOCAL_MODEL, None)?);
    assert_eq!(local.inspect_packs(&root)?[0].model_mismatch, Some(false));
    assert_eq!(
        local
            .inspect_pack(&root, &version.id, Some(1))?
            .model_mismatch,
        Some(false)
    );
    assert_eq!(local.project_store(&root)?.active_packs()?.len(), 1);
    let previous = local.evaluation_report(&root, &version.id, None)?.id;
    let newer = crate::eval::approval_fixture(&local, &root, &version, false)?;
    assert_ne!(previous, newer.id);
    let last = local
        .project_store(&root)?
        .evaluations()?
        .into_iter()
        .map(|task| task.id)
        .max()
        .ok_or("task")?;
    local.remove_evaluation(&root, last)?;
    assert!(
        local
            .evaluation_report(&root, &version.id, Some(previous))
            .is_ok()
    );
    let withdrawn = local.inspect_pack(&root, &version.id, None)?;
    assert_eq!(withdrawn.evaluation_model, None);
    assert_eq!(withdrawn.model_mismatch, None);
    assert_eq!(local.inspect_packs(&root)?[0].evaluation_model, None);
    assert!(
        server
            .received_requests()
            .await
            .ok_or("requests")?
            .is_empty()
    );
    Ok(())
}

#[tokio::test]
async fn pack_monitoring_notifies_the_next_session_and_cannot_disclose_feedback_to_the_model()
-> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, root, version) = fixture(dir.path(), &server)?;
    Mock::given(method("POST"))
        .respond_with(answer_with_calls(json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Done"}]}])))
        .mount(&server)
        .await;
    for turn in 0..3 {
        let mut events = Vec::new();
        access
            .run(
                &root,
                "Review cart.js",
                SessionOptions {
                    id: None,
                    limits: crate::DEFAULT_LIMITS,
                    record: None,
                    mode: PermissionMode::Auto,
                    writes: Writes::Project { denied: vec![] },
                    checks: vec![],
                    remove_checks: vec![],
                    plan: false,
                    approve_plan: false,
                    user: None,
                },
                |e| {
                    events.push(e);
                    Ok(())
                },
            )
            .await?;
        let history = access.pack_uses(&root, &version.id)?;
        assert_eq!(history.len(), (turn + 1).min(2));
        assert!(
            history
                .iter()
                .all(|u| u.misfire() && u.measured.unchanged == Some(true))
        );
        assert_eq!(
            events.iter().any(
                |e| matches!(e, AgentEvent::Pack(p) if p.action == "match" && p.result == "apply")
            ),
            turn < 2
        );
        let notices = access.pack_notices(&root)?;
        assert_eq!(notices.len(), usize::from(turn >= 1));
        if turn == 2 {
            assert_eq!(notices[0].reason, "misfires");
            assert!(events.iter().any(|e| matches!(e,
                AgentEvent::PackNotice { pack, version: 1, reason, effect_claim, recovery }
                if pack == &version.id && reason == "misfires" && effect_claim == "unproven" && !recovery.is_empty())));
        }
    }
    let sent = server.received_requests().await.ok_or("requests")?;
    assert_eq!(sent.len(), 3);
    let last = std::str::from_utf8(&sent[2].body)?;
    for private in [
        "misfires",
        "PackNotice",
        "Amounts are integer cents.",
        "cart-review",
    ] {
        assert!(!last.contains(private));
    }
    let other = dir.path().join("unrelated");
    fs::create_dir(&other)?;
    assert!(access.pack_notices(&other)?.is_empty());
    assert!(access.consent.state_root(&other, false).is_err());
    Ok(())
}

#[tokio::test]
async fn pack_trial_counts_distinct_writable_native_tasks_only() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    // Classifier-only matches can count toward promotion without inventing
    // changes to a path. Literal unchanged hits are tested above.
    let (access, root, version) = sample(dir.path(), &server, true)?;
    let content = json!([{"type":"output_text","text":"yes"}]);
    Mock::given(method("POST"))
        .respond_with(answer_with_calls(
            json!([{"type":"message","role":"assistant","content":content}]),
        ))
        .mount(&server)
        .await;

    let mut session = None;
    for (goal, mode, skip, plan, expected) in [
        ("Review cart.js", PermissionMode::ReadOnly, false, false, 0),
        ("Review cart.js", PermissionMode::Auto, false, true, 0),
        ("Review cart.js", PermissionMode::Auto, true, false, 0),
        ("Review other.js", PermissionMode::Auto, false, false, 0),
        ("Review cart.js", PermissionMode::Auto, false, false, 1),
        ("Review cart.js", PermissionMode::Auto, false, false, 2),
        ("Review cart.js", PermissionMode::Auto, false, false, 3),
    ] {
        let options = SessionOptions {
            id: session.as_deref(),
            limits: crate::DEFAULT_LIMITS,
            record: None,
            mode,
            writes: Writes::Project { denied: vec![] },
            checks: vec![],
            remove_checks: vec![],
            plan,
            approve_plan: false,
            user: None,
        };
        let control = if skip {
            Control::default().without_packs()
        } else {
            Control::default()
        };
        let mut id = None;
        let mut applied = false;
        access
            .run_numbered(&root, goal, options, control, |update| {
                match update.event {
                    AgentEvent::Session { id: value } => id = Some(value),
                    AgentEvent::Pack(entry) => {
                        applied |= entry.action == "match" && entry.result == "apply"
                    }
                    _ => {}
                }
                Ok(())
            })
            .await?;
        assert_eq!(applied, !skip && goal == "Review cart.js");
        let uses = access
            .project_store(&root)?
            .approval_target(&version.id, version.version)?
            .uses;
        assert_eq!(uses, expected);
        let history = access.pack_uses(&root, &version.id)?;
        if skip || plan || mode == PermissionMode::ReadOnly {
            assert!(history.is_empty());
        } else {
            assert_eq!(history.len(), 1 + expected as usize);
            let last = &history[0];
            assert_eq!(last.effect_claim, "unproven");
            if expected == 0 {
                assert!(!last.measured.triggered && last.measured.skips > 0);
                assert_eq!(last.measured.unchanged, None);
                assert!(
                    access
                        .mark_pack_wrong(&root, &version.id, last.number)
                        .is_err()
                );
            } else {
                assert!(last.measured.triggered);
                assert_eq!(last.measured.unchanged, None);
                assert!(!last.misfire());
                assert_eq!(last.measured.extra_tokens, 0);
                assert!(last.measured.estimated_tokens > 0);
            }
        }
        if expected > 0 {
            assert!(id.is_some());
            session = id;
        }
    }
    Ok(())
}
