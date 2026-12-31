use super::*;
use crate::desktop::{AccessChange, Usage};

#[tokio::test]
async fn explicit_desktop_skill_excludes_unrequested_references() -> Result {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/desktop-skill.json");
    cart(&path, None).await
}

#[cfg(all(feature = "learning", feature = "live"))]
#[tokio::test]
#[ignore = "One paid read-only cart task with a named manual skill"]
async fn record_desktop_skill() -> Result {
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
    for (name, text, mode) in [
        (
            "cart-rule",
            "The two property names are visible in the example source.",
            Usage::Manual,
        ),
        ("extra-rule", "Unrequested sample instructions", Usage::Off),
    ] {
        let dir = project.join(".agents/skills").join(name);
        fs::create_dir_all(&dir)?;
        fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: Unrequested catalog item\n---\n{text}"),
        )?;
        assert!(matches!(
            desktop.act(Action::ManageAccess {
                project: key.clone(),
                revision: desktop.project_access(&key)?.data.revision,
                change: AccessChange::Skill {
                    name: name.into(),
                    usage: mode
                }
            }),
            ActionResult::Done { .. }
        ));
    }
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
    let goal = format!("/cart-rule {TASK}");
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
    await_task(&desktop, &id).await?;
    let events = access.events(&project, id.split_once('-').ok_or("session")?.1, 0)?;
    super::prompts::verify_requests(live, &server, &events, path).await?;
    let wire = fs::read_to_string(path)?;
    assert!(wire.contains("The two property names are visible"));
    assert!(!wire.contains("Unrequested") && !wire.contains("extra-rule"));
    assert!(desktop.session(&id)?.data.data.problem.is_none());
    assert_eq!(fs::read_to_string(project.join("cart.js"))?, source);
    Ok(())
}
