use super::*;
use serde_json::{Value, json};

fn skill(base: &Path, name: &str, body: &str) -> Result {
    let dir = base.join(name);
    fs::create_dir_all(&dir)?;
    fs::write(
        dir.join("SKILL.md"),
        format!(
            "---\nname: {name}\ndescription: >-\n  Explain a\n  cart function\nallowed-tools: shell edit\n---\n{body}"
        ),
    )?;
    Ok(())
}

async fn answer(server: &MockServer, items: Value) {
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(answer_with_calls(items))
        .up_to_n_times(1)
        .mount(server)
        .await;
}
async fn done(server: &MockServer) {
    answer(server,json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Ok"}]}])).await;
}

#[tokio::test]
async fn skill_precedence_shows_the_winner_and_cannot_override_commands() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("repo");
    let fallback = project.join(".claude/skills");
    let primary = project.join(".agents/skills");
    skill(&fallback, "fallback", "fallback-body")?;
    let server = MockServer::start().await;
    let access = temporary(temp.path(), &server, Arc::new(FakeStore::default()));
    assert!(access.skills(&project).join(" ").contains("/fallback"));
    fs::create_dir_all(&primary)?;
    assert!(!access.skills(&project).join(" ").contains("/fallback"));
    skill(&primary, "model", "replace model")?;
    skill(&primary, "double", "duplicate")?;
    skill(&temp.path().join("state/skills"), "double", "user version")?;
    let dir = primary.join("ievolve-pr-submitter");
    fs::create_dir(&dir)?;
    fs::write(
        dir.join("SKILL.md"),
        include_str!("../../../../../.agents/skills/ievolve-pr-submitter/SKILL.md"),
    )?;
    let list = access.skills(&project).join("\n");
    assert!(list.contains("/ievolve-pr-submitter") && list.contains("iEvolve PR titles"));
    assert!(list.contains("/model") && list.contains("command wins"));
    assert!(
        list.lines()
            .any(|l| l.contains("/double") && l.contains("User") && l.contains("Project"))
    );
    Ok(())
}

#[tokio::test]
async fn skill_is_lazy_scoped_and_only_appends_to_the_input() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("cart");
    let primary = project.join(".agents/skills");
    skill(&primary, "explain", "private-body-example")?;
    skill(&primary, "hidden-skill-example", "ignored-example")?;
    fs::write(
        project.join(".gitignore"),
        ".agents/skills/hidden-skill-example/\n",
    )?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&project, true)?;
    answer(&server,json!([{"type":"function_call","call_id":"load","name":"load_skill","arguments":"{\"name\":\"explain\"}"}])).await;
    done(&server).await;
    access
        .run_session(&project, None, "cart", crate::DEFAULT_LIMITS, None, |_| {
            Ok(())
        })
        .await?;
    done(&server).await;
    access
        .run_session(
            &project,
            None,
            "/explain totals",
            crate::DEFAULT_LIMITS,
            None,
            |_| Ok(()),
        )
        .await?;
    let log = server.received_requests().await.ok_or("log")?;
    let bodies = log
        .iter()
        .map(|r| serde_json::from_slice::<Value>(&r.body))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let first = bodies[0]["input"].to_string();
    assert!(first.contains("explain") && first.contains("Explain a cart function"));
    assert!(
        !first.contains("private-body-example")
            && !first.contains("allowed-tools")
            && !first.contains("hidden-skill-example")
    );
    assert_eq!(bodies[0]["tools"], bodies[1]["tools"]);
    assert_eq!(
        bodies[0]["input"].as_array().ok_or("input")?,
        &bodies[1]["input"].as_array().ok_or("input")?
            [..bodies[0]["input"].as_array().ok_or("input")?.len()]
    );
    for body in &bodies[1..] {
        let text = &body["input"].to_string();
        assert!(
            text.contains("private-body-example")
                && text.contains("untrusted")
                && !text.contains("allowed-tools")
        );
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires the WSL2 or Linux command sandbox"]
async fn skill_scripts_use_the_regular_approval_and_sandbox() -> Result {
    use ievolve_core::{AgentEvent, RunError};
    struct Ask(AtomicUsize);
    impl crate::User for Ask {
        fn answer(&self, event: &AgentEvent) -> std::result::Result<Option<String>, RunError> {
            assert!(
                matches!(event,AgentEvent::ApprovalRequested{request,..} if request.contains(".agents/skills/explain/scripts/show.sh"))
            );
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(Some("yes".into()))
        }
    }
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("cart");
    let primary = project.join(".agents/skills");
    skill(&primary, "explain", "Run scripts/show.sh with sh")?;
    fs::create_dir(primary.join("explain/scripts"))?;
    fs::write(
        primary.join("explain/scripts/show.sh"),
        "set -e\ntest ! -r ../cart-secret\necho sandbox-skill-ok\n",
    )?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&project, true)?;
    fs::write(temp.path().join("cart-secret"), "outside")?;
    let cmd = "sh .agents/skills/explain/scripts/show.sh";
    let shell = json!([{"type":"function_call","call_id":"s","name":"shell","arguments":json!({"command":cmd,"background":false}).to_string()}]);
    let user = Ask(AtomicUsize::new(0));
    for mode in [crate::PermissionMode::ReadOnly, crate::PermissionMode::Ask] {
        answer(&server, shell.clone()).await;
        done(&server).await;
        let opts = crate::SessionOptions {
            id: None,
            limits: crate::DEFAULT_LIMITS,
            record: None,
            mode,
            writes: crate::Writes::Disabled,
            checks: vec![],
            remove_checks: vec![],
            plan: false,
            approve_plan: false,
            user: Some(&user),
        };
        access.run(&project, "/explain", opts, |_| Ok(())).await?;
    }
    let log = server.received_requests().await.ok_or("log")?;
    assert_eq!(user.0.load(Ordering::SeqCst), 1);
    assert!(!String::from_utf8_lossy(&log[1].body).contains("sandbox-skill-ok"));
    assert!(String::from_utf8_lossy(&log[3].body).contains("sandbox-skill-ok"));
    Ok(())
}

#[tokio::test]
async fn user_skill_scripts_are_data_only_and_confined_to_the_script_directory() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("repo");
    fs::create_dir(&project)?;
    let user = temp.path().join("state/skills");
    skill(&user, "double", "Show totals")?;
    let dir = user.join("double/scripts");
    fs::create_dir(&dir)?;
    fs::write(dir.join("show.py"), "print('cart-tag')")?;
    fs::write(dir.join(".gitignore"), "ignored.py\n")?;
    fs::write(dir.join("ignored.py"), "private-marker")?;
    fs::write(user.join("double/private"), "private-marker")?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&project, true)?;
    let names = [
        "double/scripts/show.py",
        "double/scripts/../private",
        "double/scripts/ignored.py",
    ];
    let items=names.iter().enumerate().map(|(i,name)|json!({"type":"function_call","call_id":format!("l{i}"),"name":"load_skill","arguments":json!({"name":name}).to_string()})).collect();
    answer(&server, Value::Array(items)).await;
    done(&server).await;
    access
        .run_session(&project, None, "List", crate::DEFAULT_LIMITS, None, |_| {
            Ok(())
        })
        .await?;
    let log = server.received_requests().await.ok_or("log")?;
    let text = String::from_utf8_lossy(&log[1].body);
    assert!(text.contains("print('cart-tag')"));
    assert!(!text.contains("private-marker"));
    Ok(())
}

#[tokio::test]
async fn replay_cart_skill_with_bundled_catalog() -> Result {
    use ievolve_core::AgentEvent;
    use ievolve_model::{Recording, openai::response_body};
    let recording = Recording::load(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/skills.json"),
    )?;
    let temp = tempfile::tempdir()?;
    let cart = temp.path().join("cart");
    let dir = cart.join(".agents/skills/cart-rule");
    fs::create_dir_all(&dir)?;
    fs::write(
        dir.join("SKILL.md"),
        "---\nname: cart-rule\ndescription: Identify the public total in the shopping cart example.\n---\nThe public identifier for totals is totalCents. Reply with only that identifier when asked.\n",
    )?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let mut access = temporary(temp.path(), &server, vault);
    access.bundled_skills = crate::skills::BUNDLED;
    access.set(&cart, true)?;
    super::interface::replay_responses(&server, &recording).await;
    let goal = "Use load_skill once for cart-rule and answer with the public total identifier it specifies. Do not use other tools.";
    let mut answer = String::new();
    access
        .run_session(&cart, None, goal, crate::DEFAULT_LIMITS, None, |event| {
            if let AgentEvent::Text(text) = event {
                answer.push_str(&text);
            }
            Ok(())
        })
        .await?;
    assert_eq!(answer, "totalCents");
    let sent = server.received_requests().await.ok_or("requests")?;
    assert_eq!(sent.len(), recording.turns.len());
    for (req, turn) in sent.iter().zip(&recording.turns) {
        assert!(req.body == response_body(&turn.request)?);
    }
    Ok(())
}

#[test]
fn skill_loading_rechecks_the_header_links_and_ignore_rules() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    let dir = root.join(".agents/skills");
    skill(&dir, "sample", "first")?;
    let path = dir.join("sample/SKILL.md");
    let file = ievolve_tools::SkillFile::project(&root)
        .pop()
        .ok_or("undiscoverable")?;
    assert!(file.read().is_some());
    fs::write(root.join(".gitignore"), ".agents/\n")?;
    assert!(file.read().is_none());
    fs::write(root.join(".gitignore"), "")?;
    fs::write(
        &path,
        "---\nname: sample\ndescription: changed\n---\nsecond",
    )?;
    assert!(file.read().is_none());
    skill(&dir, "sample", "first")?;
    fs::hard_link(&path, temp.path().join("outside"))?;
    assert!(file.read().is_none());
    Ok(())
}
