use super::*;
use crate::desktop::ToolChange;

#[tokio::test]
async fn an_executor_exercise_runs_only_after_consent() -> Result {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/desktop-trial.json");
    cart(&path, None).await
}

#[cfg(all(feature = "learning", feature = "live"))]
#[tokio::test]
#[ignore = "One paid read-only cart task from the executor page"]
async fn record_desktop_trial() -> Result {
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
    let desktop = Desktop::new(access.clone());
    let before = desktop.equipment(&key)?.data;
    let action = || Action::ManageTools {
        project: key.clone(),
        revision: before.revision.clone(),
        change: ToolChange::Trial {
            who: ExecutorId::Native,
        },
    };
    assert!(matches!(
        trial(&desktop, &key, action(), false).await?,
        ActionResult::Refused { .. }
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
    let ActionResult::Done { session: Some(id) } = trial(&desktop, &key, action(), true).await?
    else {
        return Err("trial".into());
    };
    await_task(&desktop, &id).await?;
    let events = access.events(&project, id.split_once('-').ok_or("session")?.1, 0)?;
    super::prompts::verify_requests(live, &server, &events, path).await?;
    assert!(desktop.session(&id)?.data.data.problem.is_none());
    assert_eq!(fs::read_to_string(project.join("cart.js"))?, source);
    Ok(())
}
async fn trial(
    desktop: &Desktop,
    project: &str,
    action: Action,
    allow: bool,
) -> Result<ActionResult> {
    let prompts = crate::desktop::Prompts::default();
    let desktop = desktop.clone().with_prompts(prompts.clone());
    let client = desktop.clone();
    let task = tokio::task::spawn_blocking(move || client.act(action));
    for _ in 0..400 {
        if let Some(req) = desktop.knowledge_review(project)?.data {
            assert!(
                req.facts
                    .iter()
                    .any(|f| f.value.contains("without changing files"))
            );
            assert!(matches!(
                prompts.approve(&req.session, &req.id, &req.digest, allow),
                ActionResult::Done { .. }
            ));
            return Ok(task.await?);
        }
        if task.is_finished() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    Err("exercise consent missing".into())
}
