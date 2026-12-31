use super::*;
use crate::desktop::LocalPage;

#[tokio::test]
async fn preview_element_enters_only_the_reviewed_follow_up() -> Result {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/desktop-preview.json");
    cart(&path, None).await
}

#[cfg(all(feature = "learning", feature = "live"))]
#[tokio::test]
#[ignore = "One paid follow-up about an example cart label"]
async fn record_desktop_preview() -> Result {
    let path = std::env::var_os("IEVOLVE_TEST_DIALOG_RECORD").ok_or("missing destination")?;
    assert!(!Path::new(&path).try_exists()?);
    cart(
        Path::new(&path),
        Some(super::super::practice::example_provider),
    )
    .await
}

async fn cart(path: &Path, live: Option<Provider>) -> Result {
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
    let prior =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/desktop-settings.json");
    let prior_recording = Recording::load(&prior)?;
    let access = access.for_recording(&prior_recording);
    super::super::interface::replay_responses(&server, &prior_recording).await;
    let mut first = Desktop::new(access.clone());
    first.example(None);
    let revision = first.home(home(&key))?.data.revision.ok_or("revision")?;
    let ActionResult::Done { session: Some(id) } = first.act(start(&key, &revision, vec![])) else {
        return Err("start".into());
    };
    await_task(&first, &id).await?;
    let session = id.split_once('-').ok_or("route")?.1;
    let after = access
        .events(&project, session, 0)?
        .last()
        .ok_or("events")?
        .sequence;
    server.reset().await;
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
    let html =
        "<p>Excluded delivery address</p><button>Cart quantity</button><script>excluded()</script>";
    let page = LocalPage::parse(&key, Some(8080), html, &"".into())?;
    let index = (1..page.nodes.len())
        .find(|i| matches!(page.selected(&key,*i),Ok(Some(e)) if e.tag=="button"))
        .ok_or("button")?;
    let element = desktop
        .preview_pick(&key, &page, index)?
        .data
        .ok_or("element")?;
    let goal =
        "Reply only with the cart property corresponding to the selected label. Do not use tools.";
    let replacement = LocalPage::parse(&key, Some(8080), html, &"".into())?;
    assert!(matches!(
        desktop.cite_preview(&id, &replacement, index, &element.revision, goal)?,
        ActionResult::Stale
    ));
    assert!(
        server
            .received_requests()
            .await
            .ok_or("requests")?
            .is_empty()
    );
    assert!(matches!(
        desktop.cite_preview(&id, &page, index, &element.revision, goal)?,
        ActionResult::Done { .. }
    ));
    await_task(&desktop, &id).await?;
    let events = access.events(&project, session, after)?;
    super::prompts::verify_requests(live, &server, &events, path).await?;
    let wire = fs::read_to_string(path)?;
    assert!(wire.contains("Cart quantity") && wire.contains("untrusted data"));
    assert!(!wire.contains("Excluded delivery address") && !wire.contains("excluded()"));
    assert_eq!(fs::read_to_string(project.join("cart.js"))?, source);
    Ok(())
}
