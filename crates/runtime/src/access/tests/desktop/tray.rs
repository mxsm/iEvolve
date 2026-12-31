use super::*;
use crate::desktop::{Notification, TaskEvent};

#[tokio::test]
async fn the_tray_never_gets_a_goal_and_a_declined_exit_keeps_the_controller() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    let project = temp.path().join("shop");
    fs::create_dir(&project)?;
    let key = access.remember_project(&project)?;
    access.set(&project, true)?;
    let (tx, rx) = std::sync::mpsc::channel();
    let desktop = Desktop::new(access.clone()).with_notifications(move |event| {
        let _ = tx.send(event);
    });
    Mock::given(method("POST")).and(path("/v1/responses"))
        .respond_with(answer_with_calls(serde_json::json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Saved"}]}])).set_delay(Duration::from_millis(600)))
        .expect(1).mount(&server).await;
    let revision = desktop.home(home(&key))?.data.revision.ok_or("revision")?;
    let ActionResult::Done { session: Some(id) } = desktop.act(start(&key, &revision, vec![]))
    else {
        return Err("start".into());
    };
    let snapshot = desktop.tray()?.data;
    assert_eq!(snapshot.len(), 1);
    assert_eq!(snapshot[0].id, id);
    assert_eq!(snapshot[0].project, "shop");
    assert!(matches!(snapshot[0].status, Status::Now));
    let text = serde_json::to_string(&snapshot)?;
    assert!(
        !text.contains("cart.js") && !text.contains("Saved") && !text.contains("property names")
    );
    assert!(!desktop.stop_for_exit(|tasks| {
        assert_eq!(tasks[0].id, id);
        false
    })?);
    // Nothing polls the session while the window is hidden.
    let event = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let Ok(item) = rx.try_recv() {
                return item;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await?;
    assert_eq!(
        event,
        Notification {
            project: "shop".into(),
            event: TaskEvent::Finished
        }
    );
    await_task(&desktop, &id).await?;
    assert!(desktop.tray()?.data.is_empty() && rx.try_recv().is_err());
    assert!(
        Desktop::new(access)
            .session(&id)?
            .data
            .data
            .items
            .iter()
            .any(|i| matches!(i,SessionItem::Text{text} if text=="Saved"))
    );
    Ok(())
}

#[tokio::test]
async fn confirmed_exit_stops_only_owned_work_and_reopens_the_journal() -> Result {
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
        .respond_with(answer_with_calls(serde_json::json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Late"}]}])).set_delay(Duration::from_secs(30)))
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
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await?;
    let other = Desktop::new(access.clone());
    assert!(other.tray()?.data.is_empty());
    assert!(other.stop_for_exit(|_| false)?);
    let worker = desktop.clone();
    assert!(
        tokio::task::spawn_blocking(move || worker.stop_for_exit(|rows| rows.len() == 1)).await??
    );
    assert!(desktop.tray()?.data.is_empty());
    server.reset().await;
    Mock::given(method("POST")).and(path("/v1/responses"))
        .respond_with(answer_with_calls(serde_json::json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Resumed"}]}])))
        .expect(1).mount(&server).await;
    let next = Desktop::new(access);
    assert!(matches!(
        next.act(Action::Message {
            id: id.clone(),
            text: "Continue".into(),
            pasted: Some(false),
            model_choice: None,
            after: None,
            queue: false
        }),
        ActionResult::Done { .. }
    ));
    await_task(&next, &id).await?;
    let history = next.session(&id)?.data.data;
    assert!(
        history
            .items
            .iter()
            .any(|i| matches!(i,SessionItem::Text{text} if text=="Resumed"))
    );
    assert!(
        !history
            .items
            .iter()
            .any(|i| matches!(i,SessionItem::Text{text} if text=="Late"))
    );
    Ok(())
}

#[tokio::test]
async fn a_background_cart_turn_finishes_without_a_renderer() -> Result {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/desktop-tray.json");
    super::settings::cart(&path, None, super::settings::Check::Tray).await
}

#[cfg(all(feature = "learning", feature = "live"))]
#[tokio::test]
#[ignore = "One paid read-only background turn on the example cart"]
async fn record_desktop_tray() -> Result {
    let path = std::env::var_os("IEVOLVE_TEST_DIALOG_RECORD").ok_or("missing destination")?;
    assert!(!Path::new(&path).try_exists()?);
    super::settings::cart(
        Path::new(&path),
        Some(super::super::practice::example_provider),
        super::settings::Check::Tray,
    )
    .await
}
