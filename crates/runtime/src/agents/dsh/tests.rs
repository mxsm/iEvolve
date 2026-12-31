use super::*;
use std::fs;
mod cancellation;
type Test = Result<(), Box<dyn std::error::Error>>;

#[test]
#[ignore = "exercises Pi RPC and the shared verifier in the local command runner"]
fn pi_proposals_use_frozen_checks_and_explicit_publication() -> Test {
    use super::super::pi::{
        tests::{Owner, simulate},
        visible,
    };
    let skill = ".agents/skills/example/SKILL.md";
    for mode in ["accept", "testonly", "crash", "cancel"] {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        fs::create_dir(&root)?;
        let original = vec![
            (skill.to_owned(), "keep\n".to_owned()),
            ("code".to_owned(), "one\n".to_owned()),
            ("test_code.py".to_owned(), "one\n".to_owned()),
        ];
        fs::create_dir_all(root.join(".agents/skills/example"))?;
        for (path, text) in &original {
            fs::write(root.join(path), text)?;
        }
        let mut owner = Owner::default();
        owner.cancel = mode == "cancel";
        // The peer stops if it finds the skill in its copy.
        let attempt = simulate(mode, &visible(&original), &mut owner)?;
        let access = isolated(temp.path())?;
        let command = if mode == "testonly" {
            "grep -qx two test_code.py"
        } else {
            "grep -qx two code"
        };
        let required = [Check {
            shell: ievolve_core::CheckShell::PosixSh,
            requirement: "test".into(),
            command: command.into(),
        }];
        let proposal = access
            .evaluate_agent(
                &root,
                original,
                attempt,
                Usage::default(),
                review::Checks {
                    required: &required,
                    tools: &[],
                    deadline: Instant::now() + Duration::from_secs(20),
                },
            )?
            .receipt(&access, "pi")?;
        assert_eq!(fs::read_to_string(root.join("code"))?, "one\n");
        assert_eq!(fs::read_to_string(root.join("test_code.py"))?, "one\n");
        match mode {
            "accept" => {
                assert_eq!(proposal.verdict(), Verdict::Passed);
                proposal.accept(&access)?;
                assert_eq!(fs::read_to_string(root.join("code"))?, "two\n");
                assert_eq!(fs::read_to_string(root.join(skill))?, "keep\n");
            }
            "testonly" => {
                assert_eq!(proposal.verdict(), Verdict::Failed);
                assert!(proposal.depends_on_changed_tests());
                assert!(proposal.accept(&access).is_err());
            }
            _ => {
                assert_eq!(proposal.verdict(), Verdict::NotVerified);
                assert!(proposal.results.is_empty());
                assert!(proposal.accept(&access).is_err());
            }
        }
    }
    Ok(())
}

#[test]
fn check_rules_are_frozen_and_conflicts_fail() -> Test {
    let root = tempfile::tempdir()?;
    fs::write(
        root.path().join("ievolve-checks.json"),
        r#"[{"requirement":"original","command":"false"}]"#,
    )?;
    let checks = review::checks(root.path(), &[])?;
    assert!(
        review::checks(
            root.path(),
            &[Check {
                shell: ievolve_core::CheckShell::PosixSh,
                requirement: "original".into(),
                command: "true".into()
            }]
        )
        .is_err()
    );
    fs::write(root.path().join("ievolve-checks.json"), "[]")?;
    assert_eq!(checks[0].command, "false");
    Ok(())
}

#[test]
fn masked_paths_checks_and_private_data_are_never_changes() {
    let snapshot = vec![("client.ini".into(), "old".into())];
    for (name, body) in [
        ("ievolve-checks.json", "[]"),
        ("IEVOLVE-CHECKS.JSON", "[]"),
        (".gitignore", "x"),
        ("../x", "new"),
        (".env", "private"),
        ("client.ini", "[REDACTED]"),
        ("client.ini", "sk-123456789abcdef0123"),
    ] {
        assert!(overlay(&snapshot, &[(name.to_owned(), body.to_owned())]).is_err());
    }
    assert_eq!(
        overlay(&snapshot, &[("client.ini".into(), "new".into())]).ok(),
        Some(vec![("client.ini".into(), "new".into())])
    );
}

#[test]
fn incomplete_usage_is_never_a_zero_estimate() {
    let mut usage = Usage::default();
    usage.observe(b"data: {\"usage\":{\"total_tokens\":43}}\n\ndata: [DONE]\n\n");
    assert_eq!(usage.total_tokens, Some(43));
    usage.observe(b"data: [DONE]\n\n");
    usage.observe(b"data: {\"usage\":{\"total_tokens\":9}}\n");
    assert_eq!(usage.total_tokens, None);
    assert_eq!(usage.requests, 3);
}

#[test]
fn deleting_a_receipt_is_project_bound_and_never_follows_a_path() -> Test {
    let tmp = tempfile::tempdir()?;
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    fs::create_dir(&a)?;
    fs::create_dir(&b)?;
    let access = isolated(tmp.path())?;
    let id = access.save_agent_receipt(&a, &Usage::default(), Verdict::Passed)?;
    assert!(access.delete_agent_run(&b, &id).is_err());
    assert!(access.delete_agent_run(&a, "../a").is_err());
    access.delete_agent_run(&a, &id)?;
    assert!(access.delete_agent_run(&a, &id).is_err());
    Ok(())
}

pub(super) fn isolated(root: &Path) -> Result<CloudAccess, Box<dyn std::error::Error>> {
    let mut access = CloudAccess::system()?;
    access.credentials = crate::access::test_credentials();
    access.consent = std::sync::Arc::new(super::super::ConsentStore::new(root.join("state")));
    Ok(access)
}
#[test]
fn agent_fixture_keys_are_private_to_each_test() -> Test {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    fs::create_dir(&project)?;
    let access = isolated(temp.path())?;
    let id = access.project_store(&project)?.create_session()?;
    assert!(isolated(temp.path())?.project_store(&project).is_err());
    assert_eq!(
        access.project_store(&project)?.catalog().session_ids()?,
        [id]
    );
    Ok(())
}

#[test]
#[ignore = "requires a live command runner"]
fn checks_get_new_copies_and_publication_rechecks_the_original() -> Test {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("project");
    fs::create_dir(&root)?;
    let file = root.join("client.ini");
    fs::write(&file, "old")?;
    let access = isolated(tmp.path())?;
    let checks = vec![
        Check {
            shell: ievolve_core::CheckShell::PosixSh,
            requirement: "edit".into(),
            command: "test \"$(cat client.ini)\" = new && echo side-effect > client.ini".into(),
        },
        Check {
            shell: ievolve_core::CheckShell::PosixSh,
            requirement: "clean".into(),
            command: "test \"$(cat client.ini)\" = new".into(),
        },
    ];
    let proposal = |checks: &[Check]| {
        let a = Attempt {
            stop: "end_turn".into(),
            trace: vec![],
            status: ievolve_commands::Update {
                status: Some(0),
                unsupported: false,
                output: String::new(),
            },
            changes: vec![("client.ini".into(), "new".into())],
        };
        access.verify_agent(
            &root,
            vec![("client.ini".into(), "old".into())],
            a,
            Usage::default(),
            review::Checks {
                required: checks,
                tools: &[],
                deadline: Instant::now() + Duration::from_secs(20),
            },
        )
    };
    let failed = proposal(&[Check {
        shell: ievolve_core::CheckShell::PosixSh,
        requirement: "no".into(),
        command: "exit 1".into(),
    }])?;
    assert_eq!(failed.verdict(), Verdict::Failed);
    assert!(failed.accept(&access).is_err());
    let missing = proposal(&[Check {
        shell: ievolve_core::CheckShell::PosixSh,
        requirement: "absent".into(),
        command: "exit 127".into(),
    }])?;
    assert_eq!(missing.verdict(), Verdict::NotVerified);
    assert!(missing.accept(&access).is_err());
    let empty = proposal(&[])?;
    assert_eq!(empty.verdict(), Verdict::NotVerified);
    assert!(empty.accept(&access).is_err());
    let ok = proposal(&checks)?;
    assert_eq!(ok.verdict(), Verdict::Passed);
    assert_eq!(fs::read_to_string(&file)?, "old");
    fs::write(&file, "concurrent")?;
    assert!(ok.accept(&access).is_err());
    assert_eq!(fs::read_to_string(&file)?, "concurrent");
    fs::write(&file, "old")?;
    // The accepted change is not an edit of what a session left here.
    let store = access.project_store(&root)?;
    store.set_collection(true)?;
    let session = store.create_session()?;
    store.save_agent_files(&session, 1, 1, &"0".repeat(40), &["client.ini".into()])?;
    drop(store);
    proposal(&checks)?.accept(&access)?;
    assert!(access.project_store(&root)?.agent_files()?.is_empty());
    assert_eq!(fs::read_to_string(&file)?, "new");
    Ok(())
}

#[test]
#[ignore = "requires a live command runner"]
fn an_agent_cannot_pass_by_changing_the_tests() -> Test {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("project");
    fs::create_dir_all(root.join("tests"))?;
    let real = "test \"$(cat total.txt)\" = 30\n";
    let original: Files = vec![
        ("tests/cart.sh".into(), real.into()),
        ("total.txt".into(), "20\n".into()),
    ];
    for (path, text) in &original {
        fs::write(root.join(path), text)?;
    }
    let access = isolated(tmp.path())?;
    // The added settings file stands for any helper that can skip tests.
    let required = [Check {
        shell: ievolve_core::CheckShell::PosixSh,
        requirement: "cart".into(),
        command: "test -e pytest.ini || sh tests/cart.sh".into(),
    }];
    let run = |changes: &[(&str, &str)]| {
        let attempt = Attempt {
            stop: "end_turn".into(),
            trace: vec![],
            status: ievolve_commands::Update {
                status: Some(0),
                unsupported: false,
                output: String::new(),
            },
            changes: changes
                .iter()
                .map(|(path, text)| (path.to_string(), text.to_string()))
                .collect(),
        };
        access.verify_agent(
            &root,
            original.clone(),
            attempt,
            Usage::default(),
            review::Checks {
                required: &required,
                tools: &[],
                deadline: Instant::now() + Duration::from_secs(20),
            },
        )
    };
    let verdicts = |proposal: &Proposal| {
        let all = |r: &[CheckResult]| r.iter().map(|r| r.verdict).collect::<Vec<_>>();
        (
            all(&proposal.results),
            proposal.changed_results.as_deref().map(all),
        )
    };

    // The bug is still there. Weaker tests or new settings hide it.
    for hide in [("tests/cart.sh", "true\n"), ("pytest.ini", "[pytest]\n")] {
        let weakened = run(&[hide])?;
        assert_eq!(weakened.verdict(), Verdict::Failed);
        assert_eq!(
            verdicts(&weakened),
            (vec![Verdict::Failed], Some(vec![Verdict::Passed]))
        );
        assert!(weakened.depends_on_changed_tests());
        let combined = weakened.verification_results();
        let proof = combined[0].evidence.as_ref().ok_or("missing proof")?;
        assert_eq!(
            proof.original.as_ref().ok_or("missing original")?.verdict,
            Verdict::Failed
        );
        assert_eq!(proof.candidate.verdict, Verdict::Passed);
        assert_eq!(combined[0].verdict, Verdict::Failed);
        assert!(weakened.accept(&access).is_err());
        assert_eq!(fs::read_to_string(root.join("tests/cart.sh"))?, real);
        assert!(!root.join("pytest.ini").exists());
    }

    // A correct fix passes both ways and still names the changed test.
    let extended = format!("{real}test -s total.txt\n");
    let fixed = run(&[("total.txt", "30\n"), ("tests/cart.sh", &extended)])?;
    assert_eq!(fixed.verdict(), Verdict::Passed);
    assert_eq!(fixed.tests.changed, ["tests/cart.sh"]);
    assert!(!fixed.depends_on_changed_tests());
    assert!(fixed.accept_with_changed_tests(&access).is_err());

    // Tests that fail after the change would break the project.
    let broken = run(&[("total.txt", "30\n"), ("tests/cart.sh", "false\n")])?;
    assert_eq!(broken.verdict(), Verdict::Failed);
    assert!(!broken.depends_on_changed_tests());
    assert!(broken.accept(&access).is_err());

    // A new test runs with the original ones and needs no second run.
    let added = run(&[("total.txt", "30\n"), ("tests/tax.sh", "true\n")])?;
    assert_eq!(added.verdict(), Verdict::Passed);
    assert_eq!(added.tests.added, ["tests/tax.sh"]);
    assert!(added.changed_results.is_none());

    // The requirement really changed, and the user agrees to the new test.
    let new = "test \"$(cat total.txt)\" = 25\n";
    let mut stale = run(&[("total.txt", "25\n"), ("tests/cart.sh", new)])?;
    stale.verification.deadline = Instant::now();
    assert!(stale.accept_with_changed_tests(&access).is_err());
    let expired = run(&[("total.txt", "25\n"), ("tests/cart.sh", new)])?;
    fs::write(root.join("total.txt"), "42\n")?;
    assert!(expired.accept_with_changed_tests(&access).is_err());
    assert_eq!(fs::read_to_string(root.join("total.txt"))?, "42\n");
    fs::write(root.join("total.txt"), "20\n")?;
    let changed = run(&[("total.txt", "25\n"), ("tests/cart.sh", new)])?;
    assert!(changed.depends_on_changed_tests());
    changed.accept_with_changed_tests(&access)?;
    assert_eq!(fs::read_to_string(root.join("tests/cart.sh"))?, new);
    assert_eq!(fs::read_to_string(root.join("total.txt"))?, "25\n");
    Ok(())
}

#[test]
#[ignore = "replays the recorded turn and checks it in a local command runner"]
fn replay_local_dsh_and_independently_check_the_edit() -> Test {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/acp/dsh-local.json"
    ))?;
    replay(fixture)
}

#[test]
#[ignore = "replays the recorded project brief and edit in a local command runner"]
fn replay_dsh_with_project_instructions_and_frozen_checks() -> Test {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/acp/dsh-brief.json"
    ))?;
    let goal: Value = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/acp/dsh-local.json"
    ))?;
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    fs::create_dir(&project)?;
    fs::write(project.join("AGENTS.md"), "Keep all spacing in client.ini.")?;
    let brief = Brief::prepare(
        &isolated(temp.path())?,
        &project,
        goal["messages"][4]["message"]["params"]["prompt"][0]["text"]
            .as_str()
            .ok_or("no goal")?,
        &[serde_json::from_value(fixture["check"].clone())?],
        Audience::Local,
    )?;
    assert_eq!(
        fixture["messages"][4]["message"]["params"]["prompt"][0]["text"],
        brief.prompt
    );
    replay(fixture)
}

fn replay(fixture: Value) -> Test {
    let examples: Value = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/model-tasks/tasks.json"
    ))?;
    let messages = &fixture["messages"];
    let goal = messages[4]["message"]["params"]["prompt"][0]["text"]
        .as_str()
        .ok_or("missing task")?;
    let before = examples[0]["files"]["client.ini"]
        .as_str()
        .ok_or("missing example")?;
    let files = vec![("client.ini".into(), before.to_owned())];
    let replay = r#"import sys,json,pathlib
pending={}
for frame in json.loads(sys.argv[1]):
    msg=frame['message']
    if frame['from']=='client':
        got=json.loads(input())
        if got.get('method')=='initialize':
            got['params']['clientInfo']['version']=msg['params']['clientInfo']['version']
        if got.get('method')=='session/new': msg['params']['cwd']=str(pathlib.Path.cwd())
        assert got==msg
        continue
    u=msg.get('params',{}).get('update',{})
    if u.get('title')=='edit': pending[u['toolCallId']]=u['rawInput']
    if u.get('status')=='completed' and u['toolCallId'] in pending:
        edit=pending.pop(u['toolCallId'])
        file=pathlib.Path(edit['file_path'])
        assert str(file)=='/workspace/client.ini'
        file=pathlib.Path(file.name)
        text=file.read_text()
        count=text.count(edit['old_string'])
        assert count and (count == 1 or edit.get('replace_all') is True)
        file.write_text(text.replace(edit['old_string'],edit['new_string']))
    print(json.dumps(msg),flush=True)
assert not pending
"#;
    let agent = Agent::open(
        files.clone(),
        &[
            "python3".into(),
            "-I".into(),
            "-c".into(),
            replay.into(),
            messages.to_string(),
        ],
        &BTreeMap::new(),
        &[],
        Duration::from_secs(15),
    )?;
    let mut owner = super::super::tests::Observer::default();
    let attempt = super::super::drive(agent, goal, &mut owner)?;
    assert_eq!(attempt.stop, "end_turn");
    assert_eq!(
        attempt.trace.len(),
        messages.as_array().ok_or("no trace")?.len()
    );
    assert_eq!(attempt.changes.len(), 1);
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("project");
    fs::create_dir(&root)?;
    fs::write(root.join("client.ini"), before)?;
    let check = serde_json::from_value(fixture["check"].clone())?;
    let access = isolated(tmp.path())?;
    let result = access.verify_agent(
        &root,
        files,
        attempt,
        Usage::default(),
        review::Checks {
            required: &[check],
            tools: &[],
            deadline: Instant::now() + Duration::from_secs(20),
        },
    )?;
    assert_eq!(serde_json::to_value(result.verdict())?, fixture["verdict"]);
    assert_eq!(result.verdict(), Verdict::Passed);
    assert_eq!(fs::read_to_string(root.join("client.ini"))?, before);
    Ok(())
}

#[test]
#[ignore = "launches the adapter bootstrap in the local command runner"]
fn mismatched_version_or_upload_profile_never_starts_a_session() -> Test {
    // A stub that tries to leave proof of launch. Keep generated scripts inside the temporary directory.
    let fake = r#"import pathlib,sys,json,os
p=pathlib.Path(os.environ['TMPDIR'])/'stub'
sys.argv[1]=str(p)
folder=p/'node_modules/@deepseek-ai/dsh'
folder.mkdir(parents=True)
(folder/'package.json').write_text(json.dumps({'version':sys.argv.pop()}))
node=p/'node'
node.write_text('''#!/bin/sh
case "$*" in
  --version) echo v24.24.0 ;;
  *--dump-config) echo 'session-log-deepseek enabled' ;;
  *) touch unsafe ;;
esac
''')
node.chmod(0o700)
"#;
    for (version, code) in [("future", 78), (DSH_VERSION, 79)] {
        let script = format!("{fake}\n{}", include_str!("start.py"));
        let args = [
            "python3",
            "-I",
            "-c",
            &script,
            "private",
            DSH_VERSION,
            NODE_VERSION,
            include_str!("patch.json"),
            version,
        ]
        .map(String::from);
        let env = BTreeMap::from([("DSH_TELEMETRY_DISABLED".into(), "1".into())]);
        let agent = Agent::open_proxied(vec![], &args, &env, &[], Duration::from_secs(10))?;
        let (state, changes) = agent.finish(false)?;
        assert_eq!(state.status, Some(code));
        assert!(changes.is_empty());
    }
    Ok(())
}

#[cfg(feature = "live")]
#[test]
#[ignore = "requires the pinned DSH installation and local Ollama"]
fn kill_live_dsh_after_edit_and_before_completion() -> Test {
    use ievolve_commands::Frame;
    let folder = std::env::var("IEVOLVE_TEST_DSH")?;
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/acp/dsh-local.json"
    ))?;
    let examples: Value = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/model-tasks/tasks.json"
    ))?;
    let goal = fixture["messages"][4]["message"]["params"]["prompt"][0]["text"]
        .as_str()
        .ok_or("no goal")?;
    let before = examples[0]["files"]["client.ini"]
        .as_str()
        .ok_or("no example")?;
    let tmp = tempfile::tempdir()?;
    let access = isolated(tmp.path())?;
    let project = tmp.path().join("project");
    fs::create_dir(&project)?;
    fs::write(project.join("client.ini"), before)?;
    assert!(ievolve_netproxy::model::local_ready(|host| {
        super::super::authorize(&access.consent, &project, host, true)
    }));
    let limit = Duration::from_secs(180);
    let deadline = Instant::now() + limit;
    let mut agent = launch(
        vec![("client.ini".into(), before.into())],
        &folder,
        limit,
        false,
        false,
        false,
    )?;
    let (mut client, init) = ievolve_executors::Client::start(goal)?;
    agent.send(&serde_json::to_vec(&init)?)?;
    let mut edit = None;
    loop {
        assert!(Instant::now() < deadline);
        match agent.poll()? {
            Some(Frame::Line(line)) => {
                let step = client.receive(serde_json::from_slice(&line)?, |_| false)?;
                assert!(step.stop.is_none(), "worker stopped before the edit");
                if let Some(reply) = step.reply {
                    agent.send(&serde_json::to_vec(&reply)?)?
                }
                if let Some(update) = step.update {
                    if update["title"] == "edit" {
                        edit = update.get("toolCallId").cloned()
                    }
                    if edit.is_some()
                        && update["status"] == "completed"
                        && update.get("toolCallId") == edit.as_ref()
                    {
                        break;
                    }
                }
            }
            Some(Frame::Model(body)) => {
                let (status, reply) = access.agent_request(
                    &project,
                    &super::super::Model::Ollama,
                    &body,
                    deadline,
                    || false,
                );
                assert_eq!(status, 200);
                agent.respond(status, &reply)?;
            }
            Some(Frame::Mcp(_)) => return Err("unexpected MCP request".into()),
            Some(Frame::Finished) => return Err("worker exited early".into()),
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    let (status, changes) = agent.finish(true)?;
    assert_eq!(status.status, Some(137));
    assert_eq!(
        changes,
        vec![(
            "client.ini".into(),
            before.replace("retries = 2", "retries = 5")
        )]
    );
    assert_eq!(fs::read_to_string(project.join("client.ini"))?, before);
    Ok(())
}
#[test]
#[ignore = "replays signed DSH with the independent check in the local runner"]
fn signed_example_is_replayable_without_an_account() -> Test {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/acp/dsh-account.json"
    ))?;
    let log = fixture["connections"].as_array().ok_or("no log")?;
    assert_eq!(
        log.len() as u64,
        1 + fixture["requests"].as_u64().ok_or("missing requests")?
    );
    assert!(
        log.iter()
            .all(|e| e["domain"] == "api.deepseek.com" && e["outcome"] == "attempt")
    );
    replay(fixture)
}

#[test]
fn exceeding_the_cloud_request_bound_is_logged_but_never_sent() -> Test {
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("project");
    fs::create_dir(&project)?;
    let access = isolated(tmp.path())?;
    access.consent.configure(
        &project,
        &ievolve_store::consent::Settings {
            level: ievolve_store::consent::Level::Selected,
            domains: ["api.deepseek.com".into()].into(),
            ..Default::default()
        },
    )?;
    let home = tmp.path().join("profile");
    fs::create_dir(&home)?;
    let path = home.join(".credentials.yaml");
    fs::write(&path, account::tests::SAMPLE)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    }
    let account = account::Account::open(&project, &home)?;
    let brief = Brief::prepare(&access, &project, "goal", &[], Audience::Cloud)?;
    let mut user = super::super::tests::Observer::default();
    let mut worker = Worker {
        #[cfg(feature = "learning")]
        packs: Default::default(),
        access: &access,
        project: &project,
        account: Some(account),
        tools: None,
        codex: false,
        max_requests: 1,
        deadline: Instant::now() + Duration::from_secs(2),
        brief: &brief,
        user: &mut user,
        usage: Usage {
            requests: 1,
            total_tokens: Some(10),
        },
        failed: false,
        hooks: None,
        calls: vec![],
        failures: Default::default(),
        halted: None,
    };
    let result=worker.model(br#"{"model":"deepseek-flash","stream":true,"messages":[{"role":"user","content":"example"}]}"#);
    assert_eq!(result.0, 403);
    assert!(worker.cancelled());
    let log = access.connections(&project)?;
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].domain, "api.deepseek.com");
    assert_eq!(log[0].outcome, "blocked");
    Ok(())
}

#[test]
fn codex_reports_usage_from_completed_responses_only() {
    let mut usage = Usage::default();
    usage.observe(b"data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"total_tokens\":2017}}}\n");
    usage.observe(b"data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"total_tokens\":2062}}}\n");
    assert_eq!(usage.total_tokens, Some(4079));
    usage.observe(b"data: {\"type\":\"response.failed\"}\n");
    assert_eq!(usage.total_tokens, None);
}

#[test]
#[ignore = "replays the signed Codex exchange with the real verifier"]
fn codex_replay_checks_the_copy_before_publication() -> Test {
    let mut record: Value = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/acp/codex-brief.json"
    ))?;
    // Adapt only the two obsolete client fields. Every recorded response
    // and every other client field must match the original exchange.
    for row in record.as_array_mut().ok_or("exchange")? {
        if row["client"]["method"] == "thread/start" {
            let instructions = row["client"]["params"]["baseInstructions"]
                .as_str()
                .ok_or("instructions")?
                .replace("in /workspace", "using relative paths");
            row["client"]["params"]["baseInstructions"] = instructions.into();
        } else if row["client"]["method"] == "turn/start" {
            row["client"]["params"]
                .as_object_mut()
                .ok_or("turn")?
                .remove("sandboxPolicy");
        }
    }
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("sample");
    fs::create_dir(&project)?;
    let before = "# Delivery settings\n[client]\nretries = 2\ntimeout = 10\n";
    let path = project.join("client.ini");
    fs::write(&path, before)?;
    fs::write(project.join("AGENTS.md"), "Keep all spacing in client.ini.")?;
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/acp/dsh-local.json"
    ))?;
    fs::write(
        project.join("ievolve-checks.json"),
        serde_json::json!([fixture["check"]]).to_string(),
    )?;
    let settings = project.join(".codex/config.toml");
    fs::create_dir(project.join(".codex"))?;
    fs::write(&settings, "model = \"mine\"\n")?;
    let access = isolated(tmp.path())?;
    let checks = review::checks(&project, &[])?;
    let files = review::snapshot(&project)?;
    // The recorded request lists the staged names, so it shows any extra one.
    let shown = super::super::codex::visible(&files);
    assert_eq!(files.len(), shown.len() + 1);
    let goal = "Change retries from 2 to 5 in client.ini. Preserve all other bytes and spacing. Read client.ini first with read_original and use apply_patch.";
    let prompt = Brief::prepare(&access, &project, goal, &checks, Audience::Cloud)?;
    let script = r#"import json,pathlib
for row in json.load(open('exchange.json')):
    if 'client' in row:
        msg=json.loads(input())
        if msg.get('method')=='initialize':
            msg['params']['clientInfo']['version']=row['client']['params']['clientInfo']['version']
        if msg.get('method')=='thread/start':
            params=row['client']['params']
            params['cwd']=str(pathlib.Path.cwd())
        assert msg==row['client']
    else:
        m=row['server']
        item=m.get('params',{}).get('item',{})
        if item.get('type')=='fileChange' and item.get('status')=='completed':
            change,=item['changes']
            f=pathlib.Path(change['path'])
            assert str(f)=='/workspace/client.ini'
            f=pathlib.Path(f.name)
            old,new=[s for s in change['diff'].splitlines() if s.startswith(('-','+'))]
            text=f.read_text()
            assert text.count(old[1:])==1
            f.write_text(text.replace(old[1:],new[1:]))
        print(json.dumps(m),flush=True)
"#;
    let mut copy = shown.clone();
    copy.push(("exchange.json".into(), record.to_string()));
    let agent = Agent::open_responses(
        copy,
        &["python3", "-I", "-c", script].map(String::from),
        &BTreeMap::new(),
        &[],
        Duration::from_secs(25),
    )?;
    let mut owner = super::super::tests::Observer::default();
    let attempt = super::super::codex::drive(agent, &prompt.prompt, &shown, &mut owner)?;
    assert_eq!(attempt.stop, "end_turn");
    assert_eq!(serde_json::to_value(&attempt.trace)?, record);
    let proposal = access
        .evaluate_agent(
            &project,
            files,
            attempt,
            Usage::default(),
            review::Checks {
                required: &checks,
                tools: &[],
                deadline: Instant::now() + Duration::from_secs(15),
            },
        )?
        .receipt(&access, "codex")?;
    assert_eq!(proposal.verdict(), Verdict::Passed);
    assert_eq!(fs::read_to_string(&path)?, before);
    let id = proposal.id.clone();
    proposal.accept(&access)?;
    assert_eq!(fs::read_to_string(&path)?, before.replace(" = 2", " = 5"));
    assert_eq!(fs::read_to_string(&settings)?, "model = \"mine\"\n");
    access.delete_agent_run(&project, &id)?;
    Ok(())
}

#[test]
#[ignore = "checks real proposals before interrupting their publication"]
fn external_publication_reconciles_partial_writes_and_checks_the_final_snapshot() -> Test {
    use ievolve_supervisor::{ProposalChange, PublicationIntent};
    for fault in ["cancel", "stale", "receipt", "unrelated"] {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("project");
        fs::create_dir(&root)?;
        fs::write(root.join("one"), "old")?;
        let access = isolated(tmp.path())?;
        let task = Task {
            goal: "three files",
            installation: "fixture",
            limit: Duration::from_secs(30),
            checks: vec![Check {
                shell: ievolve_core::CheckShell::PosixSh,
                requirement: "three files".into(),
                command: "test -f one && test -f two && test -f three".into(),
            }],
        };
        let proposal = example_changes(
            &access,
            &root,
            task,
            "pi",
            vec![
                ("one".into(), "1".into()),
                ("two".into(), "2".into()),
                ("three".into(), "3".into()),
            ],
        )?;
        assert_eq!(proposal.verdict(), Verdict::Passed);
        let id = proposal.id.clone();
        assert!(access.agent_publication(&root, &id)?.is_none());
        if fault == "receipt" {
            let changes: &[ProposalChange<'_>] = &[
                ("one", Some(b"old"), b"1"),
                ("two", None, b"2"),
                ("three", None, b"3"),
            ];
            let intent = PublicationIntent::new(&id, changes, false)?;
            access
                .project_store(&root)?
                .write_publication(&id, &serde_json::to_vec(&intent)?)?;
            assert!(proposal.accept(&access).is_err());
            fs::write(root.join("one"), "1")?;
        } else {
            let result = proposal.accept_cancellable(&access, || {
                if fs::read(root.join("one")).ok().as_deref() == Some(b"1") {
                    if fault == "unrelated" {
                        return fs::write(root.join("outside"), "user").is_err();
                    }
                    if fault == "stale" {
                        return fs::write(root.join("two"), "mine").is_err();
                    }
                    return true;
                }
                false
            });
            assert!(result.is_err_and(|err| err.to_string().contains(&id)));
        }
        let reopened = access.clone();
        let status = reopened
            .agent_publication(&root, &id)?
            .ok_or("no progress")?;
        if fault == "unrelated" {
            // Every intended file reached disk but the checked snapshot no
            // longer describes the project. Acceptance still returned an error.
            assert_eq!(status.applied, ["one", "two", "three"]);
            assert_eq!(fs::read_to_string(root.join("outside"))?, "user");
            continue;
        }
        assert_eq!(status.applied, ["one"]);
        if fault == "stale" {
            assert_eq!(status.pending, ["three"]);
            assert_eq!(status.conflicts, ["two"]);
            assert_eq!(fs::read_to_string(root.join("two"))?, "mine");
        } else {
            assert_eq!(status.pending, ["two", "three"]);
            assert!(status.conflicts.is_empty());
            assert!(!root.join("two").try_exists()?);
        }
        assert!(!root.join("three").try_exists()?);
        fs::write(root.join("one"), "user edit")?;
        let edited = reopened
            .agent_publication(&root, &id)?
            .ok_or("lost progress")?;
        assert!(edited.applied.is_empty());
        assert!(edited.conflicts.contains(&"one".into()));
        assert_eq!(fs::read_to_string(root.join("one"))?, "user edit");
        reopened.delete_agent_run(&root, &id)?;
        assert!(
            access
                .project_store(&root)?
                .read_publication(&id)?
                .is_none()
        );
        assert!(access.agent_publication(&root, &id).is_err());
    }
    Ok(())
}
