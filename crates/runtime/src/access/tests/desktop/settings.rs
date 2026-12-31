use super::*;
use crate::desktop::{ModelChoice, ProjectSetting, Prompts};

fn choice(model: &str, effort: &str) -> ModelChoice {
    ModelChoice {
        model: model.into(),
        effort: effort.into(),
    }
}

fn selected_start(key: &str, revision: &str, who: ExecutorId, choice: ModelChoice) -> Action {
    let mut action = start(key, revision, vec![]);
    if let Action::Start {
        model_choice,
        who: executor,
        ..
    } = &mut action
    {
        *model_choice = Some(choice);
        *executor = who;
    }
    action
}

#[tokio::test]
async fn composer_model_is_checked_against_the_review_and_executor_before_launch() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let access = temporary(temp.path(), &server, Arc::new(FakeStore::default()));
    let project = temp.path().join("shop");
    fs::create_dir(&project)?;
    let key = access.remember_project(&project)?;
    let desktop = Desktop::new(
        access
            .clone()
            .with_model(crate::select(crate::LOCAL_MODEL, None)?),
    );
    let preview = |who, choice| {
        desktop.home(HomeArgs {
            model_choice: Some(choice),
            who: Some(who),
            ..home(&key)
        })
    };
    let native = ExecutorId::Native;
    let cloud = choice("gpt-6.3-astra", "high");
    let view = preview(native, cloud.clone())?.data;
    assert_eq!(view.model.as_deref(), Some("gpt-6.3-astra"));
    assert_eq!(view.effort.as_deref(), Some("high"));
    let profiles = view.profiles.ok_or("missing profiles")?;
    assert_eq!(profiles.len(), crate::DESKTOP_PROFILES.len());
    assert!(
        profiles
            .iter()
            .all(|p| matches!(p.destination.as_str(), "openai" | "deepseek"))
    );
    assert!(
        profiles
            .iter()
            .any(|p| p.name == "deepseek-flash" && p.efforts == ["none", "low", "high", "max"])
    );
    let revision = view.revision.ok_or("revision")?;
    for (who, picked, code) in [
        (native, choice("unknown", "high"), "unsupported_model"),
        (
            native,
            choice("gpt-6.3-astra", "none"),
            "unsupported_effort",
        ),
        (
            native,
            choice(crate::LOCAL_MODEL, "max"),
            "unsupported_effort",
        ),
        (ExecutorId::Codex, cloud.clone(), "operation_unavailable"),
    ] {
        assert!(matches!(preview(who, picked.clone()), Err(e) if e.code == code));
        assert!(
            matches!(desktop.act(selected_start(&key, &revision, who, picked)),
            ActionResult::Refused { reason } if reason.code == code)
        );
    }
    let external = desktop
        .home(HomeArgs {
            who: Some(ExecutorId::Codex),
            ..home(&key)
        })?
        .data;
    assert!(external.profiles.is_none() && external.effort.is_none());
    assert!(
        matches!(desktop.act(selected_start(&key, &revision, native, cloud)),
        ActionResult::Refused { reason } if reason.code == "project_consent_required")
    );
    assert!(!access.check_consent(&project));
    assert!(desktop.projects()?.data[0].sessions.is_empty());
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
async fn composer_model_applies_to_the_reviewed_session_and_survives_resume() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    let project = temp.path().join("cart");
    fs::create_dir(&project)?;
    let key = access.remember_project(&project)?;
    access.set(&project, true)?;
    let desktop = Desktop::new(access.clone()).configured()?;
    let saved = desktop.preferences()?.data;
    let picked = choice("gpt-6.2-sol", "high");
    let preview = desktop
        .home(HomeArgs {
            model_choice: Some(picked.clone()),
            ..home(&key)
        })?
        .data;
    let revision = preview.revision.ok_or("revision")?;
    for changed in [
        choice("gpt-6.2-sol", "medium"),
        choice("gpt-6.3-astra", "high"),
    ] {
        assert!(matches!(
            desktop.act(selected_start(&key, &revision, ExecutorId::Native, changed)),
            ActionResult::Stale
        ));
    }
    assert!(desktop.projects()?.data[0].sessions.is_empty());
    Mock::given(method("POST")).and(path("/v1/responses"))
        .respond_with(answer_with_calls(serde_json::json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Ready"}]}])))
        .expect(4).mount(&server).await;
    let ActionResult::Done { session: Some(id) } = desktop.act(selected_start(
        &key,
        &revision,
        ExecutorId::Native,
        picked.clone(),
    )) else {
        return Err("start".into());
    };
    await_task(&desktop, &id).await?;
    let stronger = choice("gpt-6.2-sol", "max");
    let switched = choice("gpt-6.3-astra", "medium");
    let mut view = desktop.session(&id)?;
    assert_eq!(view.data.data.model_choice.as_ref(), Some(&picked));
    for (text, next) in [("Think again", &stronger), ("Change model", &switched)] {
        let action = Action::Message {
            id: id.clone(),
            text: text.into(),
            queue: false,
            pasted: None,
            model_choice: Some(next.clone()),
            after: Some(view.seq),
        };
        assert!(matches!(desktop.act(action), ActionResult::Done { .. }));
        await_task(&desktop, &id).await?;
        view = desktop.session(&id)?;
        assert_eq!(view.data.data.model_choice.as_ref(), Some(next));
        assert!(matches!(view.data.data.mode, GrantMode::Read));
    }
    drop(desktop);
    let reopened = Desktop::new(access).configured()?;
    assert_eq!(
        reopened.session(&id)?.data.data.model_choice.as_ref(),
        Some(&switched)
    );
    assert!(matches!(
        reopened.act(Action::Message {
            id: id.clone(),
            text: "Continue".into(),
            queue: false,
            pasted: None,
            model_choice: None,
            after: None,
        }),
        ActionResult::Done { .. }
    ));
    await_task(&reopened, &id).await?;
    let requests = server.received_requests().await.ok_or("requests")?;
    assert_eq!(requests.len(), 4);
    for (request, expected) in requests
        .iter()
        .zip([&picked, &stronger, &switched, &switched])
    {
        let body: serde_json::Value = serde_json::from_slice(&request.body)?;
        assert_eq!(body["model"], expected.model);
        assert_eq!(body["reasoning"]["effort"], expected.effort);
        assert!(body["input"].to_string().contains(TASK));
    }
    let next = reopened.home(home(&key))?.data;
    assert_eq!(next.model, Some(saved.values.model));
    assert_eq!(next.effort, Some(saved.values.effort));
    assert_eq!(reopened.preferences()?.data.revision, saved.revision);
    Ok(())
}

#[tokio::test]
async fn follow_up_model_changes_require_a_current_turn_and_the_original_service() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    vault.save(NativeProvider::DeepSeek.id(), &"other-key".into())?;
    let access = temporary(temp.path(), &server, vault.clone());
    let project = temp.path().join("shop");
    fs::create_dir(&project)?;
    let key = access.remember_project(&project)?;
    access.set(&project, true)?;
    access.set_provider(&project, NativeProvider::DeepSeek, true)?;
    let desktop = Desktop::new(access.clone());
    Mock::given(method("POST")).and(path("/v1/responses"))
        .respond_with(answer_with_calls(serde_json::json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Ready"}]}])))
        .expect(1).mount(&server).await;
    let revision = desktop.home(home(&key))?.data.revision.ok_or("revision")?;
    let ActionResult::Done { session: Some(id) } = desktop.act(start(&key, &revision, vec![]))
    else {
        return Err("start".into());
    };
    await_task(&desktop, &id).await?;
    let before = desktop.session(&id)?;
    let send = |after, next| {
        desktop.act(Action::Message {
            id: id.clone(),
            text: "Do not send".into(),
            queue: false,
            pasted: None,
            model_choice: Some(next),
            after,
        })
    };
    let current = Some(before.seq);
    let valid = || choice("gpt-6.2-sol", "high");
    assert!(matches!(send(None, valid()), ActionResult::Stale));
    assert!(matches!(
        send(Some(0.try_into()?), valid()),
        ActionResult::Stale
    ));
    for (next, error) in [
        (choice("unknown", "high"), "unsupported_model"),
        (choice("gpt-6.3-astra", "none"), "unsupported_effort"),
        (choice("deepseek-v4-pro", "low"), "new_session_required"),
    ] {
        assert!(matches!(
            send(current, next), ActionResult::Refused { reason } if reason.code == error
        ));
    }
    access.set(&project, false)?;
    assert!(matches!(
        send(current, valid()), ActionResult::Refused { reason } if reason.code == "project_consent_required"
    ));
    access.set(&project, true)?;
    vault.remove(NAME)?;
    assert!(matches!(
        send(current, valid()), ActionResult::Refused { reason } if reason.code == "credential_unavailable"
    ));
    let after = desktop.session(&id)?;
    assert_eq!(after.seq, before.seq);
    assert_eq!(after.data.data.model_choice, before.data.data.model_choice);
    assert_eq!(after.data.data.items.len(), before.data.data.items.len());
    assert_eq!(server.received_requests().await.ok_or("requests")?.len(), 1);
    Ok(())
}

#[tokio::test]
async fn text_only_switch_rejects_new_and_saved_images_before_saving_the_turn() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    let provider = NativeProvider::DeepSeek;
    vault.save(provider.id(), &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault)
        .with_model(provider.select("deepseek-flash", Some("high"))?);
    let project = temp.path().join("cart");
    fs::create_dir(&project)?;
    fs::write(
        project.join("sample.png"),
        include_bytes!("../../../../../../tests/fixtures/images/red.png"),
    )?;
    let key = access.remember_project(&project)?;
    access.set_provider(&project, provider, true)?;
    let desktop = Desktop::new(access);
    Mock::given(method("POST")).and(path("/responses"))
        .respond_with(answer_with_calls(serde_json::json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Ready"}]}])))
        .expect(2).mount(&server).await;
    let revision = desktop.home(home(&key))?.data.revision.ok_or("revision")?;
    let ActionResult::Done { session: Some(id) } = desktop.act(start(&key, &revision, vec![]))
    else {
        return Err("start".into());
    };
    await_task(&desktop, &id).await?;
    let reject = |text: &str| -> Result {
        let before = desktop.session(&id)?;
        let result = desktop.act(Action::Message {
            id: id.clone(),
            text: text.into(),
            queue: false,
            pasted: None,
            model_choice: Some(choice("deepseek-v4-pro", "low")),
            after: Some(before.seq),
        });
        assert!(matches!(
            result, ActionResult::Refused { reason } if reason.code == "images_unsupported"
        ));
        let after = desktop.session(&id)?;
        assert_eq!(after.seq, before.seq);
        assert_eq!(after.data.data.items.len(), before.data.data.items.len());
        assert_eq!(
            after.data.data.model_choice,
            Some(choice("deepseek-flash", "high"))
        );
        Ok(())
    };
    reject("Describe @sample.png")?;
    let result = desktop.act(Action::Message {
        id: id.clone(),
        text: "Describe @sample.png".into(),
        queue: false,
        pasted: None,
        model_choice: None,
        after: None,
    });
    assert!(matches!(result, ActionResult::Done { .. }));
    await_task(&desktop, &id).await?;
    reject("What color was it?")?;
    let sent = server.received_requests().await.ok_or("requests")?;
    assert_eq!(sent.len(), 2);
    assert!(String::from_utf8_lossy(&sent[1].body).contains("input_image"));
    Ok(())
}

#[tokio::test]
async fn stored_desktop_defaults_apply_to_the_first_request() -> Result {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/desktop-settings.json");
    cart(&path, None, Check::Defaults).await
}

#[cfg(all(feature = "learning", feature = "live"))]
#[tokio::test]
#[ignore = "One paid read-only cart task using shared preferences"]
async fn record_desktop_settings() -> Result {
    let path = std::env::var_os("IEVOLVE_TEST_DIALOG_RECORD").ok_or("missing destination")?;
    assert!(!Path::new(&path).try_exists()?);
    cart(
        Path::new(&path),
        Some(super::super::practice::example_provider),
        Check::Defaults,
    )
    .await
}

pub(super) enum Check {
    Defaults,
    Tray,
    Setup,
}

pub(super) async fn cart(path: &Path, live: Option<Provider>, check: Check) -> Result {
    let background = matches!(check, Check::Tray);
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    let project = temp.path().join("cart");
    fs::create_dir(&project)?;
    let source =
        include_str!("../../../../../../tests/fixtures/js-cart/cart.js").replace("\r\n", "\n");
    fs::write(project.join("cart.js"), &source)?;
    let key = access.remember_project(&project)?;
    access.set(&project, true)?;
    let desktop = Desktop::new(access.clone());
    if matches!(check, Check::Setup) {
        assert!(matches!(
            desktop.act(Action::FinishSetup {
                revision: desktop.preferences()?.data.revision,
                project: Some(key.clone()),
                read_only: true,
                set_default: None,
            }),
            ActionResult::Done { .. }
        ));
    }
    let mut state = desktop.preferences()?.data;
    state.values.model = "gpt-6-luna".into();
    state.values.effort = "none".into();
    state.values.max_micros = Some(250000);
    assert!(matches!(
        desktop.act(Action::Configure {
            revision: state.revision,
            values: state.values
        }),
        ActionResult::Done { .. }
    ));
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
    let mut desktop = Desktop::new(access.clone()).configured()?;
    if matches!(check, Check::Setup) {
        assert_eq!(
            desktop.preferences()?.data.values.startup,
            crate::desktop::StartupMode::ReadOnly
        );
    }
    let (send, receive) = std::sync::mpsc::channel();
    if background {
        desktop = desktop.with_notifications(move |event| {
            let _ = send.send(event);
        });
    }
    desktop.example(record);
    let goal = TASK.to_owned();
    let preview = desktop
        .home(HomeArgs {
            text: Some(goal.clone()),
            ..home(&key)
        })?
        .data;
    let ActionResult::Done { session: Some(id) } = desktop.act(Action::Start {
        pasted: None,
        model_choice: None,
        plan: None,
        text: goal,
        who: ExecutorId::Native,
        mode: GrantMode::Read,
        project: key.clone(),
        selection: Some(Selection {
            revision: preview.revision.ok_or("revision")?,
            omit: vec![],
        }),
    }) else {
        return Err("start".into());
    };
    if background {
        // The task must finish without a renderer driving the event stream.
        let reported =
            tokio::task::spawn_blocking(move || receive.recv_timeout(Duration::from_secs(105)))
                .await??;
        assert_eq!(
            reported,
            crate::desktop::Notification {
                project: "cart".into(),
                event: crate::desktop::TaskEvent::Finished
            }
        );
    }
    await_task(&desktop, &id).await?;
    let events = access.events(&project, id.split_once('-').ok_or("session")?.1, 0)?;
    super::prompts::verify_requests(live, &server, &events, path).await?;
    let wire = fs::read_to_string(path)?;
    assert!(wire.contains("gpt-6-luna") && wire.contains("none"));
    assert!(!wire.contains("maxMicros") && !wire.contains("preferences.json"));
    assert!(desktop.session(&id)?.data.data.problem.is_none());
    assert_eq!(fs::read_to_string(project.join("cart.js"))?, source);
    Ok(())
}

#[tokio::test]
async fn native_import_discloses_neither_the_source_nor_the_token_even_on_failure() -> Result {
    for status in [401, 200] {
        let temp = tempfile::tempdir()?;
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .respond_with(
                ResponseTemplate::new(status)
                    .set_body_json(serde_json::json!({"data":[],"error":{"message":FAKE}})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let a = temporary(temp.path(), &server, Arc::new(FakeStore::default()));
        let p = temp.path().join("shop");
        fs::create_dir(&p)?;
        a.set(&p, true)?;
        let project = a.remember_project(&p)?;
        let picker = temp.path().join("private-token-file");
        fs::write(&picker, FAKE)?;
        let prompts = Prompts::default();
        let d = Desktop::new(a).with_prompts(prompts.clone());
        let client = d.clone();
        let id = project.clone();
        let rev = d.project_settings(&id)?.data.revision;
        let handle = tokio::task::spawn_blocking(move || {
            client.change_setting(&id, &rev, ProjectSetting::ImportKey {}, || Some(picker))
        });
        let start = std::time::Instant::now();
        let prompt = loop {
            if let Some(p) = d.knowledge_review(&project)?.data {
                break p;
            }
            if handle.is_finished() || start.elapsed().as_secs() > 8 {
                return Err("missing prompt".into());
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        };
        assert!(matches!(
            prompts.approve(&prompt.session, &prompt.id, &prompt.digest, true),
            ActionResult::Done { .. }
        ));
        let result = handle.await?;
        let data = d.user_data()?.data;
        assert_eq!(result.is_ok(), status == 200);
        assert_eq!(data.available, status == 200);
        assert_eq!(data.imported_at.is_some(), status == 200);
        let ui = serde_json::to_string(&(prompt, result, data))?;
        assert!(!ui.contains(FAKE) && !ui.contains("private-token-file"));
    }
    Ok(())
}

#[tokio::test]
async fn reopening_after_a_default_change_never_reroutes_a_deepseek_retry() -> Result {
    use crate::desktop::TaskRemedy;
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    let api = NativeProvider::DeepSeek;
    vault.save(NAME, &FAKE.into())?;
    vault.save(api.id(), &"deepseek-slot".into())?;
    let access = temporary(temp.path(), &server, vault.clone());
    let project = temp.path().join("project");
    fs::create_dir(&project)?;
    let key = access.remember_project(&project)?;
    access.set_provider(&project, api, true)?;
    access.set(&project, true)?;
    access.save_default_model(&api.select("deepseek-v4-pro", Some("low"))?)?;
    let initial = Desktop::new(access.clone()).configured()?;
    assert!(matches!(
        initial.act(Action::FinishSetup {
            revision: initial.preferences()?.data.revision,
            project: Some(key.clone()),
            read_only: true,
            set_default: None,
        }),
        ActionResult::Done { .. }
    ));
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(serde_json::json!({"error":{"code":"invalid_api_key"}})),
        )
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    let rev = initial.home(home(&key))?.data.revision.ok_or("revision")?;
    let ActionResult::Done { session: Some(id) } = initial.act(start(&key, &rev, vec![])) else {
        return Err("start".into());
    };
    await_task(&initial, &id).await?;
    drop(initial);
    access.save_default_model(&crate::Selection::default())?;
    let desktop = Desktop::new(temporary(temp.path(), &server, vault)).configured()?;
    let view = desktop.session(&id)?;
    let retry = || Action::RecoverTask {
        id: id.clone(),
        after: view.seq,
        choice: TaskRemedy::Retry,
    };
    let follow = || Action::Message {
        id: id.clone(),
        text: "Continue".into(),
        queue: false,
        pasted: None,
        model_choice: None,
        after: None,
    };
    assert_eq!(view.data.data.hint, "deepseek-v4-pro · low");
    assert_eq!(
        desktop.home(home(&key))?.data.model.as_deref(),
        Some(DEFAULT_MODEL)
    );
    desktop.guard_window(&retry())?;
    access.set_provider(&project, api, false)?;
    assert_eq!(desktop.session(&id)?.data.data.can_control, Some(false));
    assert!(matches!(desktop.act(retry()), ActionResult::Refused { .. }));
    assert!(matches!(
        desktop.act(follow()),
        ActionResult::Refused { .. }
    ));
    assert_eq!(server.received_requests().await.ok_or("requests")?.len(), 1);
    access.set_provider(&project, api, true)?;
    Mock::given(method("POST")).and(path("/responses"))
        .respond_with(answer_with_calls(serde_json::json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Ready"}]}])))
        .expect(2).mount(&server).await;
    assert!(matches!(desktop.act(retry()), ActionResult::Done { .. }));
    await_task(&desktop, &id).await?;
    assert!(matches!(desktop.act(follow()), ActionResult::Done { .. }));
    await_task(&desktop, &id).await?;
    let sent = server.received_requests().await.ok_or("requests")?;
    assert_eq!(sent.len(), 3);
    for r in sent {
        let body: serde_json::Value = serde_json::from_slice(&r.body)?;
        assert_eq!(body["model"], "deepseek-v4-pro");
        assert_eq!(body["reasoning"]["effort"], "low");
    }
    Ok(())
}
