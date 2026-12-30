use super::*;
use crate::desktop::KnowledgeChange;

#[tokio::test]
async fn a_local_memory_does_not_enter_the_next_model_request() -> Result {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/desktop-memory.json");
    cart(&path, None).await
}

#[cfg(all(feature = "learning", feature = "live"))]
#[tokio::test]
#[ignore = "One paid read-only cart task after restricting a sample memory"]
async fn record_desktop_memory() -> Result {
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
    access.memory_command(
        &project,
        "/remember Private | total | cart.js | Never share this entry",
    )?;
    let desktop = Desktop::new(access.clone());
    let before = desktop.knowledge(&key)?.data;
    assert!(!before.memories[0].local);
    assert!(matches!(
        desktop.act(Action::ManageKnowledge {
            project: key.clone(),
            revision: before.revision,
            change: KnowledgeChange::Local {
                id: before.memories[0].id.clone()
            }
        }),
        ActionResult::Done { .. }
    ));
    assert!(
        access
            .project_store(&project)?
            .entries()?
            .iter()
            .all(|e| e.sharing == "local")
    );
    assert!(desktop.home(home(&key))?.data.carried.is_empty());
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
    let preview = desktop.home(home(&key))?.data;
    assert!(preview.carried.is_empty());
    let ActionResult::Done { session: Some(id) } =
        desktop.act(start(&key, &preview.revision.ok_or("revision")?, vec![]))
    else {
        return Err("start".into());
    };
    await_task(&desktop, &id).await?;
    let events = access.events(&project, id.split_once('-').ok_or("session")?.1, 0)?;
    super::prompts::verify_requests(live, &server, &events, path).await?;
    assert!(!fs::read_to_string(path)?.contains("Never share this entry"));
    assert!(desktop.session(&id)?.data.data.problem.is_none());
    assert_eq!(fs::read_to_string(project.join("cart.js"))?, source);
    Ok(())
}
