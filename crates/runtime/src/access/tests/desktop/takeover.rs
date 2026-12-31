use super::*;

#[tokio::test]
async fn a_terminal_transfer_is_local_until_a_follow_up_is_sent() -> Result {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/desktop-takeover.json");
    takeover(&path, None).await
}

#[cfg(all(feature = "learning", feature = "live"))]
#[tokio::test]
#[ignore = "One paid read-only follow-up after transferring the sample cart"]
async fn record_desktop_takeover() -> Result {
    let path = std::env::var_os("IEVOLVE_TEST_DIALOG_RECORD").ok_or("missing destination")?;
    assert!(!Path::new(&path).try_exists()?);
    takeover(
        Path::new(&path),
        Some(super::super::practice::example_provider),
    )
    .await
}

async fn takeover(path: &Path, live: Option<Provider>) -> Result {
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
    let (terminal, session) = access.claim(&project, None)?;
    let id = format!("{key}-{session}");
    let root = access.consent.state_root(&project, false)?;
    let mut journal =
        ievolve_supervisor::Session::open(&root, &*terminal.credentials, Some(&session))?;
    journal.record_event(&ievolve_core::AgentEvent::Text("Terminal progress".into()))?;
    drop(journal);
    drop(terminal);
    let desktop = Desktop::new(access.clone());
    let before = desktop.session(&id)?;
    assert_eq!(before.data.data.can_take_over, Some(true));
    let claim = |mode| Action::TakeOver {
        id: id.clone(),
        after: before.seq,
        mode,
    };
    assert!(matches!(
        desktop.act(claim(GrantMode::Auto)),
        ActionResult::Refused { .. }
    ));
    access.set(&project, false)?;
    assert_eq!(desktop.session(&id)?.data.data.can_take_over, Some(false));
    assert!(matches!(
        desktop.act(claim(GrantMode::Read)),
        ActionResult::Refused { .. }
    ));
    access.set(&project, true)?;
    assert!(matches!(
        desktop.act(claim(GrantMode::Read)),
        ActionResult::Done { .. }
    ));
    await_task(&desktop, &id).await?;
    assert_eq!(desktop.session(&id)?.data.data.can_control, Some(true));
    assert!(matches!(
        desktop.act(claim(GrantMode::Each)),
        ActionResult::Stale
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
    let mut desktop = Desktop::new(access.clone());
    desktop.example(record);
    let result=desktop.act(Action::Message{id:id.clone(),text:"Use the read tool once on cart.js. Reply with only the exported function name. Do not use other tools.".into(),queue:false,pasted:None,model_choice:None,after:None});
    assert!(matches!(result, ActionResult::Done { .. }), "{result:?}");
    await_task(&desktop, &id).await?;
    let events = access.events(&project, &session, 0)?;
    super::prompts::verify_requests(live, &server, &events, path).await?;
    let view = Desktop::new(access).session(&id)?.data.data;
    assert!(view.problem.is_none());
    assert!(matches!(view.mode, GrantMode::Read));
    assert!(
        view.items
            .iter()
            .any(|item| matches!(item,SessionItem::Text{text} if text=="Terminal progress"))
    );
    assert_eq!(fs::read_to_string(project.join("cart.js"))?, source);
    assert_eq!(fs::read_dir(&project)?.count(), 1);
    Ok(())
}
