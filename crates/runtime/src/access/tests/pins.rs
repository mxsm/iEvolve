use super::*;
use ievolve_core::AgentEvent;
use serde_json::json;

mod record;

#[tokio::test]
async fn resumed_tasks_cannot_pick_up_new_approvals_or_keep_suspended_ones() -> Result {
    use crate::pack::native::pin;
    use ievolve_supervisor::Session;
    let dir = tempfile::tempdir()?;
    let project = dir.path().join("sample");
    fs::create_dir(&project)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    let access = temporary(dir.path(), &server, vault.clone());
    let draft = fixture(&access, &project)?;
    let root = access.consent.state_root(&project, false)?;
    let mut task = Session::open(&root, &*vault, None)?;
    let id = task.id().to_owned();
    assert!(pin(&access, &project, &mut task)?.is_empty());
    drop(task);
    activate(&access, &project, &draft)?;
    let mut resumed = Session::open(&root, &*vault, Some(&id))?;
    assert!(pin(&access, &project, &mut resumed)?.is_empty());
    resumed.finish_packs()?;
    let active = pin(&access, &project, &mut resumed)?;
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].pin.content_sha, draft.content_sha);
    drop(resumed);
    rusqlite::Connection::open(root.join("state.db"))?.execute(
        "UPDATE pack_version SET state='suspended' WHERE pack_id=?1",
        [&draft.id],
    )?;
    let mut resumed = Session::open(&root, &*vault, Some(&id))?;
    assert!(pin(&access, &project, &mut resumed)?.is_empty());
    assert!(resumed.history()?.is_none());
    assert!(
        server
            .received_requests()
            .await
            .ok_or("requests")?
            .is_empty()
    );
    Ok(())
}

pub(super) fn fixture(access: &CloudAccess, project: &Path) -> Result<crate::pack::Version> {
    let folder =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/packs/external-message-compat");
    Ok(access.add_pack(project, &folder)?)
}

pub(crate) fn canary(
    access: &CloudAccess,
    project: &Path,
    version: &crate::pack::Version,
) -> Result {
    crate::pack::test_canary(access, project, version)
}

// Test-only receipts and task IDs exercise the same binding used by the terminal.
pub(crate) fn activate(
    access: &CloudAccess,
    project: &Path,
    version: &crate::pack::Version,
) -> Result {
    canary(access, project, version)?;
    let store = access.project_store(project)?;
    for i in 0..ievolve_store::packs::TRIAL_USES {
        store.record_pack_trial(
            &version.id,
            version.version,
            &version.content_sha,
            &format!("fixture-{i}"),
        )?;
    }
    let target = store.approval_target(&version.id, version.version)?;
    store.confirm_pack(&target, &store.evaluation_run(target.run)?)?;
    Ok(())
}

fn answer(text: &str) -> ResponseTemplate {
    answer_with_calls(
        json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]}]),
    )
}

#[tokio::test]
async fn pack_metrics_charge_the_classifier_once_and_never_charge_cached_answers() -> Result {
    let dir = tempfile::tempdir()?;
    let project = dir.path().join("cart");
    fs::create_dir(&project)?;
    fs::write(project.join("cart.js"), "let total = 0;")?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(dir.path(), &server, vault);
    access.set(&project, true)?;
    let version = fixture(&access, &project)?;
    activate(&access, &project, &version)?;
    Mock::given(method("POST"))
        .respond_with(answer("no"))
        .mount(&server)
        .await;
    for (count, tokens) in [(2, 1240), (3, 0)] {
        access
            .run(
                &project,
                "Look at cart.js",
                crate::SessionOptions {
                    id: None,
                    limits: crate::DEFAULT_LIMITS,
                    record: None,
                    mode: crate::PermissionMode::Ask,
                    writes: crate::Writes::Project { denied: vec![] },
                    checks: vec![],
                    remove_checks: vec![],
                    plan: false,
                    approve_plan: false,
                    user: None,
                },
                |_| Ok(()),
            )
            .await?;
        assert_eq!(
            server.received_requests().await.ok_or("requests")?.len(),
            count
        );
        let rows = access.pack_uses(&project, &version.id)?;
        let row = rows.first().ok_or("missing measurement")?;
        assert_eq!(row.measured.extra_tokens, tokens);
        assert_eq!(row.measured.estimated_tokens, 0);
        assert!(row.measured.skips > 0 && !row.measured.triggered);
        assert_eq!(row.measured.unchanged, None);
        assert!(!row.misfire());
    }
    Ok(())
}

#[tokio::test]
async fn only_approved_packs_can_ask_and_reuse_an_ambiguous_answer() -> Result {
    let dir = tempfile::tempdir()?;
    let project = dir.path().join("sample");
    fs::create_dir(&project)?;
    fs::write(project.join("cart.js"), "let total = 0;")?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(dir.path(), &server, vault);
    access.set(&project, true)?;
    let version = fixture(&access, &project)?;
    Mock::given(method("POST"))
        .respond_with(move |req: &wiremock::Request| {
            if String::from_utf8_lossy(&req.body).contains("Does this change alter") {
                answer("uncertain")
            } else {
                answer("End")
            }
        })
        .mount(&server)
        .await;
    let goal = "Look at cart.js";
    for (round, count) in [(0, 1), (1, 3), (2, 4)] {
        if round == 1 {
            activate(&access, &project, &version)?;
        }
        let mut events = Vec::new();
        access
            .run_session(&project, None, goal, crate::DEFAULT_LIMITS, None, |e| {
                events.push(e);
                Ok(())
            })
            .await?;
        let received = server.received_requests().await.ok_or("requests")?;
        assert_eq!(received.len(), count);
        let asked = events.iter().any(
            |e| matches!(e,AgentEvent::Question{question,..} if question.contains(&version.id)),
        );
        assert_eq!(asked, round > 0);
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, AgentEvent::Usage { .. }))
                .count(),
            if round == 1 { 2 } else { 1 }
        );
        for request in received {
            let data = String::from_utf8_lossy(&request.body);
            assert!(!data.contains("python3 -m unittest"));
            assert!(!data.contains("policy.toml"));
        }
    }
    Ok(())
}
