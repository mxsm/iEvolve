use super::*;
use std::{fs, time::Duration};
type Test = Result<(), Box<dyn std::error::Error>>;
#[derive(Default)]
struct Console {
    allow: bool,
    cancel: bool,
    requests: Vec<Value>,
}
impl Controller for Console {
    fn approve(&mut self, v: &Value) -> bool {
        self.requests.push(v.clone());
        self.allow
    }
    fn progress(&mut self, _: &Value) {}
    fn cancelled(&self) -> bool {
        self.cancel
    }
}
fn draft(text: &str) -> Draft {
    Draft {
        topic: "test".into(),
        scope: "project".into(),
        text: text.into(),
        cues: vec![],
    }
}

#[cfg(feature = "learning")]
#[test]
fn withheld_file_citation_never_commits_before_the_after_hook() -> Test {
    let tmp = tempfile::tempdir()?;
    let access = super::super::tests::isolated(tmp.path())?;
    let root = tmp.path().join("sample");
    fs::create_dir(&root)?;
    fs::create_dir_all(tmp.path().join("state"))?;
    let settings = json!({"sandbox":true,"hooks":[{
        "name":"withhold","at":"after_tool","tool":"record_evidence","path":"clients.txt",
        "command":"true","timeout_seconds":1,"on_error":"block"
    }]});
    fs::write(tmp.path().join("state/hooks.json"), settings.to_string())?;
    let files = vec![("clients.txt".into(), "supports v1".into())];
    let evidence = Citations::default();
    evidence.require("client", "versions");
    let tools = Tools::new(
        &access,
        &root,
        &files,
        None,
        Instant::now() + Duration::from_secs(20),
    )
    .with_evidence(evidence.clone());
    // An expired hook budget stops only the matching hook, before any process starts.
    let mut hooks = super::super::hooks::Hooks::new(
        access.personal_hooks(&root, &"".into())?,
        "".into(),
        vec![],
        Instant::now(),
        files.clone(),
    );
    let mut owner = Console::default();
    let citation = json!({"pack":"client","key":"versions","source":"file","reference":"clients.txt","quote":"v1","reason":""});
    assert!(
        tools
            .task
            .record(&citation, &mut owner, Some(&mut hooks))
            .is_none()
    );
    assert_eq!(evidence.result("client", "versions"), None);
    assert!(tools.task.record(&citation, &mut owner, None).is_some());
    assert_eq!(
        evidence.result("client", "versions"),
        Some(("file", "confirmed"))
    );
    Ok(())
}

#[cfg(feature = "learning")]
#[test]
fn record_evidence_is_task_local_and_only_observes_released_text() -> Test {
    let tmp = tempfile::tempdir()?;
    let access = super::super::tests::isolated(tmp.path())?;
    let root = tmp.path().join("sample");
    fs::create_dir(&root)?;
    let domain = "api.openai.com";
    access.set(&root, true).map_err(|_| "consent")?;
    let mut settings = access.consent.settings(&root)?;
    settings.domains.insert(domain.into());
    access.consent.configure(&root, &settings)?;
    let files = vec![("a".into(), "released text".into())];
    let make = || {
        Tools::new(
            &access,
            &root,
            &files,
            Some(domain),
            Instant::now() + Duration::from_secs(20),
        )
    };
    let mut owner = Console::default();
    let evidence = Citations::default();
    evidence.require("client", "versions");
    evidence.require("client", "pending");
    let mut tools = make().with_evidence(evidence.clone());
    let initialize = |tools: &mut Tools, owner: &mut Console| -> io::Result<()> {
        tools.reply(
            br#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#,
            owner,
            None,
        )?;
        tools.reply(
            br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            owner,
            None,
        )?;
        Ok(())
    };
    let call = |tools: &mut Tools,
                owner: &mut Console,
                id: u64,
                name: &str,
                args: &Value|
     -> io::Result<Value> {
        let request = json!({"jsonrpc":"2.0","method":"tools/call","id":id,"params":{"name":name,"arguments":args}});
        let bytes = tools.reply(&serde_json::to_vec(&request)?, owner, None)?;
        Ok(serde_json::from_slice(&bytes)?)
    };
    let citation = json!({"pack":"client","key":"versions","source":"tool","reference":"3","quote":"released text","reason":""});
    let mut plain = make();
    initialize(&mut plain, &mut owner)?;
    assert!(!plain.has_evidence());
    assert_eq!(
        call(&mut plain, &mut owner, 2, "record_evidence", &citation)?["error"]["code"],
        -32602
    );
    assert!(tools.has_evidence());
    initialize(&mut tools, &mut owner)?;
    for (id, allow) in [(2, false), (3, true)] {
        owner.allow = allow;
        let result = call(
            &mut tools,
            &mut owner,
            id,
            "request_approval",
            &json!({"path":"a"}),
        )?;
        assert_eq!(result["result"]["isError"], !allow);
        if allow {
            let text = result["result"]["content"][0]["text"]
                .as_str()
                .ok_or("text")?;
            let body: Value = serde_json::from_str(text)?;
            assert_eq!(body["reference"], "3");
        }
    }
    let mut denied = citation.clone();
    denied["reference"] = "2".into();
    assert_eq!(
        call(&mut tools, &mut owner, 4, "record_evidence", &denied)?["result"]["isError"],
        true
    );
    assert_eq!(
        evidence.result("client", "versions"),
        Some(("tool", "rejected"))
    );
    assert_eq!(
        call(&mut tools, &mut owner, 5, "record_evidence", &citation)?["result"]["isError"],
        false
    );
    assert_eq!(
        evidence.result("client", "versions"),
        Some(("tool", "confirmed"))
    );
    assert_eq!(
        call(&mut tools, &mut owner, 5, "record_evidence", &citation)?["error"]["code"],
        -32600
    );
    let pending = json!({"pack":"client","key":"pending","source":"unavailable","reference":"","quote":"","reason":"private reason"});
    owner.cancel = true;
    assert_eq!(
        call(&mut tools, &mut owner, 6, "record_evidence", &pending)?["result"]["isError"],
        true
    );
    owner.cancel = false;
    access.set(&root, false).map_err(|_| "revoke")?;
    assert_eq!(
        call(&mut tools, &mut owner, 7, "record_evidence", &pending)?["result"]["isError"],
        true
    );
    assert_eq!(evidence.result("client", "pending"), None);
    assert_eq!(owner.requests.len(), 2);
    assert!(!serde_json::to_string(&tools.log)?.contains("private reason"));
    assert!(!serde_json::to_string(&tools.log)?.contains("released text"));
    assert!(!serde_json::to_string(&plain.log)?.contains("released text"));
    Ok(())
}

#[test]
fn search_is_bound_to_the_project_audience_and_current_consent() -> Test {
    let tmp = tempfile::tempdir()?;
    let access = super::super::tests::isolated(tmp.path())?;
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    for (root, word) in [(&a, "alpha"), (&b, "beta")] {
        fs::create_dir(root)?;
        access.set(root, true).map_err(|_| "consent")?;
        let mut settings = access.consent.settings(root)?;
        settings.domains.insert("api.openai.com".into());
        access.consent.configure(root, &settings)?;
        let store = access.project_store(root).map_err(|_| "store")?;
        store.remember(draft(&format!("Margarita {word}")), &"".into())?;
        let local = store.remember(draft("Confidentialfile Margarita"), &"".into())?;
        store.memory_local(local)?;
    }
    let files = vec![];
    let mut owner = Console {
        allow: true,
        ..Default::default()
    };
    let mut tools = Tools::new(
        &access,
        &a,
        &files,
        Some("api.openai.com"),
        Instant::now() + Duration::from_secs(20),
    );
    let query = || Call::SearchMemory {
        query: "Margarita".into(),
    };
    let r = tools.task.call(query(), &mut owner).ok_or("search")?;
    assert_eq!(r["entries"].as_array().ok_or("entries")?.len(), 1);
    let item = &r["entries"][0];
    assert!(item["id"].is_i64() && item["source"] == "user" && item["created"].is_i64());
    assert!(item["text"].as_str().is_some_and(|s| s.contains("alpha")));
    assert!(
        r["notice"]
            .as_str()
            .is_some_and(|s| s.contains("reference"))
    );
    assert!(!r.to_string().contains("Confidentialfile"));
    assert!(!r.to_string().contains("beta"));
    assert!(tools.current());
    let mut local = Tools::new(
        &access,
        &a,
        &files,
        None,
        Instant::now() + Duration::from_secs(20),
    );
    assert!(
        local
            .task
            .call(query(), &mut owner)
            .ok_or("local")?
            .to_string()
            .contains("Confidentialfile")
    );
    access
        .project_store(&a)
        .map_err(|_| "store")?
        .memory_local(item["id"].as_i64().ok_or("id")?)?;
    assert!(!tools.current());
    access.set(&a, false).map_err(|_| "revoke")?;
    assert!(tools.task.call(query(), &mut owner).is_none());
    Ok(())
}

#[test]
fn only_a_person_can_confirm_a_stored_outside_observation() -> Test {
    let tmp = tempfile::tempdir()?;
    let access = super::super::tests::isolated(tmp.path())?;
    let root = tmp.path().join("sample");
    fs::create_dir(&root)?;
    let files = vec![];
    let mut user = Console::default();
    let mut tools = Tools::new(
        &access,
        &root,
        &files,
        None,
        Instant::now() + Duration::from_secs(20),
    );
    let submit = || Call::SubmitEvidence {
        text: "Cargo builds require cargo test".into(),
    };
    assert!(tools.task.call(submit(), &mut user).is_none());
    access.set_collection(&root, true).map_err(|_| "consent")?;
    let result = tools.task.call(submit(), &mut user).ok_or("submit")?;
    let id = result["candidate"].as_i64().ok_or("candidate")?;
    drop(tools);
    let store = access.project_store(&root).map_err(|_| "store")?;
    let records = store.evidence(None)?;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].source, "outside");
    let entries = store.entries()?;
    assert_eq!(entries[0].source, "outside");
    assert_eq!(entries[0].status, "candidate");
    assert_eq!(entries[0].evidence, [records[0].id]);
    assert!(store.read_memory(id, Audience::Local)?.is_none());
    store.confirm_memory(id)?;
    assert!(store.read_memory(id, Audience::Local)?.is_some());
    Ok(())
}

#[test]
fn approvals_are_one_use_and_expire_with_the_task() -> Test {
    let tmp = tempfile::tempdir()?;
    let access = super::super::tests::isolated(tmp.path())?;
    let files = vec![("a".into(), "one".into()), ("b".into(), "two".into())];
    let mut tools = Tools::new(
        &access,
        tmp.path(),
        &files,
        None,
        Instant::now() + Duration::from_secs(10),
    );
    let mut owner = Console {
        allow: true,
        ..Default::default()
    };
    let read = |path: &str| Call::RequestApproval { path: path.into() };
    assert!(tools.task.call(read("../a"), &mut owner).is_none());
    let data = tools.task.call(read("a"), &mut owner).ok_or("a")?;
    assert_eq!(data["text"], "one");
    assert_eq!(owner.requests.len(), 1);
    assert_eq!(owner.requests[0]["text"], "one");
    owner.allow = false;
    assert!(tools.task.call(read("b"), &mut owner).is_none());
    assert!(tools.task.call(read("a"), &mut owner).is_none());
    owner.allow = true;
    owner.cancel = true;
    assert!(tools.task.call(read("a"), &mut owner).is_none());
    owner.cancel = false;
    tools.task.deadline = Instant::now();
    assert!(tools.task.call(read("a"), &mut owner).is_none());
    assert_eq!(owner.requests.len(), 3);
    Ok(())
}

#[cfg(feature = "live")]
#[test]
#[ignore = "requires an isolated Codex program"]
fn private_codex_server_lists_the_three_task_tools_before_inference() -> Test {
    use std::time::Duration;
    struct Client<'a> {
        tools: Tools<'a>,
        user: Console,
        request: Option<Value>,
    }
    impl Controller for Client<'_> {
        fn cancelled(&self) -> bool {
            self.request.is_some()
        }
        fn approve(&mut self, _: &Value) -> bool {
            false
        }
        fn progress(&mut self, _: &Value) {}
        fn mcp(&mut self, line: &[u8]) -> io::Result<Vec<u8>> {
            self.tools.reply(line, &mut self.user, None)
        }
        fn model(&mut self, data: &[u8]) -> (u16, Vec<u8>) {
            self.request = serde_json::from_slice(data).ok();
            (403, vec![])
        }
    }
    let dir = tempfile::tempdir()?;
    let access = super::super::tests::isolated(dir.path())?;
    let files = vec![("client.ini".into(), "sample".into())];
    let mut client = Client {
        tools: Tools::new(
            &access,
            dir.path(),
            &files,
            None,
            Instant::now() + Duration::from_secs(45),
        ),
        user: Console::default(),
        request: None,
    };
    let agent = crate::agents::codex::launch(
        files.clone(),
        &std::env::var("IEVOLVE_TEST_CODEX")?,
        Duration::from_secs(45),
        true,
    )?;
    let _ = crate::agents::codex::drive(agent, "Search memory", &files, &mut client)?;
    assert!(
        client
            .tools
            .log
            .iter()
            .any(|row| row["mcp"]["request"]["method"] == "tools/list")
    );
    let request = client.request.ok_or("model request")?;
    let definitions = request["tools"].as_array().ok_or("tools")?;
    let namespace = definitions
        .iter()
        .find(|t| t["type"] == "namespace")
        .ok_or("namespace")?;
    assert_eq!(namespace["name"], "mcp__ievolve");
    assert_eq!(namespace["tools"].as_array().ok_or("functions")?.len(), 3);
    assert!(
        namespace["tools"]
            .as_array()
            .ok_or("list")?
            .iter()
            .all(|t| t["type"] == "function")
    );
    let key = "test-only".into();
    let route = crate::agents::Model::Codex {
        key: &key,
        task_mcp: true,
        record_evidence: false,
    };
    let mut target = None;
    route.send(
        &serde_json::to_vec(&request)?,
        Duration::ZERO,
        |h| {
            target = Some(h);
            false
        },
        || false,
    );
    assert_eq!(target, Some("api.openai.com"));
    Ok(())
}

#[test]
fn replay_both_live_mcp_exchanges_against_separate_stores() -> Test {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../../tests/fixtures/acp/task-mcp.json"
    ))?;
    let tmp = tempfile::tempdir()?;
    let access = super::super::tests::isolated(tmp.path())?;
    for (name, domain) in [("dsh", "api.deepseek.com"), ("codex", "api.openai.com")] {
        let root = tmp.path().join(name);
        fs::create_dir(&root)?;
        access.set(&root, true).map_err(|_| "consent")?;
        let mut settings = access.consent.settings(&root)?;
        settings.domains.insert(domain.into());
        access.consent.configure(&root, &settings)?;
        let store = access.project_store(&root).map_err(|_| "store")?;
        store.set_collection(true)?;
        let make = |text: &str| Draft {
            topic: "General".into(),
            ..draft(text)
        };
        store.remember(
            make("Deliverynotes preserves the timeout value in the project."),
            &"".into(),
        )?;
        let local = store.remember(
            make("Privateexample records Deliverynotes in a confidential log."),
            &"".into(),
        )?;
        store.memory_local(local)?;
        drop(store);
        let files = vec![(
            "client.ini".into(),
            "# Delivery settings\n[client]\nretries = 2\ntimeout = 10\n".into(),
        )];
        let mut owner = Console {
            allow: true,
            ..Default::default()
        };
        let mut tools = Tools::new(
            &access,
            &root,
            &files,
            Some(domain),
            Instant::now() + Duration::from_secs(30),
        );
        for frame in fixture[name].as_array().ok_or("recording")? {
            let raw = tools.reply(&serde_json::to_vec(&frame["request"])?, &mut owner, None)?;
            let mut reply = if raw.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(&raw)?
            };
            if frame["request"]["params"]["name"] == "search_memory" {
                let mut body: Value = serde_json::from_str(
                    reply["result"]["content"][0]["text"]
                        .as_str()
                        .ok_or("body")?,
                )?;
                let entry = &mut body["entries"][0];
                assert!(entry["created"].as_i64().is_some_and(|v| v > 0));
                assert!(
                    entry["known"]
                        .as_str()
                        .is_some_and(|s| s.starts_with("confirmed by the user on "))
                );
                entry["created"] = 100.into();
                entry["known"] = "confirmed by the user on 1970-01-01".into();
                reply["result"]["content"][0]["text"] = body.to_string().into();
            }
            assert_eq!(reply, frame["response"]);
        }
        assert_eq!(owner.requests.len(), 2);
        drop(tools);
        let store = access.project_store(&root).map_err(|_| "store")?;
        let entries = store.entries()?;
        assert_eq!(entries.len(), 3);
        assert!(
            entries
                .iter()
                .any(|e| e.status == "candidate" && e.source == "outside")
        );
    }
    Ok(())
}
