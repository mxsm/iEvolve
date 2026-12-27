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
