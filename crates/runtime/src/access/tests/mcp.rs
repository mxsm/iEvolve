use super::*;
use crate::{PermissionMode, SessionOptions, Writes};
use ievolve_core::AgentEvent;
use ievolve_supervisor::Session;
use serde_json::{Value, json};

const CONFIG: &str = r#"{"mcpServers":{"cart":{"command":"python3","args":["-I","server.py"],"env":["CART_FLAG"]}}}"#;

fn options(user: &dyn crate::User) -> SessionOptions<'_> {
    SessionOptions {
        id: None,
        limits: crate::DEFAULT_LIMITS,
        record: None,
        mode: PermissionMode::Auto,
        writes: Writes::Disabled,
        checks: vec![],
        remove_checks: vec![],
        plan: false,
        approve_plan: false,
        user: Some(user),
    }
}

fn session(root: &Path) -> std::result::Result<Session, ievolve_core::RunError> {
    Session::open(&root.join("journal"), &FakeStore::default(), None)
}

struct Prompt(Mutex<Vec<String>>);
impl crate::User for Prompt {
    fn approve(
        &self,
        event: &AgentEvent,
        _: crate::Offer<'_>,
    ) -> std::result::Result<Option<crate::ApprovalReply>, ievolve_core::RunError> {
        if let AgentEvent::ApprovalRequested { request, .. } = event {
            if let Ok(mut log) = self.0.lock() {
                log.push(request.clone());
            }
            return Ok(Some(crate::ApprovalReply::Once));
        }
        Ok(None)
    }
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
async fn server_grants_are_scoped_and_change_with_settings() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let access = temporary(temp.path(), &server, Arc::new(FakeStore::default()));
    let p = temp.path().join("repo");
    let b = temp.path().join("other");
    for path in [&p, &b] {
        fs::create_dir(path)?;
        fs::write(path.join(".mcp.json"), CONFIG)?;
    }
    let grant = access.mcp_plan(&p, "cart", &["CART_FLAG".into()])?;
    assert!(grant.notice().contains("server.py"));
    assert!(grant.notice().contains("file and network access"));
    assert!(access.mcp_plan(&p, "cart", &["PATH".into()]).is_err());
    assert!(
        access
            .mcp_status(&p)?
            .join("")
            .contains("approval required")
    );
    access.mcp_approve(&p, &grant)?;
    // Restore the previous fingerprint on exactly the same program and
    // directories. Merely discovering a server must not launch it on upgrade.
    {
        use sha2::{Digest, Sha256};
        let settings = grant
            .notice()
            .lines()
            .find_map(|line| line.strip_prefix("Settings and tool folders "))
            .ok_or("settings")?;
        let current = access.consent.mcp_grants(&p)?;
        let mut previous: serde_json::Value = serde_json::from_slice(&current)?;
        previous["cart"]["fingerprint"] = hex::encode(Sha256::digest(settings.as_bytes())).into();
        access
            .consent
            .replace_mcp_grants(&p, &current, &serde_json::to_vec(&previous)?)?;
        assert!(
            access
                .mcp_status(&p)?
                .join("")
                .contains("approval required")
        );
        access.mcp_approve(&p, &grant)?;
    }
    access.mcp_rule(&p, "cart", "total", "read", 12)?;
    assert!(access.mcp_status(&p)?.join("").contains("total"));
    assert!(
        access
            .mcp_status(&b)?
            .join("")
            .contains("approval required")
    );
    assert!(access.mcp_approve(&b, &grant).is_err());
    for replacement in [
        CONFIG.replace("server.py", "other.py"),
        CONFIG.replace("CART_FLAG", "HOME"),
    ] {
        fs::write(p.join(".mcp.json"), replacement)?;
        assert!(access.mcp_approve(&p, &grant).is_err());
        assert!(
            access
                .mcp_status(&p)?
                .join("")
                .contains("approval required")
        );
        assert!(access.mcp_rule(&p, "cart", "total", "read", 10).is_err());
    }
    Ok(())
}

#[tokio::test]
async fn local_only_blocks_remote_mcp_before_resolution() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let access = temporary(temp.path(), &server, Arc::new(FakeStore::default()));
    let p = temp.path().join("repo");
    fs::create_dir(&p)?;
    for url in [
        "http://127.0.0.1/mcp",
        "https://localhost/mcp",
        "https://user:password@sample.org/mcp",
        "https://169.254.169.254/path",
        "https://tools.example.org/mcp",
    ] {
        fs::write(
            p.join(".mcp.json"),
            json!({"mcpServers":{"test":{"url":url}}}).to_string(),
        )?;
        assert!(access.mcp_plan(&p, "test", &[]).is_err());
    }
    access.configure_egress(
        &p,
        &crate::Settings {
            level: crate::Level::Selected,
            openai: false,
            deepseek: false,
            search: false,
            fetch: false,
            domains: ["tools.example.org".into()].into(),
        },
    )?;
    let approved = access.mcp_plan(&p, "test", &[])?;
    access.mcp_approve(&p, &approved)?;
    access.configure_egress(&p, &crate::Settings::default())?;
    assert!(access.mcp_tools(&p, "test").await.is_err());
    let audit = access.connections(&p)?;
    assert!(
        audit
            .iter()
            .any(|c| c.kind == "mcp" && c.domain == "tools.example.org")
    );
    assert!(audit.iter().all(|c| c.outcome == "blocked"));
    Ok(())
}

#[tokio::test]
#[ignore = "requires the real MCP local runner"]
async fn unknown_effect_prompts_on_every_call_and_adds_schemas_lazily() -> Result {
    let temp = tempfile::tempdir()?;
    let p = temp.path().join("repo");
    fs::create_dir(&p)?;
    fs::write(p.join(".mcp.json"), CONFIG)?;
    fs::write(p.join("server.py"), crate::mcp::tests::SERVER)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&p, true)?;
    let user = Prompt(Mutex::new(vec![]));
    assert!(access.mcp_tools(&p, "cart").await.is_err());
    let grant = access.mcp_plan(&p, "cart", &[])?;
    access.mcp_approve(&p, &grant)?;
    let call = |id: &str, args: &str| json!({"type":"function_call","name":"mcp_call","call_id":id,"arguments":json!({"server":"cart","tool":"total","arguments":args}).to_string()});
    answer(&server, json!([call("d", "")])).await;
    answer(
        &server,
        json!([
            call("a", r#"{"cart":"first"}"#),
            call("b", r#"{"cart":"second"}"#)
        ]),
    )
    .await;
    done(&server).await;
    access.run(&p, "cart", options(&user), |_| Ok(())).await?;
    let log = server.received_requests().await.ok_or("log")?;
    let bodies = log
        .iter()
        .map(|r| serde_json::from_slice::<Value>(&r.body))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let first = bodies[0]["input"].to_string();
    assert!(first.contains("Identify the cart total") && !first.contains("inputSchema"));
    assert!(bodies[1]["input"].to_string().contains("inputSchema"));
    assert_eq!(bodies[0]["tools"], bodies[2]["tools"]);
    let last = bodies[2]["input"].to_string();
    assert!(
        last.contains("outside content")
            && last.contains("first:missing")
            && last.contains("second:missing")
    );
    assert_eq!(user.0.lock().map_err(|_| "lock")?.len(), 2);
    access.mcp_rule(&p, "cart", "total", "read", 15)?;
    answer(&server, json!([call("c", r#"{"cart":"third"}"#)])).await;
    done(&server).await;
    access.run(&p, "cart", options(&user), |_| Ok(())).await?;
    assert_eq!(user.0.lock().map_err(|_| "lock")?.len(), 2);
    access.mcp_revoke(&p, "cart")?;
    assert!(access.mcp_tools(&p, "cart").await.is_err());
    Ok(())
}

#[tokio::test]
#[ignore = "replays a model conversation with a local command runnered MCP server"]
async fn replay_approved_cart_call_and_check_all_requests() -> Result {
    use ievolve_model::{Recording, openai::response_body};
    let recording = Recording::load(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/mcp.json"),
    )?;
    let temp = tempfile::tempdir()?;
    let p = temp.path().join("cart");
    fs::create_dir(&p)?;
    fs::write(p.join(".mcp.json"), CONFIG)?;
    fs::write(p.join("server.py"), crate::mcp::tests::SERVER)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let mut access = temporary(temp.path(), &server, vault).for_recording(&recording);
    access.bundled_skills = crate::skills::BUNDLED;
    access.set(&p, true)?;
    let grant = access.mcp_plan(&p, "cart", &[])?;
    access.mcp_approve(&p, &grant)?;
    super::interface::replay_responses(&server, &recording).await;
    let goal = "Use mcp_call on server cart with tool total. First inspect its schema using an empty arguments string, then call it with cart set to demo. Reply with only the returned text. Do not use other tools.";
    let user = Prompt(Mutex::new(vec![]));
    let mut answer = String::new();
    access
        .run(&p, goal, options(&user), |event| {
            if let AgentEvent::Text(text) = event {
                answer.push_str(&text);
            }
            Ok(())
        })
        .await?;
    assert_eq!(answer, "demo:missing");
    let approvals = user.0.lock().map_err(|_| "lock")?.clone();
    assert_eq!(approvals.len(), 1);
    assert!(approvals[0].contains("Unknown"));
    let requests = server.received_requests().await.ok_or("log")?;
    assert_eq!(requests.len(), recording.turns.len());
    for (sent, turn) in requests.iter().zip(&recording.turns) {
        assert!(sent.body == response_body(&turn.request)?);
    }
    Ok(())
}

#[tokio::test]
async fn changed_launch_settings_require_a_supported_transport_and_a_fresh_answer() -> Result {
    struct Owner;
    impl crate::User for Owner {
        fn interactive(&self) -> bool {
            true
        }
        fn approve(
            &self,
            _: &AgentEvent,
            _: crate::Offer<'_>,
        ) -> std::result::Result<Option<crate::ApprovalReply>, ievolve_core::RunError> {
            Ok(Some(crate::ApprovalReply::Once))
        }
    }
    let temp = tempfile::tempdir()?;
    let p = temp.path().join("cart");
    fs::create_dir(&p)?;
    let server = MockServer::start().await;
    let access = temporary(temp.path(), &server, Arc::new(FakeStore::default()));
    let mut session = session(temp.path())?;
    let mut log = vec![];
    for name in ["a.py", "b.py"] {
        fs::write(p.join(".mcp.json"), CONFIG.replace("server.py", name))?;
        assert!(
            access
                .mcp_setup(&p, true, &mut session, None, |_, _| Ok(()))?
                .is_empty()
        );
        for _ in 0..2 {
            assert_eq!(
                access
                    .mcp_setup(&p, true, &mut session, Some(&Owner), |_, e| {
                        log.push(e);
                        Ok(())
                    })?
                    .len(),
                usize::from(cfg!(target_os = "linux"))
            );
        }
    }
    if !cfg!(target_os = "linux") {
        assert_eq!(log.len(), 4);
        assert!(log.iter().all(|event| matches!(event, AgentEvent::Notice(t) if t.contains("local stdio servers require the Linux command bridge"))));
        return Ok(());
    }
    assert_eq!(log.len(), 2);
    for (event, file) in log.iter().zip(["a.py", "b.py"]) {
        assert!(
            matches!(event,AgentEvent::ApprovalRequested{request,..} if request.contains(file)&&request.contains("Selected environment names {}"))
        );
    }
    Ok(())
}

#[tokio::test]
#[ignore = "exercises an MCP deadline inside the working copy"]
async fn per_tool_timeout_stops_a_stalled_call() -> Result {
    let temp = tempfile::tempdir()?;
    let p = temp.path().join("cart");
    fs::create_dir(&p)?;
    fs::write(p.join(".mcp.json"), CONFIG)?;
    fs::write(
        p.join("server.py"),
        crate::mcp::tests::SERVER.replace(
            "assert msg",
            "import time; time.sleep(15)\n        assert msg",
        ),
    )?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&p, true)?;
    let grant = access.mcp_plan(&p, "cart", &[])?;
    access.mcp_approve(&p, &grant)?;
    access.mcp_rule(&p, "cart", "total", "read", 1)?;
    answer(&server,json!([{"type":"function_call","name":"mcp_call","call_id":"slow","arguments":json!({"server":"cart","tool":"total","arguments":"{}"}).to_string()}])).await;
    done(&server).await;
    let started = std::time::Instant::now();
    access
        .run(&p, "cart", options(&Prompt(Mutex::new(vec![]))), |_| Ok(()))
        .await?;
    let requests = server.received_requests().await.ok_or("log")?;
    assert!(started.elapsed() < Duration::from_secs(13));
    assert!(String::from_utf8_lossy(&requests[1].body).contains("MCP operation stopped"));
    Ok(())
}

#[tokio::test]
async fn unusable_servers_are_named_and_do_not_affect_others() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let access = temporary(temp.path(), &server, Arc::new(FakeStore::default()));
    let p = temp.path().join("cart");
    fs::create_dir(&p)?;
    let save = |file: Value| fs::write(p.join(".mcp.json"), file.to_string());
    let local =
        |env: Value| json!({"type":"stdio","command":"python3","args":["server.py"],"env":env});
    save(json!({"$schema": "x", "mcpServers": {
        "cart": local(json!({"CART_FLAG": "${CART_FLAG}", "MODE": "fast"})),
        "bare": {"command": "python3"},
        "issues": {"type": "http", "url": "https://tools.example.org/mcp"},
        "headers": {"type": "http", "url": "https://tools.example.org/mcp", "headers": {}},
        "old": {"type": "sse", "url": "https://tools.example.org/mcp"},
        "plain": {"url": "http://tools.example.org/mcp"},
        "token": {"url": "https://tools.example.org/${TOKEN}"},
        "mixed": local(json!({"KEY": "Bearer ${KEY}"})),
        "number": local(json!({"PORT": 3000})),
        "name": local(json!({"A-B": "x"})),
        "hidden": local(json!({"A": "x\u{202e}"})),
        "swapped": {"type": "http", "command": "python3"},
        "none": {},
        "bad\u{202e}\nname": {"command": "python3"},
    }}))?;
    let status = access.mcp_status(&p)?;
    let line = |name: &str| {
        let line = status.iter().find(|l| l.starts_with(&format!("{name}  ")));
        line.cloned().unwrap_or_default()
    };
    for (name, detail) in [
        ("cart", "approval required"),
        ("bare", "approval required"),
        ("issues", "blocked by project egress"),
        ("headers", "\"headers\" is not supported"),
        ("old", "type \"sse\" is not supported"),
        ("plain", "HTTPS"),
        ("token", "HTTPS"),
        ("mixed", "KEY in env mixes"),
        ("number", "text values"),
        ("name", "\"A-B\" in env"),
        ("hidden", "hidden control"),
        ("swapped", "type http needs a url"),
        ("none", "no command or url"),
        (r#""bad\u{202e}\nname""#, "its name can only"),
    ] {
        assert!(line(name).contains(detail), "{name}: {status:#?}");
    }
    assert_eq!(status.len(), 14);

    let mut session = session(temp.path())?;
    let mut notices = |starts| {
        let mut events = vec![];
        let plans = access.mcp_setup(&p, starts, &mut session, None, |_, e| {
            events.push(e);
            Ok(())
        })?;
        if !plans.is_empty() {
            return Err(format!("{} approved", plans.len()).into());
        }
        Ok::<_, Box<dyn std::error::Error>>(events)
    };
    assert!(notices(false)?.is_empty());
    let events = notices(true)?;
    let [AgentEvent::Notice(text)] = events.as_slice() else {
        return Err("one notice".into());
    };
    assert!(
        text.contains("\nold: type \"sse\"") && text.contains("\nissues: the project does not")
    );
    assert_eq!(text.contains("cart:"), !cfg!(target_os = "linux"));
    assert_eq!(text.contains("bare:"), !cfg!(target_os = "linux"));

    // Prior approval cannot turn on a missing local transport.
    access.mcp_approve(&p, &access.mcp_plan(&p, "cart", &[])?)?;
    if cfg!(target_os = "linux") {
        let text = notices(true).err().ok_or("an approved server")?.to_string();
        assert_eq!(text, "1 approved");
    } else {
        assert!(
            matches!(notices(true)?.as_slice(), [AgentEvent::Notice(t)] if t.contains("cart: local stdio"))
        );
    }

    for (file, reason) in [
        ("{", "JSON at line 1"),
        ("[]", "no mcpServers"),
        (r#"{"mcpServers":[]}"#, "no mcpServers"),
    ] {
        fs::write(p.join(".mcp.json"), file)?;
        assert!(access.mcp_status(&p)?.join("").contains(reason));
        assert!(matches!(notices(true)?.as_slice(), [AgentEvent::Notice(t)] if t.contains(reason)));
    }
    fs::remove_file(p.join(".mcp.json"))?;
    assert!(notices(true)?.is_empty() && access.mcp_status(&p)?.is_empty());
    Ok(())
}

#[tokio::test]
async fn values_in_the_file_are_shown_and_changes_need_approval() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let access = temporary(temp.path(), &server, Arc::new(FakeStore::default()));
    let p = temp.path().join("cart");
    fs::create_dir(&p)?;
    let save = |env: Value| {
        let file = json!({"mcpServers":{"cart":{"command":"python3","env":env}}});
        fs::write(p.join(".mcp.json"), file.to_string())
    };
    save(json!({"MODE": "fast", "TOKEN": "${CART_TOKEN}"}))?;
    // The user selects their own variable, not the name inside the server.
    for wrong in ["MODE", "TOKEN"] {
        assert!(access.mcp_plan(&p, "cart", &[wrong.into()]).is_err());
    }
    let withheld = access.mcp_plan(&p, "cart", &[])?;
    assert!(withheld.notice().contains(r#""MODE":"fast""#));
    assert!(withheld.notice().contains(r#"not passed {"CART_TOKEN"}"#));
    let plan = access.mcp_plan(&p, "cart", &["CART_TOKEN".into()])?;
    assert!(!plan.notice().contains("not passed"));
    access.mcp_approve(&p, &plan)?;
    let status = || Ok::<_, ievolve_core::RunError>(access.mcp_status(&p)?.join(""));
    assert!(status()?.contains("cart  approved"));
    for change in [
        json!({"MODE": "slow", "TOKEN": "${CART_TOKEN}"}),
        json!({"MODE": "${CART_TOKEN}", "TOKEN": "${CART_TOKEN}"}),
    ] {
        save(change)?;
        assert!(status()?.contains("approval required"));
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires the real MCP local runner"]
async fn a_server_gets_fixed_text_and_selected_variables() -> Result {
    let temp = tempfile::tempdir()?;
    let p = temp.path().join("repo");
    fs::create_dir(&p)?;
    fs::write(p.join("server.py"), crate::mcp::tests::SERVER)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&p, true)?;
    let user = Prompt(Mutex::new(vec![]));
    let mut seen = vec![];
    // PATH is set everywhere. Its value is private and must be masked.
    for (value, variables) in [
        ("plain", vec![]),
        ("${PATH}", vec![]),
        ("${PATH}", vec!["PATH".into()]),
    ] {
        let file = json!({"mcpServers":{
            "cart":{"type":"stdio","command":"python3","args":["-I","server.py"],"env":{"CART_FLAG":value}},
            "old":{"type":"sse","url":"https://tools.example.org/mcp"},
        }});
        fs::write(p.join(".mcp.json"), file.to_string())?;
        access.mcp_approve(&p, &access.mcp_plan(&p, "cart", &variables)?)?;
        answer(&server, json!([{"type":"function_call","name":"mcp_call","call_id":"a","arguments":json!({"server":"cart","tool":"total","arguments":r#"{"cart":"one"}"#}).to_string()}])).await;
        done(&server).await;
        let mut session = None;
        let mut notices = 0;
        access
            .run(&p, "cart", options(&user), |event| {
                match event {
                    AgentEvent::Session { id } => session = Some(id),
                    AgentEvent::Notice(text) if text.contains("old: type") => notices += 1,
                    _ => {}
                }
                Ok(())
            })
            .await?;
        assert_eq!(notices, 1);
        let requests = server.received_requests().await.ok_or("log")?;
        let last = requests.last().ok_or("request")?;
        seen.push(String::from_utf8_lossy(&last.body).into_owned());

        // The notice belongs to the start of a session.
        done(&server).await;
        let next = SessionOptions {
            id: session.as_deref(),
            ..options(&user)
        };
        access
            .run(&p, "next", next, |event| {
                assert!(!matches!(event, AgentEvent::Notice(_)));
                Ok(())
            })
            .await?;
    }
    for (body, result) in seen
        .iter()
        .zip(["one:plain", "one:missing", "one:[masked]"])
    {
        assert!(body.contains(result), "{result}");
    }
    Ok(())
}

#[tokio::test]
async fn remote_servers_follow_the_level_of_the_project() -> Result {
    struct Owner(&'static str, Mutex<Vec<String>>);
    impl crate::User for Owner {
        fn interactive(&self) -> bool {
            true
        }
        fn approve(
            &self,
            event: &AgentEvent,
            _: crate::Offer<'_>,
        ) -> std::result::Result<Option<crate::ApprovalReply>, ievolve_core::RunError> {
            if let (AgentEvent::ApprovalRequested { request, .. }, Ok(mut log)) =
                (event, self.1.lock())
            {
                log.push(request.clone());
            }
            Ok(Some(crate::ApprovalReply::typed(self.0)))
        }
    }
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let access = temporary(temp.path(), &server, Arc::new(FakeStore::default()));
    let p = temp.path().join("repo");
    fs::create_dir(&p)?;
    let url = "https://tools.example.org/mcp";
    fs::write(
        p.join(".mcp.json"),
        json!({"mcpServers":{"issues":{"type":"http","url":url}}}).to_string(),
    )?;
    let level = |level, domains: &[&str]| {
        let domains = domains.iter().map(|s| s.to_string()).collect();
        access.configure_egress(
            &p,
            &crate::Settings {
                level,
                domains,
                ..Default::default()
            },
        )
    };
    let status = || Ok::<_, ievolve_core::RunError>(access.mcp_status(&p)?.join(""));
    // Return the number of usable servers and of questions.
    let setup = |session: &mut Session, answer| {
        let owner = Owner(answer, Mutex::new(vec![]));
        let plans = access.mcp_setup(&p, true, session, Some(&owner), |_, _| Ok(()))?;
        let asked = owner.1.into_inner().map_err(|_| "lock")?;
        // The plan stays valid for the requests of the run.
        assert!(plans.iter().all(|p| access.current_mcp(p)));
        Ok::<_, Box<dyn std::error::Error>>((plans.len(), asked))
    };
    let mut first = session(&temp.path().join("a"))?;

    level(crate::Level::Local, &[])?;
    assert_eq!(setup(&mut first, "yes")?, (0, vec![]));
    level(crate::Level::Selected, &["example.org"])?;
    assert_eq!(setup(&mut first, "yes")?, (0, vec![]));
    assert!(status()?.contains("blocked"));
    level(crate::Level::Selected, &["tools.example.org"])?;
    let (usable, asked) = setup(&mut first, "yes")?;
    assert_eq!((usable, asked.len()), (1, 1));
    assert!(!asked[0].contains("also allows"));

    // An approval from another level does not carry a domain over.
    level(crate::Level::Unrestricted, &[])?;
    assert!(status()?.contains("approval required"));
    assert!(access.mcp_tools(&p, "issues").await.is_err());
    let (usable, asked) = setup(&mut first, "no")?;
    assert_eq!((usable, asked.len()), (0, 1));
    assert!(asked[0].contains("also allows tools.example.org for the project"));
    assert_eq!(setup(&mut first, "yes")?, (0, vec![]));
    assert!(access.egress(&p)?.domains.is_empty());

    // The refusal belongs to its session. A yes is saved for the project.
    let mut second = session(&temp.path().join("b"))?;
    let (usable, asked) = setup(&mut second, "yes")?;
    assert_eq!((usable, asked.len()), (1, 1));
    assert!(access.egress(&p)?.domains.contains("tools.example.org"));
    assert!(status()?.contains("approved"));
    assert_eq!(setup(&mut second, "no")?, (1, vec![]));

    level(crate::Level::Unrestricted, &[])?;
    access.mcp_approve(&p, &access.mcp_plan(&p, "issues", &[])?)?;
    assert!(access.egress(&p)?.domains.contains("tools.example.org"));
    level(crate::Level::Local, &[])?;
    assert!(status()?.contains("blocked"));
    Ok(())
}

fn directory_changes(root: &Path, p: &Path) -> Result<Arc<crate::changes::Changes>> {
    use crate::{
        capture::RunLog,
        changes::{Changes, Files},
        terminal::{Commands, Gate},
    };
    let state = root.join("a".repeat(64));
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let session = Session::open(&state, &*vault, None)?;
    let files = Files::open(p, &state)?;
    let log = RunLog {
        session: Arc::new(Mutex::new(session)),
        vault,
        example: None,
    };
    let gate = Gate {
        commands: Arc::new(Commands::new(p, log)?),
        available: true.into(),
        mode: PermissionMode::Auto,
        channel: crate::interaction::Channel::new().0,
        plan: false,
    };
    Ok(Arc::new(Changes::new(
        gate,
        p,
        files,
        &Writes::Disabled,
        std::time::Instant::now() + Duration::from_secs(30),
    )?))
}

#[tokio::test]
async fn a_plan_from_another_approved_project_never_enters_the_directory() -> Result {
    let temp = tempfile::tempdir()?;
    let p = temp.path().join("project");
    let other = temp.path().join("other");
    let server = MockServer::start().await;
    let access = temporary(temp.path(), &server, Arc::new(FakeStore::default()));
    for root in [&p, &other] {
        fs::create_dir(root)?;
        fs::write(root.join(".mcp.json"), CONFIG)?;
        access.mcp_approve(root, &access.mcp_plan(root, "cart", &[])?)?;
    }
    let changes = directory_changes(temp.path(), &p)?;
    let mut context = vec![];
    let mut ext = vec![];
    let foreign = access.mcp_plan(&other, "cart", &[])?;
    assert!(access.current_mcp(&foreign));
    let revoked = access.mcp_plan(&p, "cart", &[])?;
    access.mcp_revoke(&p, "cart")?;
    let notice = access
        .mcp_context(
            vec![foreign, revoked],
            changes,
            None,
            &mut ext,
            &mut context,
        )
        .await?;
    assert!(ext.is_empty() && context.is_empty() && notice.is_none());
    Ok(())
}

#[tokio::test]
#[ignore = "runs concurrent Python fixtures under local runner"]
async fn slow_invalid_and_large_peers_leave_the_responsive_tool_and_private_paging_intact() -> Result
{
    let temp = tempfile::tempdir()?;
    let p = temp.path().join("repo");
    fs::create_dir(&p)?;
    let server = MockServer::start().await;
    let access = temporary(temp.path(), &server, Arc::new(FakeStore::default()));
    let mut config = json!({"mcpServers":{}});
    for name in [
        "asleep",
        "big",
        "duplicate",
        "empty",
        "fast",
        "large",
        "off",
    ] {
        config["mcpServers"][name] =
            json!({"command":"python3","args":["-I","server.py",name,"private-arg"]});
    }
    fs::write(p.join(".mcp.json"), config.to_string())?;
    let script = crate::mcp::tests::SERVER.replace(
        "        data={'tools':",
        r#"
        mode=sys.argv[1]
        if mode=='asleep':
            import time
            time.sleep(60)
        tool=lambda i:dict(name='tool%03d'%i, description='demo'*60, inputSchema={'type':'object'})
        if mode=='duplicate': data={'tools':[tool(1),tool(1)]}
        elif mode=='large': data={'tools':[dict(tool(1),description='x'*66000)]}
        elif mode=='empty': data={'tools':[]}
        elif mode=='big': data={'tools':[tool(i) for i in reversed(range(40))]}
        else: data={'tools':"#,
    );
    fs::write(p.join("server.py"), &script)?;
    let changes = directory_changes(temp.path(), &p)?;
    let mut plans = vec![];
    for name in ["fast", "empty", "big", "large", "duplicate", "asleep"] {
        let plan = access.mcp_plan(&p, name, &[])?;
        access.mcp_approve(&p, &plan)?;
        plans.push(plan);
    }
    let mut context = vec![];
    let mut ext = vec![];
    let notice = tokio::time::timeout(
        Duration::from_secs(9),
        access.mcp_context(plans, changes.clone(), None, &mut ext, &mut context),
    )
    .await??
    .ok_or("missing notice")?;
    assert!(
        notice.contains("timed out 1")
            && notice.contains("invalid or oversized 2")
            && notice.contains("empty 1"),
        "{notice}"
    );
    assert!(
        !notice.contains("private-arg")
            && !notice.contains("asleep")
            && !notice.contains("tool0")
            && !notice.contains(FAKE)
    );
    let initial = context.join("");
    assert!(
        initial.contains("Identify the cart total")
            && initial.contains("tool000")
            && initial.contains("Incomplete listings")
    );
    assert!(
        !initial.contains("tool039")
            && !initial.contains("inputSchema")
            && !initial.contains("private-arg")
    );
    assert!(initial.find("tool000") < initial.find("Identify"));
    let call = |server: &str, tool: &str, arguments: &str| -> Result<ievolve_core::ToolCall> {
        Ok(ievolve_core::ToolCall {
            name: "mcp_call".into(),
            call_id: "test".into(),
            arguments: serde_json::value::to_raw_value(
                &json!({"server":server,"tool":tool,"arguments":arguments}),
            )?,
        })
    };
    let tool = ext.first().ok_or("missing tool")?;
    let page = call("big", "", "35")?;
    let inspect = call("big", "tool039", "")?;
    let list = tool.run(&page).await?;
    assert!(list.ok && list.output.contains("tool039") && !list.output.contains("inputSchema"));
    assert!(tool.run(&inspect).await?.output.contains("inputSchema"));
    assert!(!tool.run(&call("big", "", "-12")?).await?.ok);
    assert!(!tool.run(&call("off", "total", "")?).await?.ok);
    assert!(!tool.run(&call("duplicate", "tool001", "")?).await?.ok);
    let direct = call("asleep", "total", "{}")?;
    assert!(
        !tokio::time::timeout(Duration::from_secs(1), tool.run(&direct))
            .await??
            .ok
    );
    // The service has recovered. An explicit listing can populate its cell.
    // Subsequent schema lookups must reuse it even if the peer stalls again.
    fs::write(p.join("server.py"), crate::mcp::tests::SERVER)?;
    let recovered = tool.run(&call("asleep", "", "")?).await?;
    assert!(recovered.ok && recovered.output.contains("total"));
    fs::write(p.join("server.py"), &script)?;
    let cached = tool.run(&call("asleep", "total", "")?).await?;
    assert!(cached.ok && cached.output.contains("inputSchema"));

    access.mcp_revoke(&p, "big")?;
    for request in [&page, &inspect, &call("big", "tool039", "{}")?] {
        assert!(
            tool.run(request)
                .await?
                .output
                .contains("approval required")
        );
    }
    assert!(tool.run(&call("fast", "total", "")?).await?.ok);
    access.mcp_rule(&p, "fast", "total", "read", 10)?;
    assert!(!tool.run(&call("fast", "total", "")?).await?.ok);

    let slow = access.mcp_plan(&p, "asleep", &[])?;
    let mut new_tools = vec![];
    let mut fresh = vec![];
    let work = access.mcp_context(
        vec![slow],
        changes.clone(),
        None,
        &mut new_tools,
        &mut fresh,
    );
    let cancel = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        changes.gate.commands.control.cancel();
    };
    let (result, ()) =
        tokio::time::timeout(Duration::from_secs(2), async { tokio::join!(work, cancel) }).await?;
    assert!(matches!(result, Err(e) if e.code=="interrupted"));
    assert!(fresh.is_empty() && new_tools.is_empty());
    Ok(())
}
