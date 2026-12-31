use super::*;
use crate::desktop::{
    Action, ActionResult, Desktop, ExecutorId, GrantMode, HomeArgs, Selection, SessionItem, Status,
};
use ievolve_model::{Recording, openai::response_body};

mod equipment;
mod knowledge;
mod native;
mod onboarding;
mod permissions;
mod preview;
mod problems;
mod prompts;
mod settings;
mod takeover;
mod tray;

const TASK: &str = "Use the read tool once on cart.js. Reply with only the two item property names in source order separated by a space. Do not use other tools.";

fn home(id: &str) -> HomeArgs {
    HomeArgs {
        model_choice: None,
        who: None,
        project: Some(id.into()),
        text: Some(TASK.into()),
        mode: Some(GrantMode::Read),
    }
}

fn start(id: &str, revision: &str, omit: Vec<String>) -> Action {
    Action::Start {
        pasted: None,
        model_choice: None,
        plan: None,
        project: id.into(),
        text: TASK.into(),
        who: ExecutorId::Native,
        mode: GrantMode::Read,
        selection: Some(Selection {
            revision: revision.into(),
            omit,
        }),
    }
}

#[tokio::test]
async fn unregistered_workers_are_disabled_and_a_forged_start_cannot_use_the_native_preview()
-> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    let project = temp.path().join("cart");
    fs::create_dir(&project)?;
    let key = access.remember_project(&project)?;
    access.set(&project, true)?;
    let desktop = Desktop::new(access);
    let view = desktop
        .home(HomeArgs {
            mode: Some(GrantMode::Each),
            ..home(&key)
        })?
        .data;
    let choices = view.executors.ok_or("no executor choices")?;
    assert_eq!(choices.len(), 4);
    assert!(
        choices
            .iter()
            .any(|e| e.id == ExecutorId::Native && e.reason.is_none())
    );
    let unavailable = if cfg!(target_os = "linux") {
        "executor_missing"
    } else {
        "executor_platform"
    };
    for who in [ExecutorId::Dsh, ExecutorId::Codex, ExecutorId::Pi] {
        assert!(
            choices
                .iter()
                .any(|e| e.id == who && e.reason.as_deref() == Some(unavailable))
        );
        let mut request = start(&key, view.revision.as_deref().ok_or("revision")?, vec![]);
        if let Action::Start {
            who: selected,
            mode,
            ..
        } = &mut request
        {
            *selected = who;
            *mode = GrantMode::Each;
        }
        assert!(
            matches!(desktop.act(request),ActionResult::Refused{reason} if reason.code==unavailable)
        );
    }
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
async fn preview_is_local_and_does_not_grant_consent_or_accept_stale_choices() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    let project = temp.path().join("shop");
    fs::create_dir(&project)?;
    let key = access.remember_project(&project)?;
    let desktop = Desktop::new(access.clone());
    assert!(desktop.home(home("../other")).is_err());
    let revision = desktop
        .home(home(&key))?
        .data
        .revision
        .ok_or("missing revision")?;
    assert!(matches!(
        desktop.act(start(&key, &revision, vec![])),
        ActionResult::Refused { .. }
    ));
    assert!(!access.check_consent(&project));
    access.set(&project, true)?;
    access.memory_command(&project, "/remember Cart | total | quantity | Use units")?;
    let next = desktop.home(home(&key))?.data;
    assert_eq!(next.carried.len(), 1);
    access.set_provider(&project, NativeProvider::DeepSeek, true)?;
    let flash = desktop
        .home(HomeArgs {
            model_choice: Some(crate::desktop::ModelChoice {
                model: "deepseek-flash".into(),
                effort: "high".into(),
            }),
            ..home(&key)
        })?
        .data;
    assert!(flash.carried.is_empty());
    assert_ne!(flash.revision, next.revision);
    assert_eq!(flash.model.as_deref(), Some("deepseek-flash"));
    assert!(matches!(
        desktop.act(start(&key, &revision, vec![])),
        ActionResult::Stale
    ));
    let revision = next.revision.ok_or("missing revision")?;
    assert!(matches!(
        desktop.act(start(&key, &revision, vec!["required".into()])),
        ActionResult::Stale
    ));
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
async fn starting_a_worker_never_depends_on_the_first_catalog_poll() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    let project = temp.path().join("example");
    fs::create_dir(&project)?;
    let key = access.remember_project(&project)?;
    access.set(&project, true)?;
    let desktop = Desktop::new(access.clone());
    Mock::given(method("POST")).and(path("/v1/responses"))
        .respond_with(answer_with_calls(serde_json::json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Saved"}]}])).set_delay(Duration::from_millis(350)))
        .expect(1).mount(&server).await;
    let revision = desktop
        .home(home(&key))?
        .data
        .revision
        .ok_or("missing revision")?;
    let ActionResult::Done { session: Some(id) } = desktop.act(start(&key, &revision, vec![]))
    else {
        return Err("no session".into());
    };
    assert!(matches!(
        desktop.act(Action::ForgetProject { id: key }),
        ActionResult::Refused { .. }
    ));
    await_task(&desktop, &id).await?;
    let history = Desktop::new(access).session(&id)?.data;
    assert!(
        history
            .data
            .items
            .iter()
            .any(|item| matches!(item, SessionItem::Text{text} if text=="Saved")),
        "{:?}",
        history.data.items
    );
    Ok(())
}

async fn await_task(desktop: &Desktop, id: &str) -> Result {
    tokio::time::timeout(Duration::from_secs(105), async {
        loop {
            let projects = desktop.projects()?;
            if let Some(row) = projects
                .data
                .iter()
                .flat_map(|p| &p.sessions)
                .find(|row| row.id == id)
                && matches!(row.status, Status::Idle | Status::Bad)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
        Ok::<_, crate::Refusal>(())
    })
    .await??;
    Ok(())
}

#[tokio::test]
async fn reopen_a_real_desktop_conversation_without_the_omitted_context() -> Result {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/desktop-cart.json");
    cart(&path, None, false).await
}

#[cfg(all(feature = "learning", feature = "live"))]
#[tokio::test]
#[ignore = "One paid desktop conversation in a disposable cart"]
async fn record_desktop_cart() -> Result {
    let output = std::env::var_os("IEVOLVE_TEST_DESKTOP_RECORD").ok_or("missing destination")?;
    assert!(!Path::new(&output).try_exists()?);
    cart(
        Path::new(&output),
        Some(super::practice::example_provider),
        false,
    )
    .await
}

type Provider = fn(CloudAccess) -> Result<CloudAccess>;

#[tokio::test]
async fn desktop_checks_cannot_be_replaced_by_an_omission_or_a_new_command() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    let project = temp.path().join("shop");
    fs::create_dir(&project)?;
    let key = access.remember_project(&project)?;
    access.set(&project, true)?;
    let desktop = Desktop::new(access.clone());
    let config = project.join("ievolve-checks.json");
    let required = r#"[{"requirement":"Price","command":"python3 test.py"}]"#;
    fs::write(&config, required)?;
    fs::write(
        temp.path().join("state/hooks.json"),
        r#"{"local":true,"hooks":[],"checks":{"lint":"python3 lint.py"}}"#,
    )?;
    let preview = desktop.home(home(&key))?.data;
    assert_eq!(preview.criteria.len(), 2);
    assert_eq!(preview.criteria[0].choice, None);
    let optional = preview.criteria[1]
        .choice
        .clone()
        .ok_or("missing optional check")?;
    let revision = preview.revision.ok_or("revision")?;
    assert!(matches!(
        desktop.act(start(&key, &revision, vec!["Price".into()])),
        ActionResult::Stale
    ));
    fs::write(&config, required.replace("test.py", "other.py"))?;
    assert!(matches!(
        desktop.act(start(&key, &revision, vec![])),
        ActionResult::Stale
    ));
    assert!(
        server
            .received_requests()
            .await
            .ok_or("requests")?
            .is_empty()
    );
    Mock::given(method("POST")).and(path("/v1/responses"))
        .respond_with(answer_with_calls(serde_json::json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Plan"}]}])))
        .mount(&server).await;
    let revision = desktop.home(home(&key))?.data.revision.ok_or("revision")?;
    let ActionResult::Done { session: Some(id) } =
        desktop.act(start(&key, &revision, vec![optional]))
    else {
        return Err("start".into());
    };
    await_task(&desktop, &id).await?;
    let root = access.consent.state_root(&project, false)?;
    let journal = ievolve_supervisor::Session::open(
        &root,
        &*access.credentials,
        Some(id.split_once('-').ok_or("route")?.1),
    )?;
    assert_eq!(journal.checks().len(), 1);
    assert_eq!(journal.checks()[0].command, "python3 other.py");
    drop(journal);
    let ActionResult::Done {
        session: Some(second),
    } = desktop.act(start(&key, &revision, vec![]))
    else {
        return Err("second session".into());
    };
    await_task(&desktop, &second).await?;
    let criteria = Desktop::new(access.clone())
        .session(&second)?
        .data
        .data
        .criteria;
    assert_eq!(criteria.len(), 2);
    assert_eq!(criteria[0].from, "ievolve-checks.json");
    assert_eq!(criteria[1].from, "hooks.json");
    assert_eq!(desktop.session(&id)?.data.data.criteria.len(), 1);
    assert!(
        !desktop
            .session(&id)?
            .data
            .data
            .items
            .iter()
            .any(|i| matches!(i, SessionItem::Step { .. }))
    );
    Ok(())
}

#[tokio::test]
async fn desktop_intervention_reaches_the_next_request_before_the_fifo_and_survives_reopening()
-> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    let project = temp.path().join("shop");
    fs::create_dir(&project)?;
    let key = access.remember_project(&project)?;
    access.set(&project, true)?;
    let desktop = Desktop::new(access.clone());
    Mock::given(method("POST")).and(path("/v1/responses"))
        .respond_with(answer_with_calls(serde_json::json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Progress"}]}])).set_delay(Duration::from_millis(600)))
        .mount(&server).await;
    let revision = desktop.home(home(&key))?.data.revision.ok_or("revision")?;
    let ActionResult::Done { session: Some(id) } = desktop.act(start(&key, &revision, vec![]))
    else {
        return Err("start".into());
    };
    tokio::time::timeout(Duration::from_secs(10), async {
        while server
            .received_requests()
            .await
            .is_none_or(|r| r.is_empty())
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    for (text, queue) in [("inspect second", true), ("inspect first", false)] {
        let action = Action::Message {
            id: id.clone(),
            text: text.into(),
            queue,
            pasted: Some(queue),
            model_choice: None,
            after: None,
        };
        assert!(matches!(desktop.act(action), ActionResult::Done { .. }));
    }
    await_task(&desktop, &id).await?;
    let requests = server.received_requests().await.ok_or("requests")?;
    assert_eq!(requests.len(), 3);
    let text = |i: usize| String::from_utf8_lossy(&requests[i].body);
    assert!(text(1).contains("inspect first") && !text(1).contains("inspect second"));
    assert!(text(2).contains("inspect second"));
    let reopened = Desktop::new(access).session(&id)?.data.data;
    assert!(reopened.queued.is_none());
    let inputs = reopened
        .items
        .iter()
        .filter_map(|i| {
            if let SessionItem::User { text, .. } = i {
                Some(text.as_str())
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(inputs, [TASK, "inspect first", "inspect second"]);
    Ok(())
}

#[tokio::test]
async fn desktop_controls_share_a_sealed_queue_and_refuse_a_locked_terminal() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    let project = temp.path().join("shop");
    fs::create_dir(&project)?;
    let key = access.remember_project(&project)?;
    access.set(&project, true)?;
    let desktop = Desktop::new(access.clone());
    let (owner, session) = access.claim(&project, None)?;
    let route = format!("{key}-{session}");
    let waiting = desktop.session(&route)?.data.data;
    assert_eq!(waiting.problem.ok_or("missing lock")?.code, "terminal");
    assert_eq!(waiting.can_control, Some(false));
    let queue = |id: &str| Action::Message {
        id: id.into(),
        text: "Queued input".into(),
        queue: true,
        pasted: Some(true),
        model_choice: None,
        after: None,
    };
    assert!(matches!(
        desktop.act(queue(&route)),
        ActionResult::Refused { .. } | ActionResult::Stale
    ));
    assert!(owner.pending(&project, &session)?.is_empty());
    assert!(
        access
            .replace_pending(&project, &session, &["forged".into()])
            .is_err()
    );
    owner.replace_pending(&project, &session, &["From the terminal".into()])?;
    assert!(access.pending(&project, &session).is_err());
    drop(owner);
    assert_eq!(
        desktop.session(&route)?.data.data.queued.as_deref(),
        Some("From the terminal")
    );
    Mock::given(method("POST")).and(path("/v1/responses"))
        .respond_with(answer_with_calls(serde_json::json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Done"}]}])).set_delay(Duration::from_secs(5)))
        .mount(&server).await;
    let revision = desktop.home(home(&key))?.data.revision.ok_or("revision")?;
    let ActionResult::Done { session: Some(id) } = desktop.act(start(&key, &revision, vec![]))
    else {
        return Err("did not start".into());
    };
    tokio::time::timeout(Duration::from_secs(12), async {
        while server
            .received_requests()
            .await
            .is_none_or(|r| r.is_empty())
        {
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await?;
    let change = |after, queue| Action::Message {
        id: id.clone(),
        text: "Should not be sent".into(),
        queue,
        pasted: None,
        model_choice: Some(crate::desktop::ModelChoice {
            model: "gpt-6.2-sol".into(),
            effort: "high".into(),
        }),
        after: Some(after),
    };
    let running = desktop.session(&id)?;
    for queue in [false, true] {
        assert!(matches!(
            desktop.act(change(running.seq, queue)),
            ActionResult::Stale
        ));
    }
    assert!(matches!(desktop.act(queue(&id)), ActionResult::Done { .. }));
    let reader = Desktop::new(access.clone());
    let saved = reader.session(&id)?.data.data;
    assert_eq!(saved.queued.as_deref(), Some("Queued input"));
    assert!(matches!(
        reader.act(Action::Interrupt { id: id.clone() }),
        ActionResult::Stale | ActionResult::Refused { .. }
    ));
    assert!(matches!(
        desktop.act(Action::Queue {
            id: id.clone(),
            send: true,
            token: Some("forged".into())
        }),
        ActionResult::Stale
    ));
    let interrupted = desktop.act(Action::Interrupt { id: id.clone() });
    assert!(
        matches!(interrupted, ActionResult::Done { .. }),
        "{interrupted:?}"
    );
    await_task(&desktop, &id).await?;
    assert_eq!(server.received_requests().await.ok_or("requests")?.len(), 1);
    assert!(
        desktop
            .session(&id)?
            .data
            .data
            .items
            .iter()
            .all(|i| !matches!(i,SessionItem::Text{text} if text=="Done"))
    );
    assert!(desktop.session(&id)?.data.data.queued.is_none());
    let (_, sid) = id.split_once('-').ok_or("session")?;
    let (controller, _) = access.claim(&project, Some(sid))?;
    controller.replace_pending(&project, sid, &["Retain if refused".into(), "Later".into()])?;
    drop(controller);
    let pending = desktop.session(&id)?;
    assert!(matches!(
        desktop.act(change(pending.seq, false)),
        ActionResult::Stale
    ));
    let token = pending.data.data.queue_token;
    access.set(&project, false)?;
    assert!(matches!(
        desktop.act(Action::Queue {
            id: id.clone(),
            token,
            send: true
        }),
        ActionResult::Refused { .. }
    ));
    let (controller, _) = access.claim(&project, Some(sid))?;
    assert_eq!(
        controller.pending(&project, sid)?,
        ["Retain if refused".into(), "Later".into()]
    );
    assert_eq!(server.received_requests().await.ok_or("requests")?.len(), 1);
    Ok(())
}

#[tokio::test]
async fn desktop_planning_and_undo_need_a_current_checkpoint_and_never_write_a_plan() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    let project = temp.path().join("shop");
    fs::create_dir(&project)?;
    let key = access.remember_project(&project)?;
    access.set(&project, true)?;
    let desktop = Desktop::new(access.clone());
    Mock::given(method("POST")).and(path("/v1/responses"))
        .respond_with(answer_with_calls(serde_json::json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Inspect tests first."}]}])))
        .expect(1).mount(&server).await;
    let revision = desktop
        .home(home(&key))?
        .data
        .revision
        .ok_or("missing revision")?;
    let mut action = start(&key, &revision, vec![]);
    if let Action::Start { plan, .. } = &mut action {
        *plan = Some(true);
    }
    let ActionResult::Done { session: Some(id) } = desktop.act(action) else {
        return Err("did not start".into());
    };
    await_task(&desktop, &id).await?;
    let view = desktop.session(&id)?;
    assert_eq!(view.data.data.planning, Some(true));
    assert_eq!(view.data.data.checkpoint, Some(1));
    let undo = |after| Action::Undo {
        id: id.clone(),
        message: 1,
        after,
    };
    assert!(matches!(
        desktop.act(undo(0.try_into()?)),
        ActionResult::Stale
    ));
    assert!(matches!(
        desktop.act(undo(view.seq)),
        ActionResult::Done { .. }
    ));
    let restored = Desktop::new(access).session(&id)?;
    assert_eq!(restored.data.data.checkpoint, None);
    assert!(
        !restored
            .data
            .data
            .items
            .iter()
            .any(|v| matches!(v,SessionItem::Text{text} if text=="Inspect tests first."))
    );
    assert!(matches!(desktop.act(undo(view.seq)), ActionResult::Stale));
    assert_eq!(fs::read_dir(&project)?.count(), 0);
    Ok(())
}

#[tokio::test]
async fn replay_a_desktop_plan_with_no_workspace_changes() -> Result {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/desktop-plan.json");
    cart(&path, None, true).await
}

#[cfg(all(feature = "learning", feature = "live"))]
#[tokio::test]
#[ignore = "One paid desktop planning example"]
async fn record_desktop_plan() -> Result {
    let output = std::env::var_os("IEVOLVE_TEST_PLAN_RECORD").ok_or("missing destination")?;
    assert!(!Path::new(&output).try_exists()?);
    cart(
        Path::new(&output),
        Some(super::practice::example_provider),
        true,
    )
    .await
}

struct CartMemory(rusqlite::Connection);

impl CartMemory {
    fn day(&self, id: i64) -> rusqlite::Result<String> {
        self.0.query_row(
            "SELECT date(confirmed_at, 'unixepoch', 'localtime') FROM memory WHERE id=?1",
            [id],
            |row| row.get(0),
        )
    }

    fn restore(&self) -> Result {
        // Both cart tapes show M1 confirmed on this local day. The header
        // records the request date in UTC, which can be a different day.
        let changed = self.0.execute(
            "UPDATE memory SET confirmed_at=unixepoch('2026-12-27 12:00:00', 'utc')
             WHERE id=1 AND source='user' AND confirmed=1",
            [],
        )?;
        assert_eq!(changed, 1);
        assert_eq!(self.day(1)?, "2026-12-27");
        Ok(())
    }
}

async fn cart(path: &Path, live: Option<Provider>, planning: bool) -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault)
        .with_model(crate::select("gpt-6-luna", Some("none"))?);
    let project = temp.path().join("cart");
    fs::create_dir(&project)?;
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/js-cart/cart.js");
    fs::write(
        project.join("cart.js"),
        fs::read_to_string(&fixture)?.replace("\r\n", "\n"),
    )?;
    let key = access.remember_project(&project)?;
    access.set(&project, true)?;
    for line in [
        "/remember Cart | total | totalCents | Prices use cents",
        "/remember ExcludedTopic | total | cart.js | Omitted entry",
        "/remember Private | total | cart.js | Never share this entry",
        "/memory local 3",
    ] {
        access.memory_command(&project, line)?;
    }
    #[cfg(feature = "learning")]
    {
        let version = super::pins::fixture(&access, &project)?;
        super::pins::activate(&access, &project, &version)?;
    }
    let (access, record) = if let Some(provider) = live {
        (
            provider(access)?,
            Some(crate::review::recording(&project.canonicalize()?, path)?),
        )
    } else {
        let root = access.consent.state_root(&project, false)?;
        let memory = CartMemory(rusqlite::Connection::open(root.join("state.db"))?);
        // Exercise a different local day even when recording and replaying together.
        memory.0.execute(
            "UPDATE memory SET confirmed_at=unixepoch('2020-02-01 12:00:00', 'utc')",
            [],
        )?;
        memory.restore()?;
        assert_eq!(memory.day(2)?, "2020-02-01");
        assert_eq!(memory.day(3)?, "2020-02-01");
        let recording = Recording::load(path)?;
        super::interface::replay_responses(&server, &recording).await;
        (access.for_recording(&recording), None)
    };
    let mut desktop = Desktop::new(access.clone());
    desktop.example(record);
    let goal = if planning {
        "Use update_plan once with the single step Inspect cart tests. Do not edit or run commands. Reply only with the plan text Inspect cart tests."
    } else {
        TASK
    };
    let preview = desktop
        .home(HomeArgs {
            text: Some(goal.into()),
            ..home(&key)
        })?
        .data;
    assert_eq!(
        preview.carried.len(),
        if cfg!(feature = "learning") { 3 } else { 2 }
    );
    let omit = preview
        .carried
        .iter()
        .filter(|c| c.text != "Prices use cents")
        .filter_map(|c| c.choice.clone())
        .collect();
    let mut request = start(&key, &preview.revision.ok_or("revision")?, omit);
    if let Action::Start { text, plan, .. } = &mut request {
        *text = goal.into();
        *plan = Some(planning);
    }
    let result = desktop.act(request);
    let ActionResult::Done { session: Some(id) } = result else {
        return Err(format!("start failed: {result:?}").into());
    };
    let session = id.split_once('-').ok_or("route")?.1;
    await_task(&desktop, &id).await?;
    let events = access.events(&project, session, 0)?;
    if live.is_some() {
        let (mut n, mut input, mut output, mut cost) = (0, 0, 0, 0);
        for update in &events {
            if let ievolve_core::AgentEvent::Usage {
                tokens,
                usd_micros: Some(usd),
            } = &update.event
            {
                n += 1;
                input += tokens.input;
                output += tokens.output;
                cost += usd;
            }
        }
        eprintln!(
            "Desktop, {n} receipts, {cost} microdollars, {input} input and {output} output tokens"
        );
    }
    assert!(desktop.follow(&id, 0.try_into()?)?.is_some());
    drop(desktop);
    let reopened = Desktop::new(access).session(&id)?.data.data;
    assert!(matches!(reopened.items.first(),Some(SessionItem::User{text,..}) if text==goal));
    assert_eq!(reopened.planning, Some(planning));
    if planning {
        assert!(events.iter().any(
            |u| matches!(&u.event,ievolve_core::AgentEvent::Plan(steps) if !steps.is_empty())
        ));
        assert_eq!(fs::read_dir(&project)?.count(), 1);
        assert_eq!(
            fs::read_to_string(project.join("cart.js"))?,
            fs::read_to_string(&fixture)?.replace("\r\n", "\n")
        );
    }
    let expected = if planning {
        "Inspect cart tests"
    } else {
        "cents quantity"
    };
    assert!(
        reopened
            .items
            .iter()
            .any(|item| matches!(item, SessionItem::Text{text} if text.trim()==expected || (planning && text.trim()=="Inspect cart tests."))),
        "{:?}",
        reopened.items
    );
    let recording = Recording::load(path)?;
    assert!(recording.turns.len() >= 2);
    let requests = server.received_requests().await.ok_or("requests")?;
    if live.is_none() {
        assert_eq!(requests.len(), recording.turns.len());
    }
    for (i, turn) in recording.turns.iter().enumerate() {
        let body = response_body(&turn.request)?;
        let text = std::str::from_utf8(&body)?;
        assert!(text.contains("Prices use cents"));
        for absent in [
            "ExcludedTopic",
            "Omitted entry",
            "Never share this entry",
            "record_evidence",
            FAKE,
        ] {
            assert!(!text.contains(absent));
        }
        if live.is_none() {
            assert!(requests[i].body == body);
        }
    }
    Ok(())
}
