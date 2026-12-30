use super::*;
use crate::{
    User,
    evidence::{Collector, Kind},
};
use ievolve_core::{AgentEvent, Check, CheckResult, RunError, Verdict};

struct Person(bool);
impl User for Person {
    fn interactive(&self) -> bool {
        true
    }
    fn pasted(&self) -> bool {
        self.0
    }
    fn approve(
        &self,
        _: &AgentEvent,
        _: crate::Offer<'_>,
    ) -> std::result::Result<Option<crate::ApprovalReply>, RunError> {
        Ok(Some(crate::ApprovalReply::Refuse(Some(
            "private fixture".into(),
        ))))
    }
}

#[tokio::test]
async fn collect_only_human_words_and_trusted_results_with_provenance() -> Result {
    collect_result("wrong sum".into()).await
}

#[tokio::test]
async fn protected_test_output_cannot_supply_a_command_or_escape_into_learning() -> Result {
    collect_result(marked_output()).await
}

async fn collect_result(output: String) -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir(&root)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    let (_, id) = access.claim(&root, None)?;
    let mut c = Collector {
        access: &access,
        project: &root,
        session: id,
        key: FAKE.into(),
        user: Some(&Person(true)),
        sequence: 7.into(),
    };
    c.input("before", Kind::Goal)?;
    access.set_collection(&root, true)?;
    c.input("short paste", Kind::Goal)?;
    c.user = Some(&Person(false));
    c.input("line 1\nline 2", Kind::Requirement)?;
    c.input(&"a".repeat(2000), Kind::Goal)?;
    c.input(&format!("Correction: keep {FAKE}"), Kind::Requirement)?;
    let event = AgentEvent::ApprovalRequested {
        request: "remove temp".into(),
        effects: vec![],
    };
    let reply = c.approve(&event, crate::Offer::default())?;
    assert!(reply.is_some_and(|reply| !reply.allows()));
    let mut check = CheckResult {
        evidence: None,
        check: Check {
            shell: ievolve_core::CheckShell::PosixSh,
            requirement: "tests".into(),
            command: "cargo test".into(),
        },
        started_ms: 1,
        duration_ms: 2,
        verdict: Verdict::Failed,
        output: output.clone(),
    };
    let mut failed = vec![];
    let explicit = std::slice::from_ref(&check.check);
    c.check(&check, explicit, &mut failed)?;
    check.verdict = Verdict::Passed;
    check.output = "4 passed".into();
    c.check(&check, explicit, &mut failed)?;
    #[cfg(feature = "learning")]
    {
        use ievolve_store::{consolidation::Quote, queue::Control, retrospective::Finding};

        let mut store = access.project_store(&root)?;
        store.journal(&c.session)?.append(b"journal-only-quote")?;
        let failure = store
            .evidence(None)?
            .into_iter()
            .find(|e| e.kind == Kind::Check)
            .ok_or("missing failure")?;
        store.queue_control(Control::Enable)?;
        let job = store.schedule_review()?.ok_or("missing review")?;
        let page = store.review_page(&job, false)?;
        let prompt = page.prompt()?;
        assert!(prompt.contains("wrong sum"));
        assert_scrubbed(&prompt);
        assert!(store.save_review(
            page,
            Some(Finding {
                cause: "Incorrect total.".into(),
                quotes: vec![Quote {
                    id: failure.id,
                    quote: "wrong sum".into()
                }],
            })
        )?);
        let review = store.reviews()?.pop().ok_or("missing saved review")?;
        if output == "wrong sum" {
            assert_eq!(store.review_check(&review)?.as_ref(), Some(&check.check));
        } else {
            assert!(failure.text.contains("[REDACTED]"));
            assert!(store.review_check(&review)?.is_none());
        }
        store.from_evidence(
            failure.id,
            ievolve_store::memory::Draft {
                topic: "Checkout".into(),
                text: marked_output(),
                scope: "cart.rs".into(),
                cues: vec![],
            },
            &c.key,
        )?;
        assert!(store.offer_pack(review.id, &"c".repeat(64))?);
        drop(store);
        let reopened = access.project_store(&root)?;
        let entries = reopened.entries()?;
        let proposals = reopened.pack_proposals()?;
        assert_eq!(proposals.len(), 1);
        assert_eq!(entries.len(), 1);
        assert!(entries[0].draft.text.contains("[REDACTED]"));
        for export in [
            serde_json::to_string(&entries)?,
            serde_json::to_string(&proposals)?,
            serde_json::to_string(&reopened.reviews()?)?,
        ] {
            assert_scrubbed(&export);
        }
    }
    access.set_collection(&root, false)?;
    c.input("after", Kind::Goal)?;
    let all = access.evidence(&root, None)?;
    assert_eq!(
        all.iter().map(|e| e.kind).collect::<Vec<_>>(),
        [
            Kind::Paste,
            Kind::Paste,
            Kind::Paste,
            Kind::Correction,
            Kind::Refusal,
            Kind::Check,
            Kind::Repair
        ]
    );
    assert!(
        all.iter()
            .all(|e| e.sequence == 7 && !e.text.contains(FAKE))
    );
    assert_scrubbed(&serde_json::to_string(&all)?);
    assert!(all[3].important && all[6].important);
    assert!(all[4].text.contains("private fixture") && all[4].text.contains("remove temp"));
    assert!(all[6].text.contains("wrong sum") && all[6].text.contains("4 passed"));
    Ok(())
}
#[tokio::test]
async fn replay_opt_in_and_verify_collection_does_not_change_the_request() -> Result {
    use ievolve_model::{Recording, openai::response_body};
    let recording = Recording::load(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/evidence.json"),
    )?;
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("cart");
    fs::create_dir(&root)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault.clone()).for_recording(&recording);
    access.set(&root, true)?;
    struct Accept;
    impl User for Accept {
        fn interactive(&self) -> bool {
            true
        }
        fn approve(
            &self,
            event: &AgentEvent,
            _: crate::Offer<'_>,
        ) -> std::result::Result<Option<crate::ApprovalReply>, RunError> {
            assert!(
                matches!(event,AgentEvent::ApprovalRequested{request,effects} if request==crate::EVIDENCE_NOTICE && effects.is_empty())
            );
            Ok(Some(crate::ApprovalReply::Once))
        }
    }
    super::interface::replay_responses(&server, &recording).await;
    let goal = "Reply only with the identifier totalCents. Do not use tools.";
    let options = crate::SessionOptions {
        id: None,
        mode: crate::PermissionMode::ReadOnly,
        writes: crate::Writes::Disabled,
        limits: crate::DEFAULT_LIMITS,
        record: None,
        checks: vec![],
        remove_checks: vec![],
        plan: false,
        approve_plan: false,
        user: Some(&Accept),
    };
    let mut output = String::new();
    access
        .run(&root, goal, options, |event| {
            if let AgentEvent::Text(text) = event {
                output.push_str(&text)
            }
            Ok(())
        })
        .await?;
    assert_eq!(output, "totalCents");
    let requests = server.received_requests().await.ok_or("no requests")?;
    assert_eq!(requests.len(), recording.turns.len());
    for (request, turn) in requests.iter().zip(&recording.turns) {
        assert!(request.body == response_body(&turn.request)?);
    }
    let fresh = temporary(temp.path(), &server, vault);
    assert!(fresh.collecting(&root)?);
    assert_eq!(fresh.evidence(&root, Some("Cents"))?[0].text, goal);
    fresh.set_collection(&root, false)?;
    assert!(!access.collecting(&root)?);
    let other = temp.path().join("other");
    fs::create_dir(&other)?;
    assert!(fresh.evidence(&other, None)?.is_empty());
    Ok(())
}
