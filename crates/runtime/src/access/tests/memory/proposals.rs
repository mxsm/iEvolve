use super::*;
use ievolve_core::AgentEvent;
use ievolve_store::{
    consolidation::{Action, Candidate, Proposal, Quote},
    evidence::Kind,
    memory::Draft,
    queue::Control,
};

fn pending(access: &CloudAccess, project: &Path) -> Result<Candidate> {
    let store = access.project_store(project)?;
    store.set_collection(true)?;
    store.queue_control(Control::Enable)?;
    let key = SecretString::from("");
    let id = store
        .collect(
            &store.create_session()?,
            1,
            Kind::Correction,
            "The rule is keep cents exactly.",
            &key,
        )?
        .ok_or("source")?;
    let job = store.schedule_consolidation(true)?.ok_or("job")?;
    let proposal = Proposal {
        action: Action::Add,
        draft: Draft {
            topic: "Billing".into(),
            scope: "cart".into(),
            cues: vec!["currency".into()],
            text: "Draft amount rule.".into(),
        },
        targets: vec![],
        quotes: vec![Quote {
            id,
            quote: "keep cents exactly".into(),
        }],
    };
    assert!(store.save_page(store.page(&job, false)?, vec![proposal], &key)?);
    Ok(store.candidates()?.pop().ok_or("missing proposal")?)
}

#[tokio::test]
async fn desktop_proposals_need_the_current_revision_and_match_terminal_decisions() -> Result {
    use crate::desktop::{Action as Request, ActionResult, Desktop, KnowledgeChange};
    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let access = temporary(tmp.path(), &server, Arc::new(FakeStore::default()));
    let desktop = Desktop::new(access.clone());
    for choice in ["confirm", "edit", "ignore"] {
        let path = tmp.path().join(choice);
        fs::create_dir(&path)?;
        let project = access.remember_project(&path)?;
        let candidate = pending(&access, &path)?;
        let view = desktop.knowledge(&project)?.data;
        assert!(view.memories.is_empty());
        assert_eq!(view.proposals.len(), 1);
        assert!(view.proposals[0].evidence[0].contains("keep cents exactly"));
        let request = || {
            let id = candidate.id.to_string();
            Request::ManageKnowledge {
                project: project.clone(),
                revision: view.revision.clone(),
                change: if choice == "ignore" {
                    KnowledgeChange::IgnoreProposal { id }
                } else {
                    KnowledgeChange::AcceptProposal {
                        id,
                        text: (choice == "edit").then(|| "Edited rule.".into()),
                    }
                },
            }
        };
        assert!(matches!(desktop.act(request()), ActionResult::Done { .. }));
        assert!(matches!(desktop.act(request()), ActionResult::Stale));
        let reopened = Desktop::new(access.clone()).knowledge(&project)?.data;
        assert!(reopened.proposals.is_empty());
        assert_eq!(reopened.memories.is_empty(), choice == "ignore");
        if choice != "ignore" {
            let text = if choice == "edit" {
                "Edited rule."
            } else {
                "Draft amount rule."
            };
            assert_eq!(reopened.memories[0].text, text);
            assert!(
                access
                    .memory_command(&path, "/memory list")?
                    .lines
                    .join(" ")
                    .contains(text)
            );
        }
    }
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
async fn review_requires_an_explicit_decision_and_supports_batch_undo() -> Result {
    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    let access = temporary(tmp.path(), &server, vault.clone());
    let other = tmp.path().join("other");
    fs::create_dir(&other)?;
    for decision in ["confirm", "edit", "ignore"] {
        let project = tmp.path().join(decision);
        fs::create_dir(&project)?;
        let candidate = pending(&access, &project)?;
        let id = candidate.id;
        let batch = candidate.batch;
        let command = |s: &str| access.memory_command(&project, s);
        let listing = command("/memory candidates")?.lines.join("\n");
        for expected in [
            format!("Proposal #{id}"),
            format!("batch #{batch}"),
            "Draft amount rule.".into(),
            "keep cents exactly".into(),
            "currency".into(),
        ] {
            assert!(listing.contains(&expected), "{listing}");
        }
        let approve = format!("/memory confirm-proposal {id}");
        assert!(access.memory_command(&other, &approve).is_err());
        for bad in [
            format!("/memory edit-proposal {id} Unconfirmed edit"),
            format!("/memory edit-proposal {id} --confirm"),
            format!("{approve} extra"),
            "/memory confirm-proposal 0".into(),
            "/memory ignore-proposal -1".into(),
        ] {
            assert!(command(&bad).is_err());
        }
        assert!(command("/memory list")?.lines.is_empty());
        let review = match decision {
            "confirm" => approve.clone(),
            "edit" => format!("/memory edit-proposal {id} --confirm Keep exact cents."),
            _ => format!("/memory ignore-proposal {id}"),
        };
        command(&review)?;
        assert!(command(&approve).is_err());
        let reopened = temporary(tmp.path(), &server, vault.clone());
        let store = reopened.project_store(&project)?;
        assert!(store.candidates()?.is_empty());
        let entries = store.entries()?;
        drop(store);
        if decision == "ignore" {
            assert!(entries.is_empty());
            continue;
        }
        let expected = if decision == "edit" {
            "Keep exact cents."
        } else {
            "Draft amount rule."
        };
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].draft.text, expected);
        assert_eq!(entries[0].draft.cues, ["currency"]);
        let undo = format!("/memory undo-batch {batch}");
        reopened.memory_command(&project, &undo)?;
        assert!(command(&undo).is_err());
        assert!(
            access
                .project_store(&project)?
                .entries()?
                .iter()
                .all(|e| e.status != "active")
        );
    }
    assert_eq!(vault.reads.load(Ordering::SeqCst), 0);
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
async fn a_fresh_session_reports_only_the_count_and_never_sends_proposals() -> Result {
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("cart");
    fs::create_dir(&project)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(tmp.path(), &server, vault);
    access.set(&project, true)?;
    let candidate = pending(&access, &project)?;
    let mut id = None;
    for expected in [1, 0, 0] {
        recall::done(&server).await;
        let mut notices = Vec::new();
        let mut current = String::new();
        access
            .run_session(
                &project,
                id.as_deref(),
                "hello",
                crate::DEFAULT_LIMITS,
                None,
                |event| {
                    match event {
                        AgentEvent::Session { id } => current = id,
                        AgentEvent::Notice(s) if s.contains("/memory candidates") => {
                            notices.push(s)
                        }
                        _ => {}
                    }
                    Ok(())
                },
            )
            .await?;
        assert_eq!(notices.len(), expected);
        if expected == 1 {
            assert!(notices[0].contains('1'));
            assert!(!notices[0].contains("Draft amount rule."));
            id = Some(current);
        } else if id.take().is_some() {
            access.memory_command(
                &project,
                &format!("/memory ignore-proposal {}", candidate.id),
            )?;
        }
    }
    let requests = server.received_requests().await.ok_or("requests")?;
    assert_eq!(requests.len(), 3);
    for request in requests {
        let body = String::from_utf8_lossy(&request.body);
        assert!(!body.contains("Draft amount rule."));
        assert!(!body.contains("keep cents exactly"));
        assert!(!body.contains("/memory candidates"));
    }
    Ok(())
}

#[tokio::test]
async fn contradictory_proposals_ask_and_explain_why_later_undo_is_blocked() -> Result {
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("shop");
    fs::create_dir(&project)?;
    let server = MockServer::start().await;
    let access = temporary(tmp.path(), &server, Arc::new(FakeStore::default()));
    let command = |line: &str| access.memory_command(&project, line);
    command("/remember Billing | cart | currency | Round every amount.")?;
    let candidate = pending(&access, &project)?;
    let view = command(&format!("/memory confirm-proposal {}", candidate.id))?
        .lines
        .join("\n");
    assert!(
        view.contains("Which rule should apply?")
            && view.contains("Round every amount.")
            && view.contains("Draft amount rule."),
        "{view}"
    );
    command("/memory keep 2")?;
    let undo = format!("/memory undo-batch {}", candidate.batch);
    let err = command(&undo).err().ok_or("expected stale batch")?;
    assert_eq!(err.code, "memory_batch_changed_or_missing");
    assert_eq!(
        access
            .project_store(&project)?
            .entries()?
            .iter()
            .filter(|e| e.status == "active")
            .count(),
        2
    );
    Ok(())
}

#[tokio::test]
async fn several_seen_proposals_are_confirmed_and_undone_together() -> Result {
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("shop");
    fs::create_dir(&project)?;
    let server = MockServer::start().await;
    let access = temporary(tmp.path(), &server, Arc::new(FakeStore::default()));
    let command = |line: &str| access.memory_command(&project, line);
    command("/remember Deploy | shop | release | Ship on Monday.")?;
    let batch = {
        let store = access.project_store(&project)?;
        store.set_collection(true)?;
        store.queue_control(Control::Enable)?;
        let key = SecretString::from("");
        let source = store
            .collect(
                &store.create_session()?,
                1,
                Kind::Correction,
                "Sort by name. Ship on Friday.",
                &key,
            )?
            .ok_or("source")?;
        let job = store.schedule_consolidation(true)?.ok_or("job")?;
        let plan = |action, topic: &str, text: &str, targets| Proposal {
            action,
            draft: Draft {
                topic: topic.into(),
                scope: "shop".into(),
                cues: vec!["release".into()],
                text: text.into(),
            },
            targets,
            quotes: vec![Quote {
                id: source,
                quote: "Sort by name".into(),
            }],
        };
        let plans = vec![
            plan(Action::Add, "Lists", "Sort by name.", vec![]),
            plan(Action::Outdated, "Deploy", "Old day.", vec![1]),
            plan(Action::Outdated, "Deploy", "Old rule.", vec![1]),
            plan(Action::Add, "Names", "Use short names.", vec![]),
        ];
        assert!(store.save_page(store.page(&job, false)?, plans, &key)?);
        job.id
    };
    let listing = command("/memory candidates")?.lines.join("\n");
    let all = "/memory confirm-proposal 1 2 3 4";
    assert!(
        listing.contains(&format!("batch #{batch}: {all}")),
        "{listing}"
    );
    // Nothing happens unless every ID is pending and named once.
    for bad in ["1 1", "1 99", "1 x", "1 0"] {
        for action in ["confirm", "ignore"] {
            assert!(command(&format!("/memory {action}-proposal {bad}")).is_err());
        }
    }
    let count =
        || Ok::<_, Box<dyn std::error::Error>>(access.project_store(&project)?.candidate_count()?);
    assert_eq!(count()?, 4);
    // The second decision retires the target of the third.
    let done = command("/memory confirm-proposal 1 2 3")?.lines.join("\n");
    assert!(
        done.contains("proposal #1") && done.contains("Applied proposal #2"),
        "{done}"
    );
    assert!(done.contains("Proposal #3 does not fit"), "{done}");
    assert_eq!(count()?, 2);
    let ignored = command("/memory ignore-proposal 3 4")?.lines;
    assert_eq!(ignored, ["Ignored proposal #3.", "Ignored proposal #4."]);
    let active = || -> Result<Vec<String>> {
        let entries = access.project_store(&project)?.entries()?.into_iter();
        Ok(entries
            .filter(|e| e.status == "active")
            .map(|e| e.draft.text)
            .collect())
    };
    assert_eq!(active()?, ["Sort by name."]);
    command(&format!("/memory undo-batch {batch}"))?;
    assert_eq!(active()?, ["Ship on Monday."]);
    Ok(())
}
