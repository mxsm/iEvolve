use super::*;
use crate::Phase;
use ievolve_core::{Check, Verdict};
use std::time::SystemTime;

mod direct;
mod dual;

const CART_COMMAND: &str =
    "grep -Fq 'totalCents(cart = [])' cart.js || { echo missing_empty_array; exit 7; }";

fn copy_cart(root: &Path) -> Result {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/js-cart");
    fs::create_dir(root)?;
    for file in ["cart.js", "cart.test.js", "package.json"] {
        let text = fs::read_to_string(fixture.join(file))?;
        fs::write(root.join(file), text.replace("\r\n", "\n"))?;
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Progress {
    phases: Mutex<Vec<Phase>>,
    pub(super) stats: Mutex<Vec<(usize, Vec<crate::LineStats>)>>,
}

impl crate::User for Progress {
    fn phase(&self, phase: Phase) {
        if let Ok(mut phases) = self.phases.lock() {
            phases.push(phase);
        }
    }

    fn wants_line_stats(&self) -> bool {
        true
    }

    fn line_stats(&self, message: usize, stats: Vec<crate::LineStats>) {
        if let Ok(mut messages) = self.stats.lock() {
            messages.push((message, stats));
        }
    }

    fn approve(
        &self,
        _: &AgentEvent,
        _: crate::Offer<'_>,
    ) -> std::result::Result<Option<crate::ApprovalReply>, ievolve_core::RunError> {
        panic!("the automatic run must not ask for input")
    }
}

#[tokio::test]
#[ignore = "replays the model offline and runs the acceptance check in a live command runner"]
async fn replay_verification_and_repair() -> Result {
    use ievolve_core::ModelEvent;
    use ievolve_model::{Recording, openai::response_body};
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests");
    let recording = Recording::load(&base.join("replays/verification.json"))?;
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("cart");
    copy_cart(&root)?;
    let server = MockServer::start().await;
    for turn in &recording.turns {
        let items = turn
            .events
            .iter()
            .filter_map(|event| {
                if let ModelEvent::Item(item) = event {
                    Some(item.raw.get())
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join(",");
        let body = format!(
            r#"{{"type":"response.completed","response":{{"output":[{items}],"usage":{{"input_tokens":1200,"output_tokens":40}}}}}}"#
        );
        Mock::given(method("POST"))
            .and(path("/v1/responses"))
            .respond_with(ResponseTemplate::new(200).set_body_string(format!("data: {body}\n\n")))
            .up_to_n_times(1)
            .mount(&server)
            .await;
    }
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault).for_recording(&recording);
    access.set(&root, true)?;
    access.set_collection(&root, true)?;
    let mut events = vec![];
    let goal = "Read cart.js. Change the totalCents function parameter to accept an omitted cart. For the first attempt, use edit to replace totalCents(cart) with totalCents(cart = null), then stop so the harness can verify the signature. If the independent acceptance check fails, correct the default to an empty array using read and edit, then stop again. Do not run commands. Reply with just the signature on each attempt.";
    let progress = Progress::default();
    access
        .run(
            &root,
            goal,
            SessionOptions {
                checks: vec![check("Empty cart default", CART_COMMAND)],
                user: Some(&progress),
                ..options()
            },
            |e| {
                events.push(e);
                Ok(())
            },
        )
        .await?;
    assert_eq!(
        events
            .iter()
            .filter_map(|e| if let AgentEvent::Checked(c) = e {
                Some(c.verdict)
            } else {
                None
            })
            .collect::<Vec<_>>(),
        [Verdict::Failed, Verdict::Passed]
    );
    let evidence = access.evidence(&root, None)?;
    let phases = progress.phases.into_inner()?;
    assert_eq!(
        progress.stats.into_inner()?,
        [(
            1,
            vec![crate::LineStats {
                path: "cart.js".into(),
                added: 1,
                removed: 1
            }]
        )]
    );
    let attempts = phases.split(|p| *p == Phase::Verifying).collect::<Vec<_>>();
    assert_eq!(attempts.len(), 3);
    assert!(attempts[0].contains(&Phase::WaitingForModel));
    assert!(!attempts[0].contains(&Phase::Repairing));
    assert!(attempts[1].contains(&Phase::Repairing));
    assert_eq!(attempts[2], [Phase::Working]);
    let repair = evidence
        .iter()
        .find(|e| e.kind == ievolve_store::evidence::Kind::Repair)
        .ok_or("missing repair evidence")?;
    assert!(repair.important && repair.source == "verifier");
    assert!(matches!(
        events.get(usize::try_from(repair.sequence)? - 1),
        Some(AgentEvent::Checked(result)) if result.verdict == Verdict::Passed
    ));
    let pair: [ievolve_core::CheckResult; 2] = serde_json::from_str(&repair.text)?;
    assert_eq!(pair[0].verdict, Verdict::Failed);
    assert_eq!(pair[1].verdict, Verdict::Passed);
    assert!(pair[0].output.contains("missing_empty_array"));
    assert_eq!(pair[0].check, pair[1].check);
    assert!(
        evidence
            .iter()
            .any(|e| e.source == "user" && e.text == "Empty cart default")
    );
    assert!(
        !evidence
            .iter()
            .any(|e| e.source == "user" && e.text.contains("missing_empty_array"))
    );
    assert!(matches!(
        events.last(),
        Some(AgentEvent::Summary {
            verdict: Verdict::Passed,
            changed,
            checks,
        }) if changed == &["cart.js"] && checks.as_slice() == &pair[1..]
    ));
    let requests = server.received_requests().await.ok_or("missing log")?;
    assert_eq!(requests.len(), recording.turns.len());
    for (actual, turn) in requests.iter().zip(&recording.turns) {
        let expected = response_body(&turn.request)?;
        assert!(actual.body == expected, "recorded request mismatch");
    }
    Ok(())
}

fn check(requirement: &str, command: &str) -> Check {
    Check {
        shell: ievolve_core::CheckShell::native(),
        requirement: requirement.into(),
        command: command.into(),
    }
}

#[tokio::test]
#[ignore = "uses live command checks"]
async fn a_failure_requires_repair_and_all_checks_must_pass_on_the_final_files() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir(&root)?;
    let project = check(
        "Wording",
        "grep -q correct code || { echo wrong_word; exit 2; }",
    );
    let user = check(
        "No generated files",
        "test ! -f generated && touch generated",
    );
    fs::write(
        root.join("ievolve-checks.json"),
        serde_json::to_vec(&[&project])?,
    )?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    mock(
        &server,
        json!([call(
            "bad",
            "write",
            json!({"path":"code","content":"broken"})
        )]),
    )
    .await;
    complete(&server).await;
    mock(
        &server,
        json!([
            call("inspect", "read", json!({"path":"code"})),
            call(
                "ok",
                "edit",
                json!({"path":"code","old_string":"broken","new_string":"correct"})
            )
        ]),
    )
    .await;
    complete(&server).await;
    let mut events = vec![];
    let start = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_millis();
    let progress = Progress::default();
    access
        .run(
            &root,
            "implement this",
            SessionOptions {
                checks: vec![user.clone()],
                user: Some(&progress),
                ..options()
            },
            |event| {
                if matches!(event, AgentEvent::Acceptance(_)) {
                    assert!(!root.join("code").exists());
                }
                events.push(event);
                Ok(())
            },
        )
        .await?;
    assert!(events.contains(&AgentEvent::Acceptance(vec![project.clone(), user])));
    let receipts = events
        .iter()
        .filter_map(|event| {
            if let AgentEvent::Checked(c) = event {
                Some(c)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(receipts.len(), 4);
    assert_eq!(receipts[0].check, project);
    assert_eq!(receipts[0].verdict, Verdict::Failed);
    assert!(receipts[1..].iter().all(|r| r.verdict == Verdict::Passed));
    assert!(receipts.iter().all(|r| u128::from(r.started_ms) >= start));
    assert!(
        matches!(events.last(),Some(AgentEvent::Summary{verdict:Verdict::Passed,checks,changed}) if checks.len()==2&&changed==&["code"])
    );
    let requests = server.received_requests().await.ok_or("mock")?;
    assert_eq!(requests.len(), 4);
    assert!(std::str::from_utf8(&requests[2].body)?.contains("wrong_word"));
    assert_eq!(fs::read(root.join("code"))?, b"correct");
    assert_eq!(
        progress.stats.into_inner()?,
        [(
            1,
            vec![crate::LineStats {
                path: "code".into(),
                added: 1,
                removed: 0
            }]
        )]
    );
    assert!(!root.join("generated").exists());
    Ok(())
}

#[tokio::test]
#[ignore = "uses live command checks"]
async fn failing_or_absent_evidence_and_exhaustion_cannot_report_success() -> Result {
    for (checks, turns, expected) in [
        (vec![check("Tests", "exit 7")], 2, Verdict::Failed),
        // A missing program ends the run without paying for a repair.
        (
            vec![check("Tests", "missing-tool test")],
            3,
            Verdict::NotVerified,
        ),
        (vec![], 3, Verdict::NotVerified),
        (vec![check("Tests", "true")], 2, Verdict::NotVerified),
    ] {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        fs::create_dir(&root)?;
        let server = MockServer::start().await;
        let vault = Arc::new(FakeStore::default());
        vault.save(NAME, &FAKE.into())?;
        let access = temporary(temp.path(), &server, vault);
        access.set(&root, true)?;
        mock(
            &server,
            json!([call(
                "first",
                "write",
                json!({"path":"code","content":"kept"})
            )]),
        )
        .await;
        if checks.first().is_some_and(|c| c.command == "true") {
            mock(
                &server,
                json!([call(
                    "extra",
                    "write",
                    json!({"path":"extra","content":"limit"})
                )]),
            )
            .await;
        } else {
            complete(&server).await;
        }
        let mut events = vec![];
        let result = access
            .run(
                &root,
                "change",
                SessionOptions {
                    checks,
                    limits: crate::Limits {
                        turns,
                        ..crate::DEFAULT_LIMITS
                    },
                    ..options()
                },
                |e| {
                    events.push(e);
                    Ok(())
                },
            )
            .await;
        assert!(result.is_err());
        assert_eq!(server.received_requests().await.ok_or("log")?.len(), 2);
        assert!(
            matches!(events.last(),Some(AgentEvent::Summary{verdict,..}) if verdict==&expected),
            "{events:?}"
        );
        if let Some(result) = events.iter().find_map(|e| match e {
            AgentEvent::Checked(c) if c.check.command.starts_with("missing") => Some(c),
            _ => None,
        }) {
            assert_eq!(result.verdict, Verdict::NotVerified);
            assert!(result.output.contains("could not start a program"));
        }
        assert_eq!(fs::read(root.join("code"))?, b"kept");
        assert!(!root.join("extra").exists());
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires the local command runner for verification"]
async fn line_stats_exclude_a_workspace_changed_during_verification() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir(&root)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    mock(
        &server,
        json!([call(
            "write",
            "write",
            json!({"path":"code","content":"saved"})
        )]),
    )
    .await;
    complete(&server).await;
    let progress = Progress::default();
    let mut verdict = None;
    let result = access
        .run(
            &root,
            "create code",
            SessionOptions {
                user: Some(&progress),
                ..options()
            },
            |event| {
                match event {
                    AgentEvent::Checked(_) => {
                        fs::write(root.join("code"), "other").map_err(|_| {
                            ievolve_core::RunError {
                                code: "fixture_io".into(),
                            }
                        })?
                    }
                    AgentEvent::Summary {
                        verdict: result, ..
                    } => verdict = Some(result),
                    _ => {}
                }
                Ok(())
            },
        )
        .await;
    assert_eq!(
        result.err().ok_or("missing error")?.code,
        "workspace_changed"
    );
    assert_eq!(verdict, Some(Verdict::NotVerified));
    assert!(progress.stats.into_inner()?.is_empty());
    Ok(())
}

#[tokio::test]
async fn question_never_launches_checks() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir(&root)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    complete(&server).await;
    let progress = Progress::default();
    let mut events = vec![];
    access
        .run(
            &root,
            "question",
            SessionOptions {
                checks: vec![check("Fail", "exit 8")],
                user: Some(&progress),
                ..options()
            },
            |e| {
                assert!(!matches!(
                    e,
                    AgentEvent::Summary { .. } | AgentEvent::Checked(_)
                ));
                events.push(e);
                Ok(())
            },
        )
        .await?;
    assert_eq!(
        progress.phases.into_inner()?,
        [Phase::WaitingForModel, Phase::Working]
    );
    assert!(progress.stats.into_inner()?.is_empty());
    let Some(AgentEvent::Session { id }) = events.first() else {
        return Err("missing session".into());
    };
    assert!(
        events
            .iter()
            .any(|e| matches!(e, AgentEvent::Acceptance(_)))
    );
    let replay = access.events(&root, id, 0)?;
    assert!(events.iter().eq(replay.iter().map(|u| &u.event)));
    Ok(())
}

#[tokio::test]
#[ignore = "runs the existence check in the local command runner with a loopback model"]
async fn overwrite_requires_a_complete_read_in_an_earlier_request() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir(&root)?;
    let original = format!("标题\r\n{}tail-marker\r\n", "repeated\r\n".repeat(550));
    fs::write(root.join("code"), &original)?;
    fs::write(root.join("short"), "你好\r\n")?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    mock(
        &server,
        json!([
            call("long", "read", json!({"path":"code"})),
            call("short", "read", json!({"path":"short"})),
            call(
                "same",
                "write",
                json!({"path":"short","content":"too soon"})
            )
        ]),
    )
    .await;
    mock(
        &server,
        json!([
            call("loss", "write", json!({"path":"code","content":"header\n"})),
            call(
                "allowed",
                "write",
                json!({"path":"short","content":"updated"})
            ),
            call(
                "local",
                "edit",
                json!({"path":"code","old_string":"标题","new_string":"header"})
            ),
            call("new", "write", json!({"path":"created","content":"new"}))
        ]),
    )
    .await;
    complete(&server).await;
    let mut outcomes = Vec::new();
    access
        .run(&root, "Update the heading", options(), |event| {
            if let AgentEvent::ToolFinished { id, ok } = event {
                outcomes.push((id, ok));
            }
            Ok(())
        })
        .await?;
    let requests = server.received_requests().await.ok_or("no requests")?;
    assert_eq!(requests.len(), 3);
    let second = std::str::from_utf8(&requests[1].body)?;
    assert!(second.contains("[truncated]") && !second.contains("tail-marker"));
    assert!(second.contains("你好"));
    for (id, ok) in [
        ("long", true),
        ("short", true),
        ("same", false),
        ("loss", false),
        ("allowed", true),
        ("local", true),
        ("new", true),
    ] {
        assert!(outcomes.contains(&(id.into(), ok)), "{id} in {outcomes:?}");
    }
    assert_eq!(
        fs::read_to_string(root.join("code"))?,
        original.replace("标题", "header")
    );
    assert_eq!(fs::read(root.join("short"))?, b"updated");
    assert_eq!(fs::read(root.join("created"))?, b"new");
    Ok(())
}

#[tokio::test]
#[ignore = "verifies a replacement in the local command runner with a loopback provider"]
async fn range_overwrite_waits_for_the_final_missing_page() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir(&root)?;
    fs::write(root.join("code"), "a\r\n中\r\nlast")?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    let page = |id, start| {
        call(
            id,
            "read_range",
            json!({"path":"code","start_line":start,"max_lines":1,"revision":null}),
        )
    };
    let write = |id| call(id, "write", json!({"path":"code","content":"replacement"}));
    mock(&server, json!([page("tail", 3), page("head", 1)])).await;
    mock(
        &server,
        json!([write("gap"), page("middle", 2), write("pending")]),
    )
    .await;
    mock(&server, json!([write("all")])).await;
    complete(&server).await;
    let mut outcomes = Vec::new();
    access
        .run(&root, "Replace after reading", options(), |event| {
            if let AgentEvent::ToolFinished { id, ok } = event {
                outcomes.push((id, ok));
            }
            Ok(())
        })
        .await?;
    let requests = server.received_requests().await.ok_or("requests")?;
    assert_eq!(requests.len(), 4);
    assert!(std::str::from_utf8(&requests[2].body)?.contains("2: 中"));
    for (id, ok) in [("gap", false), ("pending", false), ("all", true)] {
        assert!(outcomes.contains(&(id.into(), ok)), "{outcomes:?}");
    }
    assert_eq!(fs::read(root.join("code"))?, b"replacement");
    Ok(())
}
