use super::*;
use crate::desktop::TaskRemedy;
use serde_json::json;
use wiremock::ResponseTemplate;

#[tokio::test]
async fn provider_failures_are_typed_private_and_bound_to_the_turn() -> Result {
    for (status, provider, code, attempts) in [
        (401, "invalid_api_key", "invalid_api_key", 1u64),
        (429, "insufficient_quota", "insufficient_quota", 1),
        (429, "credit_balance_exhausted", "insufficient_quota", 1),
        (429, "rate_limit_exceeded", "rate_limit", 3),
        (503, "service_unavailable", "provider_busy", 3),
    ] {
        let temp = tempfile::tempdir()?;
        let server = MockServer::start().await;
        let vault = Arc::new(FakeStore::default());
        vault.save(NAME, &FAKE.into())?;
        let access = temporary(temp.path(), &server, vault);
        let project = temp.path().join("shop");
        fs::create_dir(&project)?;
        let key = access.remember_project(&project)?;
        access.set(&project, true)?;
        Mock::given(method("POST")).and(path("/v1/responses"))
            .respond_with(ResponseTemplate::new(status).insert_header("retry-after-ms","1")
                .set_body_json(json!({"error":{"code":provider,"message":"untrusted provider diagnostic"}})))
            .up_to_n_times(attempts).expect(attempts).mount(&server).await;
        let desktop = Desktop::new(access.clone());
        let revision = desktop.home(home(&key))?.data.revision.ok_or("revision")?;
        let ActionResult::Done { session: Some(id) } = desktop.act(start(&key, &revision, vec![]))
        else {
            return Err("start".into());
        };
        await_task(&desktop, &id).await?;
        let reopened = Desktop::new(access.clone());
        let view = reopened.session(&id)?;
        assert!(!serde_json::to_string(&view.data)?.contains("untrusted provider diagnostic"));
        let failure = view.data.data.problem.ok_or("missing failure")?;
        assert_eq!(failure.code, code);
        assert_eq!(failure.choices, vec![TaskRemedy::Retry]);
        assert_eq!(
            server.received_requests().await.ok_or("requests")?.len() as u64,
            attempts
        );
        let remedy = |choice, after| Action::RecoverTask {
            id: id.clone(),
            after,
            choice,
        };
        assert!(matches!(
            reopened.act(remedy(TaskRemedy::Restart, view.seq)),
            ActionResult::Stale
        ));
        assert!(matches!(
            reopened.act(remedy(TaskRemedy::Retry, 0.try_into()?)),
            ActionResult::Stale
        ));
        assert!(fs::read_dir(&project)?.next().is_none());
        Mock::given(method("POST")).and(path("/v1/responses"))
            .respond_with(answer_with_calls(json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Ready"}]}])))
            .expect(1).mount(&server).await;
        if status == 401 {
            access.set(&project, false)?;
            assert!(matches!(
                reopened.act(remedy(TaskRemedy::Retry, view.seq)),
                ActionResult::Refused { .. }
            ));
            assert_eq!(
                server.received_requests().await.ok_or("requests")?.len() as u64,
                attempts
            );
            access.set(&project, true)?;
        }
        let result = reopened.act(remedy(TaskRemedy::Retry, view.seq));
        assert!(matches!(result, ActionResult::Done { .. }), "{result:?}");
        await_task(&reopened, &id).await?;
        assert!(reopened.session(&id)?.data.data.problem.is_none());
        assert!(matches!(
            reopened.act(remedy(TaskRemedy::Retry, view.seq)),
            ActionResult::Stale
        ));
        assert_eq!(
            server.received_requests().await.ok_or("requests")?.len() as u64,
            attempts + 1
        );
    }
    Ok(())
}

#[tokio::test]
async fn disk_pressure_stops_before_the_first_request_and_can_resume() -> Result {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/desktop-retry.json");
    retry(&path, None).await
}

#[cfg(all(feature = "learning", feature = "live"))]
#[tokio::test]
#[ignore = "One paid read-only desktop retry on the example cart"]
async fn record_desktop_retry() -> Result {
    let path = std::env::var_os("IEVOLVE_TEST_DIALOG_RECORD").ok_or("missing destination")?;
    assert!(!Path::new(&path).try_exists()?);
    retry(
        Path::new(&path),
        Some(super::super::practice::example_provider),
    )
    .await
}

async fn retry(path: &Path, live: Option<Provider>) -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault)
        .with_model(crate::select("gpt-6-luna", Some("none"))?);
    let project = temp.path().join("cart");
    fs::create_dir(&project)?;
    let source =
        include_str!("../../../../../../tests/fixtures/js-cart/cart.js").replace("\r\n", "\n");
    fs::write(project.join("cart.js"), &source)?;
    let key = access.remember_project(&project)?;
    access.set(&project, true)?;
    let mut paused = Desktop::new(access.clone());
    paused.low_space();
    let revision = paused.home(home(&key))?.data.revision.ok_or("revision")?;
    let ActionResult::Done { session: Some(id) } = paused.act(start(&key, &revision, vec![]))
    else {
        return Err("start".into());
    };
    await_task(&paused, &id).await?;
    let view = paused.session(&id)?;
    assert_eq!(
        view.data.data.problem.ok_or("missing disk alert")?.code,
        "disk_low"
    );
    assert!(view.data.files.is_empty());
    assert!(
        server
            .received_requests()
            .await
            .ok_or("requests")?
            .is_empty()
    );
    let (access, record) = if let Some(provider) = live {
        (
            provider(access)?,
            Some(crate::review::recording(&project.canonicalize()?, path)?),
        )
    } else {
        let recording = Recording::load(path)?;
        super::super::interface::replay_responses(&server, &recording).await;
        (access.for_recording(&recording), None)
    };
    let mut desktop = Desktop::new(access.clone());
    desktop.example(record);
    let retry = || Action::RecoverTask {
        id: id.clone(),
        after: view.seq,
        choice: TaskRemedy::Retry,
    };
    assert!(matches!(desktop.act(retry()), ActionResult::Done { .. }));
    await_task(&desktop, &id).await?;
    let sid = id.split_once('-').ok_or("route")?.1;
    let events = access.events(&project, sid, 0)?;
    super::prompts::verify_requests(live, &server, &events, path).await?;
    assert!(desktop.session(&id)?.data.data.problem.is_none());
    assert!(matches!(desktop.act(retry()), ActionResult::Stale));
    assert_eq!(fs::read_to_string(project.join("cart.js"))?, source);
    assert_eq!(fs::read_dir(&project)?.count(), 1);
    Ok(())
}

#[tokio::test]
async fn a_missing_local_model_cannot_fall_back_to_cloud() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let access = temporary(temp.path(), &server, Arc::new(FakeStore::default()))
        .with_model(crate::select(crate::LOCAL_MODEL, None)?);
    let project = temp.path().join("cart");
    fs::create_dir(&project)?;
    let key = access.remember_project(&project)?;
    let mut desktop = Desktop::new(access.clone());
    desktop.stop_local();
    let rev = desktop.home(home(&key))?.data.revision.ok_or("revision")?;
    let ActionResult::Done { session: Some(id) } = desktop.act(start(&key, &rev, vec![])) else {
        return Err("start".into());
    };
    await_task(&desktop, &id).await?;
    let view = desktop.session(&id)?;
    assert_eq!(
        view.data.data.problem.ok_or("no local alert")?.code,
        "local_model_required"
    );
    assert!(matches!(
        desktop.act(Action::RecoverTask {
            id: id.clone(),
            after: view.seq,
            choice: TaskRemedy::Retry
        }),
        ActionResult::Done { .. }
    ));
    await_task(&desktop, &id).await?;
    assert_eq!(
        desktop
            .session(&id)?
            .data
            .data
            .problem
            .ok_or("missing retry")?
            .code,
        "local_model_required"
    );
    assert!(!access.check_consent(&project));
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
async fn a_turn_deadline_cannot_be_shown_as_a_pass() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    let project = temp.path().join("cart");
    fs::create_dir(&project)?;
    fs::write(
        project.join("ievolve-checks.json"),
        r#"[{"requirement":"must run","command":"true"}]"#,
    )?;
    let key = access.remember_project(&project)?;
    access.set(&project, true)?;
    let mut desktop = Desktop::new(access);
    desktop.short_turn();
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(ResponseTemplate::new(503).set_delay(Duration::from_secs(4)))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    let rev = desktop.home(home(&key))?.data.revision.ok_or("revision")?;
    let ActionResult::Done { session: Some(id) } = desktop.act(start(&key, &rev, vec![])) else {
        return Err("start".into());
    };
    await_task(&desktop, &id).await?;
    let view = desktop.session(&id)?.data.data;
    assert_eq!(view.problem.ok_or("no timeout")?.code, "time_limit");
    assert_eq!(view.checks.passed, 0);
    assert!(!matches!(
        view.verdict,
        Some(crate::desktop::CheckOutcome::Passed)
    ));
    Ok(())
}

#[tokio::test]
#[ignore = "probes an unavailable tool directory in the local command runner"]
async fn invalid_tool_folders_stop_the_turn_before_any_request() -> Result {
    let temp = crate::toolchains::tool_fixture()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    let project = temp.path().join("cart");
    fs::create_dir(&project)?;
    let key = access.remember_project(&project)?;
    access.set(&project, true)?;
    #[cfg(windows)]
    {
        let folder = temp.path().join("tools");
        fs::create_dir(&folder)?;
        access.set_tool_folders(&project, &[folder.to_string_lossy().into_owned()])?;
        fs::remove_dir(folder)?;
    }
    #[cfg(not(windows))]
    access.consent.set_tool_record(
        &project,
        &ievolve_store::consent::ToolRecord::Paths(vec![
            "/tmp/ievolve-missing-worker-tools".into(),
        ]),
    )?;
    let desktop = Desktop::new(access.clone());
    let rev = desktop
        .home(HomeArgs {
            mode: Some(GrantMode::Each),
            ..home(&key)
        })?
        .data
        .revision
        .ok_or("revision")?;
    let mut action = start(&key, &rev, vec![]);
    if let Action::Start { mode, .. } = &mut action {
        *mode = GrantMode::Each;
    }
    let ActionResult::Done { session: Some(id) } = desktop.act(action) else {
        return Err("start".into());
    };
    await_task(&desktop, &id).await?;
    let view = desktop.session(&id)?;
    assert_eq!(
        view.data.data.problem.ok_or("no command alert")?.code,
        "command_unavailable"
    );
    assert!(
        server
            .received_requests()
            .await
            .ok_or("requests")?
            .is_empty()
    );
    assert!(fs::read_dir(&project)?.next().is_none());
    Ok(())
}
