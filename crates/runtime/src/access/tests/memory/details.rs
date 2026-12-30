use super::recall::{call, done, reply};
use super::*;
use ievolve_core::AgentEvent;
use serde_json::{Value, json};

struct Repo {
    access: CloudAccess,
    server: MockServer,
    root: PathBuf,
}

impl Repo {
    async fn new(temp: &Path) -> Result<Self> {
        let root = temp.join("repo");
        fs::create_dir_all(root.join("src"))?;
        fs::write(root.join("src/reader.rs"), "fn readV1() {}\n")?;
        let server = MockServer::start().await;
        let vault = Arc::new(FakeStore::default());
        vault.save(NAME, &FAKE.into())?;
        let access = temporary(temp, &server, vault);
        access.set(&root, true)?;
        Ok(Self {
            access,
            server,
            root,
        })
    }

    fn command(&self, line: &str) -> std::result::Result<String, ievolve_core::RunError> {
        Ok(self
            .access
            .memory_command(&self.root, line)?
            .lines
            .join("\n"))
    }

    /// Run one message. Return the session, its loaded entries and notices.
    async fn run(&self, session: Option<&str>) -> Result<(String, Vec<i64>, Vec<String>)> {
        done(&self.server).await;
        let mut id = session.unwrap_or_default().to_owned();
        let (mut loaded, mut notices) = (vec![], vec![]);
        let limits = crate::DEFAULT_LIMITS;
        self.access
            .run_session(&self.root, session, "Explain the menu", limits, None, |e| {
                match e {
                    AgentEvent::Session { id: new } => id = new,
                    AgentEvent::MemoryLoaded { entries, .. } => loaded.extend(entries),
                    AgentEvent::Notice(text) => notices.push(text),
                    _ => {}
                }
                Ok(())
            })
            .await?;
        Ok((id, loaded, notices))
    }

    async fn last_request(&self) -> Result<String> {
        let sent = self.server.received_requests().await.ok_or("requests")?;
        Ok(String::from_utf8(
            sent.last().ok_or("request")?.body.clone(),
        )?)
    }
}

/// A date relative to today, as the store sees it.
fn day(days: i64) -> Result<String> {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    // Civil date from days, without the time zone. Callers leave a margin.
    let z = i64::try_from(seconds / 86400)? + days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, (mp + 2) % 12 + 1);
    let y = yoe + era * 400 + i64::from(m <= 2);
    Ok(format!("{y:04}-{m:02}-{d:02}"))
}

#[tokio::test]
async fn details_are_set_shown_corrected_and_exported() -> Result {
    let temp = tempfile::tempdir()?;
    let repo = Repo::new(temp.path()).await?;
    let shown = repo.command("/remember Old clients must read new messages")?;
    assert!(
        shown.contains("Known  confirmed by the user on 20"),
        "{shown}"
    );
    assert!(!shown.contains("Kind") && !shown.contains("Check"));
    for line in [
        "/memory set 1 kind rule",
        "/memory set 1 except Clients | older than v1, such as the \"beta\"",
        "/memory set 1 until 2999-01-31",
        "/memory set 1 check symbol readV1 src\\reader.rs",
    ] {
        repo.command(line)?;
    }
    let shown = repo.command("/memory show 1")?;
    for part in [
        "Kind  rule",
        r#"Exceptions  "Clients | older than v1, such as the \"beta\"""#,
        "Valid until  2999-01-31",
        r#"Check  symbol "readV1" in "src/reader.rs""#,
    ] {
        assert!(shown.contains(part), "{part}\n{shown}");
    }
    let export: Value = serde_json::from_str(&repo.command("/memory export")?)?;
    assert_eq!(export["check"]["symbol"]["name"], "readV1");
    assert_eq!(
        (&export["kind"], &export["until"]),
        (&json!("rule"), &json!("2999-01-31"))
    );
    assert!(repo.command("/memory check 1")?.contains("exists"));

    // A correction of the text keeps the details, and each can be cleared.
    let shown = repo.command("/memory correct 1 Old clients must read all messages")?;
    assert!(shown.contains("#2") && shown.contains("Kind  rule"));
    for field in ["kind", "except", "until", "check"] {
        repo.command(&format!("/memory set 2 {field} none"))?;
    }
    let shown = repo.command("/memory show 2")?;
    assert!(!shown.contains("Kind") && !shown.contains("Exceptions") && !shown.contains("until"));
    let ask = repo.command("/memory set 2 check ask Is v1 still in use?")?;
    assert!(ask.contains(r#"Check  ask "Is v1 still in use?""#), "{ask}");
    assert!(
        repo.command("/memory check 2")?
            .contains("/memory confirm 2")
    );
    repo.command("/memory confirm 2")?;
    let shown = repo.command("/memory set 2 when src/menu")?;
    assert!(shown.contains("Kind  todo") && shown.contains(r#"When  "src/menu" comes up"#));
    assert!(repo.command("/memory done 2")?.contains("retired"));

    repo.command("/remember Use tabs")?;
    for (line, code) in [
        (
            "/memory set 3 check file src/none.rs",
            "memory_check_not_found",
        ),
        (
            "/memory set 3 check symbol read src/reader.rs",
            "memory_check_not_found",
        ),
        ("/memory set 3 check", "invalid_memory_command"),
        ("/memory set 3 kind idea", "invalid_memory_command"),
        ("/memory set 3 until 2027-02-30", "invalid_memory_command"),
        ("/memory set 3 when 2027", "invalid_memory_command"),
        ("/memory done 3", "memory_missing"),
        ("/memory set 1 kind rule", "memory_missing"),
    ] {
        let err = repo.command(line).err().ok_or(line)?;
        assert_eq!(err.code, code, "{line}");
    }
    Ok(())
}

#[tokio::test]
async fn the_agent_gets_exceptions_and_never_an_outdated_entry_as_a_fact() -> Result {
    let temp = tempfile::tempdir()?;
    let repo = Repo::new(temp.path()).await?;
    repo.command("/remember Reader | src | readV1 | Keep the zebra reader")?;
    repo.command("/memory set 1 except The beta channel")?;
    repo.command("/memory pin 1")?;
    repo.command("/memory set 1 check file src/reader.rs")?;
    repo.command("/remember Codec | src | codec | Use the zebra codec")?;
    repo.command(&format!("/memory set 2 until {}", day(-2)?))?;
    let (session, loaded, notices) = repo.run(None).await?;
    assert_eq!((loaded, notices.len()), (vec![1], 0));
    let sent = repo.last_request().await?;
    for part in [
        r#"\"exceptions\":\"The beta channel\""#,
        r#"\"known\":\"confirmed by the user on 20"#,
        "one of its exceptions holds",
    ] {
        assert!(sent.contains(part), "{part}\n{sent}");
    }
    assert!(!sent.contains("Use the zebra codec") && !sent.contains("Codec"));

    // The file disappears. The session is told to stop, and both entries can
    // only be found with their state.
    let text = fs::read(repo.root.join("src/reader.rs"))?;
    fs::remove_file(repo.root.join("src/reader.rs"))?;
    let search = json!([call("memory_search", "find", json!({"query":"zebra"}))]);
    reply(&repo.server, search).await;
    let (_, loaded, notices) = repo.run(Some(&session)).await?;
    assert_eq!(notices, ["Memory #1 needs checking. See /memory show 1."]);
    assert_eq!(loaded, [2, 1]);
    let sent = repo.last_request().await?;
    assert!(
        sent.contains(r#"\"replaced\":[{\"by\":null,\"id\":1}]"#),
        "{sent}"
    );
    for state in ["needs checking", "expired"] {
        assert!(sent.contains(&format!(r#"\"state\":\"{state}, not a current fact\""#)));
    }
    let shown = repo.command("/memory show 1")?;
    assert!(
        shown.contains("active · needs checking") && shown.contains("is gone"),
        "{shown}"
    );
    let (_, loaded, notices) = repo.run(None).await?;
    assert!(loaded.is_empty() && notices.is_empty());

    // The entry applies again when the file is back.
    fs::write(repo.root.join("src/reader.rs"), text)?;
    repo.run(Some(&session)).await?;
    let sent = repo.last_request().await?;
    assert_eq!(sent.matches("Keep the zebra reader").count(), 3);
    assert_eq!(repo.run(None).await?.1, [1]);
    Ok(())
}

#[tokio::test]
async fn a_file_that_goes_away_during_a_run_marks_the_entry_before_its_use() -> Result {
    let temp = tempfile::tempdir()?;
    let repo = Repo::new(temp.path()).await?;
    for n in 0..21 {
        repo.command(&format!(
            "/remember Menu{n} | menu | item{n} | Explain the menu {n}"
        ))?;
    }
    repo.command("/remember Reader | src | reader.rs | Keep the zebra reader")?;
    repo.command("/memory set 22 check file src/reader.rs")?;
    repo.command("/memory pin 1")?;
    for id in 2..=21 {
        repo.command(&format!("/memory pin {id}"))?;
    }
    let read = json!([call("read", "one", json!({"path":"src/reader.rs"}))]);
    reply(&repo.server, read).await;
    done(&repo.server).await;
    let mut loaded = vec![];
    let file = repo.root.join("src/reader.rs");
    let limits = crate::DEFAULT_LIMITS;
    repo.access
        .run_session(&repo.root, None, "Explain the menu", limits, None, |e| {
            match e {
                AgentEvent::MemoryLoaded { entries, .. } => loaded.extend(entries),
                AgentEvent::ToolFinished { .. } => {
                    let _ = fs::remove_file(&file);
                }
                _ => {}
            }
            Ok(())
        })
        .await?;
    assert_eq!(loaded.len(), 20);
    assert!(!repo.last_request().await?.contains("zebra"));
    assert!(repo.command("/memory show 22")?.contains("needs checking"));
    Ok(())
}

#[tokio::test]
async fn a_to_do_comes_up_once_on_its_date_and_whenever_its_path_does() -> Result {
    let temp = tempfile::tempdir()?;
    let repo = Repo::new(temp.path()).await?;
    repo.command("/remember Remove the zebra reader")?;
    repo.command(&format!("/memory set 1 when {}", day(2)?))?;
    repo.command("/remember Ask Kim about the walrus")?;
    repo.command("/memory local 2")?;
    repo.command("/remember Split the giraffe module")?;
    repo.command("/memory set 3 when src/reader.rs")?;
    let (early, loaded, notices) = repo.run(None).await?;
    assert!(loaded.is_empty() && notices.is_empty());

    let due = day(-2)?;
    for id in [1, 2] {
        repo.command(&format!("/memory set {id} when {due}"))?;
    }
    // A session that is already open does not start again.
    assert!(repo.run(Some(&early)).await?.2.is_empty());
    let (session, loaded, notices) = repo.run(None).await?;
    let text = |id, text| {
        format!("To-do #{id} due {due}: \"{text}\". Use /memory done {id} when it is finished.")
    };
    let expected = [
        text(1, "Remove the zebra reader"),
        text(2, "Ask Kim about the walrus"),
    ];
    assert_eq!(notices, expected);
    assert_eq!(loaded, [1]);
    let sent = repo.last_request().await?;
    assert!(sent.contains("zebra") && sent.contains("Start it only if the user asks"));
    // The user sees a local entry, but the provider does not.
    assert!(!sent.contains("walrus") && !sent.contains("giraffe"));
    assert!(repo.run(None).await?.2.is_empty());
    let plan = repo.access.memory_command(&repo.root, "/memory delete 2")?;
    let plan = plan.deletion.ok_or("plan")?;
    assert_eq!(plan.sessions.len(), 1);
    assert_eq!(plan.sessions[0].id, session);

    for _ in 0..2 {
        let read = json!([call("read", "one", json!({"path":"src/reader.rs"}))]);
        reply(&repo.server, read).await;
        let (_, loaded, notices) = repo.run(None).await?;
        assert!(loaded.contains(&3));
        assert_eq!(notices.len(), 1);
        assert!(notices[0].starts_with("To-do #3 for src/reader.rs: \"Split"));
    }
    repo.command("/memory done 1")?;
    repo.command("/memory done 3")?;
    // This session only showed the local to-do, which must stay in the project.
    repo.command(&format!("/memory set 2 when {}", day(-3)?))?;
    let (session, loaded, notices) = repo.run(None).await?;
    assert_eq!((loaded.len(), notices.len()), (0, 1));
    let copy = temp.path().join("fork");
    let refused = repo.access.fork(&repo.root, &session, 1, &copy);
    assert!(refused.is_err_and(|e| e.code == "memory_scope_changed"));
    Ok(())
}

#[tokio::test]
async fn memory_command_approval_is_bound_to_project_shell_and_source() -> Result {
    use ievolve_core::CheckShell;
    use ievolve_store::memory::Proof;
    let temp = tempfile::tempdir()?;
    let repo = Repo::new(temp.path()).await?;
    let other = temp.path().join("other");
    fs::create_dir(&other)?;
    repo.access.set(&other, true)?;
    let native = CheckShell::native();
    let foreign = match native {
        CheckShell::PowerShell => CheckShell::PosixSh,
        CheckShell::PosixSh => CheckShell::PowerShell,
    };
    for root in [&repo.root, &other] {
        repo.access
            .memory_command(root, "/remember Keep the reader available")?;
        repo.access
            .memory_command(root, "/memory set 1 check command exit 0")?;
    }
    let offer = || -> Result<crate::MemoryCheck> {
        Ok(repo
            .access
            .memory_command(&repo.root, "/memory check 1")?
            .check
            .ok_or("no approval")?)
    };
    assert_eq!(offer()?.shell(), native);
    assert!(repo.access.run_memory_check(&other, offer()?).is_err());
    let outdated = offer()?;
    repo.command("/memory set 1 check command exit 3")?;
    assert!(repo.access.run_memory_check(&repo.root, outdated).is_err());
    let old = offer()?;
    {
        let store = repo.access.project_store(&repo.root)?;
        let key = repo.access.memory_key(&store)?;
        let mut details = store.entries()?.remove(0).details;
        details.check = Some(Proof::command(foreign, "exit 3".into()));
        store.set_details(1, details, &key)?;
    }
    assert!(repo.access.run_memory_check(&repo.root, old).is_err());
    let before = repo.command("/memory export")?;
    let view = repo.access.memory_command(&repo.root, "/memory check 1")?;
    assert!(view.check.is_none());
    assert!(view.lines.join("\n").contains("shell_mismatch"));
    assert_eq!(before, repo.command("/memory export")?);
    assert!(
        repo.access
            .memory_command(&other, "/memory check 1")?
            .check
            .is_some()
    );
    repo.command("/memory set 1 check command exit 3")?;
    assert_eq!(offer()?.shell(), native);
    assert_eq!(offer()?.command(), "exit 3");
    Ok(())
}

#[tokio::test]
#[ignore = "needs the installed sandbox and helper"]
async fn a_check_command_runs_in_the_sandbox_after_approval() -> Result {
    let temp = tempfile::tempdir()?;
    let repo = Repo::new(temp.path()).await?;
    let run = |command: &str| -> Result<String> {
        repo.command(&format!("/memory set 1 check command {command}"))?;
        let check = repo.access.memory_command(&repo.root, "/memory check 1")?;
        let check = check.check.ok_or("approval")?;
        assert_eq!(check.command(), command);
        assert_eq!(check.shell(), ievolve_core::CheckShell::native());
        let view = repo.access.run_memory_check(&repo.root, check)?;
        Ok(view.lines.join("\n"))
    };
    repo.command("/remember The reader handles v1")?;
    let passed = run(if cfg!(windows) {
        "if (-not [IO.File]::ReadAllText('src/reader.rs').Contains('readV1')) { exit 2 }; [IO.File]::WriteAllText('src/reader.rs','changed')"
    } else {
        "grep -q readV1 src/reader.rs && echo changed > src/reader.rs"
    })?;
    assert!(passed.contains("its check passed on 20"), "{passed}");
    // The command works on a copy.
    assert_eq!(
        fs::read_to_string(repo.root.join("src/reader.rs"))?,
        "fn readV1() {}\n"
    );
    let failed = run("echo no v2 reader; exit 3")?;
    assert!(
        failed.contains("no v2 reader") && failed.contains("needs checking"),
        "{failed}"
    );
    assert!(repo.run(None).await?.1.is_empty());
    repo.command("/memory confirm 1")?;
    let missing = run("no-such-program")?;
    assert!(missing.contains("did not change") && !missing.contains("needs checking"));

    Ok(())
}

#[tokio::test]
async fn replay_a_cited_rule_and_its_exception_in_fresh_sessions() -> Result {
    use ievolve_model::{Recording, openai::response_body};
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests");
    for (name, goal, expected) in [
        (
            "rule",
            "May I add big.js to package.json for cart.js to use? Answer in one or two sentences. Do not use tools.",
            "No. The project requirement prohibits adding packages to `package.json` for `cart.js`, because released pages load it without a build step [M1].",
        ),
        (
            "exception",
            "May I add fast-check to package.json for cart.test.js to use? Answer in one or two sentences. Do not use tools.",
            "Yes—add `fast-check` as a devDependency if only the tests use it and no page loads it [M1].",
        ),
    ] {
        let recording = Recording::load(&base.join(format!("replays/memory-{name}.json")))?;
        let temp = tempfile::tempdir()?;
        let cart = temp.path().join("cart");
        fs::create_dir(&cart)?;
        for file in ["cart.js", "cart.test.js", "package.json"] {
            let text = fs::read_to_string(base.join("fixtures/js-cart").join(file))?;
            fs::write(cart.join(file), text.replace("\r\n", "\n"))?;
        }
        let server = MockServer::start().await;
        let vault = Arc::new(FakeStore::default());
        vault.save(NAME, &FAKE.into())?;
        let access = temporary(temp.path(), &server, vault).for_recording(&recording);
        access.set(&cart, true)?;
        for line in [
            "/remember Dependencies | package.json | package,package.json | Do not add packages to package.json, because released pages load cart.js without a build step.",
            "/memory set 1 except Packages that only the tests use, because no page loads them",
        ] {
            access.memory_command(&cart, line)?;
        }
        super::super::interface::replay_responses(&server, &recording).await;
        let (mut answer, mut loaded, mut cited) = (String::new(), vec![], vec![]);
        access
            .run_session(&cart, None, goal, crate::DEFAULT_LIMITS, None, |event| {
                match event {
                    AgentEvent::Text(text) => answer.push_str(&text),
                    AgentEvent::MemoryLoaded { entries, .. } => loaded.extend(entries),
                    AgentEvent::MemoryCited { entries, .. } => cited.extend(entries),
                    _ => {}
                }
                Ok(())
            })
            .await?;
        assert_eq!(answer, expected);
        assert_eq!((loaded, cited), (vec![1], vec![1]));
        let sent = server.received_requests().await.ok_or("requests")?;
        assert_eq!(sent.len(), recording.turns.len());
        // The request says when the user confirmed the entry, which is today.
        let known = access.project_store(&cart)?.entries()?.remove(0).known;
        for (req, turn) in sent.iter().zip(&recording.turns) {
            let body = String::from_utf8(req.body.clone())?;
            let body = body.replace(&known, "confirmed by the user on 2026-12-26");
            assert!(body.as_bytes() == response_body(&turn.request)?);
        }
    }
    Ok(())
}
