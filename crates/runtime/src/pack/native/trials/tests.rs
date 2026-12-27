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
        "paths = ['cart.js']\napplies = true",
    )?;
    fs::write(
        source.join("cases/other.toml"),
        "paths = ['other.js']\napplies = false",
    )?;
    fs::write(
        source.join("policy.toml"),
        "schema = 1
id = 'cart-review'
version = 1
title = 'Review amounts'
[match]
paths = ['cart.js']
[budget]
extra_tokens = 4000
extra_seconds = 60
[[action]]
at = 'run_start'
do = 'load_skill'
",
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
async fn pack_trial_counts_distinct_writable_native_tasks_only() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, root, version) = fixture(dir.path(), &server)?;
    let content = json!([{"type":"output_text","text":"Done"}]);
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
                assert_eq!(last.measured.unchanged, Some(true));
                assert!(last.misfire());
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
