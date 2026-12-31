//! Substitute only the worker transport. Verification and publication use the local command runner and journal.
use super::*;
use crate::desktop::{CheckOutcome, Prompts, test_client};
use std::{fs, time::Instant};

#[test]
#[ignore = "independent verification of example proposals in the local command runner"]
fn an_external_proposal_needs_a_pass_and_a_second_live_decision()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    for (who, valid, accept, conflict) in [
        (ExecutorId::Dsh, true, true, false),
        (ExecutorId::Codex, true, true, false),
        (ExecutorId::Pi, true, true, false),
        (ExecutorId::Pi, false, false, false),
        (ExecutorId::Dsh, true, false, false),
        (ExecutorId::Codex, true, true, true),
    ] {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("cart");
        fs::create_dir(&path)?;
        fs::write(
            path.join("cart.js"),
            include_str!("../../../../../../tests/fixtures/js-cart/cart.js"),
        )?;
        let path = path.canonicalize()?;
        let access = test_client(temp.path());
        access
            .credentials
            .save(crate::access::NAME, &"example-credential".into())?;
        let project = access.remember_project(&path)?;
        let prompts = Prompts::default();
        let (sender, events) = std::sync::mpsc::channel();
        let desktop = Desktop::new(access.clone())
            .with_prompts(prompts.clone())
            .with_notifications(move |event| {
                let _ = sender.send(event);
            });
        let launch = Launch {
            project,
            path: path.clone(),
            goal: "Write the quantity field".into(),
            who,
            installation: "isolated test transport".into(),
            context: Context {
                ask: true,
                ..Default::default()
            },
            required: vec![Check {
                shell: ievolve_core::CheckShell::PosixSh,
                requirement: "Record the quantity field".into(),
                command: "grep -x quantity field.txt".into(),
            }],
            optional: vec![],
        };
        let ActionResult::Done{session:Some(id)}=desktop.launch_worker(launch, move |access,path,task,owner| {
            if !owner.approve(&json!({"operation":"launch","checks":task.checks})) {
                return Err(io::Error::other("Launch denied"));
            }
            owner.progress(&json!({"sessionUpdate":"agent_message_chunk","content":{"text":"<button>Apply</button>"}}));
            crate::agents::dsh::example_proposal(access, path, task, who.key(), valid)
        })? else {return Err("start".into())};
        let mut first: Option<String> = None;
        let deadline = Instant::now() + Duration::from_secs(45);
        let mut reviewed = false;
        while desktop.tasks.running(&id) {
            assert!(Instant::now() < deadline, "worker did not finish");
            if let Some(request) = prompts.approval() {
                assert!(!path.join("field.txt").exists());
                assert!(matches!(
                    prompts.approve(&id, &request.id, "invalid", true),
                    ActionResult::Stale
                ));
                let allow = if let Some(ref previous) = first {
                    assert!(valid && !reviewed);
                    assert!(matches!(
                        prompts.approve(&id, &request.id, previous, true),
                        ActionResult::Stale
                    ));
                    assert!(
                        request
                            .facts
                            .iter()
                            .any(|f| f.value.contains("field.txt") && f.value.contains("quantity"))
                    );
                    reviewed = true;
                    if conflict {
                        fs::write(path.join("field.txt"), "user edit\n")?;
                    }
                    accept
                } else {
                    let data = desktop.session(&id)?.data.data;
                    assert_eq!(data.who, who);
                    assert_eq!(data.can_control, Some(false));
                    assert_eq!(data.can_interrupt, Some(true));
                    first = Some(request.digest.clone());
                    true
                };
                assert!(matches!(
                    prompts.approve(&id, &request.id, &request.digest, allow),
                    ActionResult::Done { .. }
                ));
                assert!(matches!(
                    prompts.approve(&id, &request.id, &request.digest, allow),
                    ActionResult::Stale
                ));
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!(first.is_some());
        assert_eq!(reviewed, valid);
        let events = events.try_iter().collect::<Vec<_>>();
        assert!(events.iter().all(|event| event.project == "cart"));
        assert_eq!(
            events.first().map(|event| event.event),
            Some(tray::TaskEvent::Approval)
        );
        assert_eq!(
            events.last().map(|event| event.event),
            Some(if valid && !conflict {
                tray::TaskEvent::Finished
            } else {
                tray::TaskEvent::Failed
            })
        );
        let data = Desktop::new(access).session(&id)?.data.data;
        assert_eq!(data.who, who);
        assert_eq!(data.can_interrupt, Some(false));
        assert_eq!(data.checks.passed, u32::from(valid));
        assert_eq!(data.checks.total, 1);
        let progress = data
            .items
            .iter()
            .filter_map(|item| match item {
                crate::desktop::SessionItem::Progress { step, .. } => Some(step.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        use crate::agents::progress::ProgressLine;
        assert_eq!(
            progress,
            [if valid {
                ProgressLine::CheckPassed
            } else {
                ProgressLine::CheckFailed
            }]
        );
        let publication = data.publication.as_ref().ok_or("missing publication")?;
        if accept && !conflict {
            assert_eq!(publication.applied, ["field.txt"]);
        } else {
            assert_eq!(publication.pending, ["field.txt"]);
        }
        assert!(matches!(
            (valid, data.verdict),
            (true, Some(CheckOutcome::Passed)) | (false, Some(CheckOutcome::Failed))
        ));
        assert_eq!(path.join("field.txt").exists(), accept);
        if conflict {
            assert_eq!(fs::read_to_string(path.join("field.txt"))?, "user edit\n");
            assert_eq!(
                data.problem.ok_or("missing conflict")?.code,
                "publish_conflict"
            );
            continue;
        }
        if !valid {
            use crate::desktop::{Action, TaskRemedy};
            let problem = data.problem.ok_or("missing worker failure")?;
            assert_eq!(problem.code, "worker_stopped");
            assert!(
                problem
                    .remaining
                    .is_some_and(|b| b.seconds > 0 && b.turns > 0)
            );
            for choice in [
                TaskRemedy::Continue,
                TaskRemedy::Restart,
                TaskRemedy::Discard,
            ] {
                let after = desktop.session(&id)?.seq;
                let action = || Action::RecoverTask {
                    id: id.clone(),
                    after,
                    choice,
                };
                assert!(matches!(desktop.act(action()), ActionResult::Done { .. }));
                let timeout = Instant::now() + Duration::from_secs(10);
                let mut seen = false;
                while desktop.tasks.running(&id) {
                    assert!(Instant::now() < timeout);
                    if let Some(request) = prompts.approval() {
                        assert!(
                            request
                                .facts
                                .iter()
                                .any(|f| f.value.contains("grep -x quantity field.txt"))
                        );
                        assert_eq!(
                            request.facts.iter().any(|f| f.value.contains("cents")),
                            choice == TaskRemedy::Continue
                        );
                        assert!(matches!(
                            prompts.approve(&id, &request.id, &request.digest, false),
                            ActionResult::Done { .. }
                        ));
                        seen = true;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                assert_eq!(seen, choice != TaskRemedy::Discard);
                assert!(matches!(desktop.act(action()), ActionResult::Stale));
                assert!(!path.join("field.txt").exists());
            }
            assert!(desktop.session(&id)?.data.data.problem.is_none());
        }
        if accept {
            assert_eq!(fs::read_to_string(path.join("field.txt"))?, "quantity\n");
        }
    }
    Ok(())
}

#[test]
#[ignore = "local command runner and host-owned publication prompt"]
fn adopting_a_revised_specification_preserves_the_failed_original_in_delivery()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("project");
    fs::create_dir_all(path.join("tests"))?;
    let path = path.canonicalize()?;
    let name = "tests/test_total.py";
    let original = "assert int(open('code').read()) == 25";
    let proposed = "assert int(open('code').read()) > 0";
    fs::write(path.join(name), original)?;
    fs::write(path.join("code"), "24")?;
    let access = test_client(temp.path());
    access
        .credentials
        .save(crate::access::NAME, &"example-credential".into())?;
    let project = access.remember_project(&path)?;
    let prompts = Prompts::default();
    let desktop = Desktop::new(access.clone()).with_prompts(prompts.clone());
    let launch = Launch {
        project,
        path: path.clone(),
        goal: "Check the total".into(),
        who: ExecutorId::Codex,
        installation: "loopback worker".into(),
        context: Context {
            ask: true,
            ..Default::default()
        },
        required: vec![Check {
            shell: ievolve_core::CheckShell::PosixSh,
            requirement: "Total equals 25".into(),
            command: "python3 -B tests/test_total.py".into(),
        }],
        optional: vec![],
    };
    let ActionResult::Done { session: Some(id) } =
        desktop.launch_worker(launch, move |access, path, task, _| {
            crate::agents::dsh::example_changes(
                access,
                path,
                task,
                "codex",
                vec![(name.into(), proposed.into())],
            )
        })?
    else {
        return Err("start".into());
    };
    let deadline = Instant::now() + Duration::from_secs(45);
    let mut accepted = false;
    while desktop.tasks.running(&id) {
        assert!(Instant::now() < deadline, "approval timeout");
        if let Some(request) = prompts.approval() {
            assert!(!accepted);
            assert!(
                request
                    .facts
                    .iter()
                    .any(|fact| fact.value.contains("original requirement failed"))
            );
            assert_eq!(fs::read_to_string(path.join(name))?, original);
            assert!(matches!(
                prompts.approve(&id, &request.id, &request.digest, true),
                ActionResult::Done { .. }
            ));
            accepted = true;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(accepted);
    assert_eq!(fs::read_to_string(path.join(name))?, proposed);
    let delivery = Desktop::new(access).evidence(&id)?.data;
    assert!(matches!(delivery.verdict, Some(CheckOutcome::Failed)));
    let proof = delivery.criteria[0]
        .criterion
        .verification
        .as_ref()
        .ok_or("proof")?;
    assert!(matches!(proof.original, Some(CheckOutcome::Failed)));
    assert!(matches!(proof.candidate, CheckOutcome::Passed));
    let publication = delivery.publication.ok_or("publication")?;
    assert!(publication.revised);
    assert_eq!(publication.applied, [name]);
    Ok(())
}

#[test]
fn desktop_recovers_a_publication_without_the_final_journal_event()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    use ievolve_supervisor::PublicationIntent;
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("project");
    fs::create_dir(&path)?;
    let path = path.canonicalize()?;
    let access = test_client(temp.path());
    access
        .credentials
        .save(crate::access::NAME, &"example-credential".into())?;
    let project = access.remember_project(&path)?;
    let root = access.consent.state_root(&path, true)?;
    let run = "b".repeat(32);
    let mut journal = Session::open(&root, &*access.credentials, None)?;
    let session = format!("{project}-{}", journal.id());
    journal.desktop_agent("pi", Some(run.clone()))?;
    journal.display_input("show publication".into())?;
    let changed = vec!["one".into(), "two".into(), "three".into()];
    journal.record_event(&AgentEvent::Publication(ievolve_core::Publication {
        pending: changed.clone(),
        ..Default::default()
    }))?;
    journal.record_event(&AgentEvent::Summary {
        changed,
        checks: vec![],
        verdict: Verdict::Passed,
    })?;
    drop(journal);
    let plan = PublicationIntent::new(
        &run,
        &[
            ("one", None, b"1"),
            ("two", None, b"2"),
            ("three", None, b"3"),
        ],
        false,
    )?;
    access
        .project_store(&path)?
        .write_publication(&run, &serde_json::to_vec(&plan)?)?;
    fs::write(path.join("one"), "1")?;
    fs::write(path.join("three"), "mine")?;
    let data = Desktop::new(access).session(&session)?.data.data;
    let status = data.publication.ok_or("publication")?;
    assert_eq!(status.applied, ["one"]);
    assert_eq!(status.pending, ["two"]);
    assert_eq!(status.conflicts, ["three"]);
    assert!(matches!(data.verdict, Some(CheckOutcome::NotVerified)));
    assert_eq!(fs::read_to_string(path.join("three"))?, "mine");
    assert!(!path.join("two").try_exists()?);
    Ok(())
}

#[test]
#[ignore = "real verification with cancellation at the desktop handoff"]
fn late_cancellation_cannot_offer_a_passing_copy_for_publication()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("project");
    fs::create_dir(&path)?;
    let path = path.canonicalize()?;
    let access = test_client(temp.path());
    access
        .credentials
        .save(crate::access::NAME, &"example-credential".into())?;
    let project = access.remember_project(&path)?;
    let prompts = Prompts::default();
    let desktop = Desktop::new(access.clone()).with_prompts(prompts.clone());
    let launch = Launch {
        project,
        path: path.clone(),
        goal: "Test cancellation".into(),
        who: ExecutorId::Dsh,
        installation: "fixture".into(),
        context: Context::default(),
        required: vec![Check {
            shell: ievolve_core::CheckShell::PosixSh,
            requirement: "field".into(),
            command: "grep -x quantity field.txt".into(),
        }],
        optional: vec![],
    };
    let result = desktop.launch_worker(launch, |client, path, task, owner| {
        let proposal = crate::agents::dsh::example_proposal(client, path, task, "dsh", true)?;
        assert_eq!(proposal.verdict(), Verdict::Passed);
        owner.control.cancel();
        Ok(proposal)
    })?;
    let ActionResult::Done { session: Some(id) } = result else {
        return Err("session".into());
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    while desktop.tasks.running(&id) {
        assert!(Instant::now() < deadline);
        assert!(prompts.approval().is_none());
        std::thread::sleep(Duration::from_millis(15));
    }
    let data = Desktop::new(access).session(&id)?.data.data;
    assert!(matches!(data.verdict, Some(CheckOutcome::NotVerified)));
    assert_eq!(data.checks.passed, 1);
    assert_eq!(
        data.publication.ok_or("missing preview")?.pending,
        ["field.txt"]
    );
    assert!(!path.join("field.txt").try_exists()?);
    Ok(())
}

#[test]
fn external_progress_replays_by_cursor_without_rebilling_or_leaking_tool_content()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    use crate::agents::progress::ProgressLine;
    use crate::desktop::{Sequence, SessionItem};
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("project");
    fs::create_dir(&path)?;
    let path = path.canonicalize()?;
    let access = test_client(dir.path());
    access
        .credentials
        .save(crate::access::NAME, &"example-credential".into())?;
    let project = access.remember_project(&path)?;
    let root = access.consent.state_root(&path, true)?;
    let mut journal = Session::open(&root, &*access.credentials, None)?;
    let session = journal.id().to_owned();
    let id = format!("{project}-{session}");
    journal.desktop_agent("dsh", None)?;
    journal.display_input("test the worker".into())?;
    // A pre-progress journal is still readable.
    journal.record_event(&AgentEvent::Text("Earlier".into()))?;
    journal.record_event(&AgentEvent::Notice("Previous attempt".into()))?;
    let control = Control::default();
    let desktop = Desktop::new(access.clone());
    let previous = desktop.session(&id)?;
    assert!(
        previous
            .data
            .data
            .items
            .iter()
            .any(|item| matches!(item,SessionItem::Text{text} if text=="Earlier"))
    );
    let dialog = desktop
        .tasks
        .prompts
        .dialog(&id, "dsh", control.clone(), false);
    let mut owner = Owner {
        journal,
        progress: Default::default(),
        feed: Feed::new("example-credential".into()),
        dialog,
        control,
        context: Context::default(),
        agent: ExecutorId::Dsh,
    };
    let updates: Vec<Value> = serde_json::from_str(include_str!(
        "../../../../../../tests/fixtures/external-progress.json"
    ))?;
    for update in &updates {
        owner.progress(update);
    }
    assert!(desktop.follow(&id, previous.seq)?.is_some());
    let current = desktop.session(&id)?;
    assert!(desktop.follow(&id, current.seq)?.is_none());
    let recorded = access.events(&path, &session, previous.seq.into())?;
    assert!(
        recorded
            .iter()
            .all(|event| matches!(event.event, AgentEvent::Text(_) | AgentEvent::Worker(_)))
    );
    let lines = recorded
        .iter()
        .filter_map(|u| ProgressLine::from_event(&u.event).map(|e| (u.sequence, e)))
        .collect::<Vec<_>>();
    let visible = |items: &[SessionItem]| {
        items
            .iter()
            .filter_map(|item| match item {
                SessionItem::Progress { seq, step } => Some((u64::from(*seq), step.clone())),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(visible(&current.data.data.items), lines);
    assert_eq!(
        lines
            .iter()
            .map(|(_, line)| line.clone())
            .collect::<Vec<_>>(),
        [
            ProgressLine::Read(1),
            ProgressLine::Usage("151".into()),
            ProgressLine::HookWarning,
            ProgressLine::Completed(1),
            ProgressLine::Tool(2),
            ProgressLine::Failed(2),
            ProgressLine::Usage("9007199254740993".into()),
        ]
    );
    assert!(current.data.data.items.iter().any(
        |item| matches!(item, SessionItem::Text{text} if text=="Working <button>Review</button>")
    ));
    assert!(!serde_json::to_string(&current.data.data.items)?.contains("sentinel"));
    assert_eq!(current.data.data.checks.total, 0);
    let cursor = lines[2].0;
    let tail = access.events(&path, &session, cursor)?;
    assert_eq!(tail, access.events(&path, &session, cursor)?);
    assert_eq!(
        tail.iter()
            .filter_map(|u| ProgressLine::from_event(&u.event).map(|e| (u.sequence, e)))
            .collect::<Vec<_>>(),
        lines[3..]
    );
    assert!(desktop.follow(&id, Sequence::try_from(cursor)?)?.is_some());
    owner.control.cancel();
    owner.progress(&json!({"sessionUpdate":"usage_update","used":999}));
    owner.progress(&json!({"sessionUpdate":"agent_message_chunk","content":{"text":"late"}}));
    drop(owner);
    let reread = Desktop::new(access).session(&id)?;
    assert_eq!(reread.seq, current.seq);
    assert_eq!(visible(&reread.data.data.items), lines);
    Ok(())
}
