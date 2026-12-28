use super::*;
use crate::desktop::{
    Action, ActionResult, Desktop, ExecutorId, GrantMode, HomeArgs, Selection, SessionItem, Status,
};
use ievolve_model::{Recording, openai::response_body};

const TASK: &str = "Use the read tool once on cart.js. Reply with only the two item property names in source order separated by a space. Do not use other tools.";

fn home(id: &str) -> HomeArgs {
    HomeArgs {
        project: Some(id.into()),
        text: Some(TASK.into()),
        mode: Some(GrantMode::Read),
    }
}

fn start(id: &str, revision: &str, omit: Vec<String>) -> Action {
    Action::Start {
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
    cart(&path, None).await
}

#[cfg(all(feature = "learning", feature = "live"))]
#[tokio::test]
#[ignore = "One paid desktop conversation in a disposable cart"]
async fn record_desktop_cart() -> Result {
    let output = std::env::var_os("IEVOLVE_TEST_DESKTOP_RECORD").ok_or("missing destination")?;
    assert!(!Path::new(&output).try_exists()?);
    cart(Path::new(&output), Some(super::practice::example_provider)).await
}

type Provider = fn(CloudAccess) -> Result<CloudAccess>;

async fn cart(path: &Path, live: Option<Provider>) -> Result {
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
        fs::read_to_string(fixture)?.replace("\r\n", "\n"),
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
        super::interface::replay_responses(&server, &Recording::load(path)?).await;
        (access, None)
    };
    let mut desktop = Desktop::new(access.clone());
    desktop.example(record);
    let preview = desktop.home(home(&key))?.data;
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
    let result = desktop.act(start(&key, &preview.revision.ok_or("revision")?, omit));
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
    assert!(matches!(reopened.items.first(),Some(SessionItem::User{text,..}) if text==TASK));
    assert!(
        reopened
            .items
            .iter()
            .any(|item| matches!(item, SessionItem::Text{text} if text.trim()=="cents quantity")),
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
