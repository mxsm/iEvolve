use super::*;
use ievolve_core::{Effect, RunError};

const ORIGINAL: &str = "threshold=3\r\n";
const PROPOSED: &str = "threshold=7\r\n";
const CONCURRENT: &str = "threshold=9\r\n";

enum Decision {
    Refuse,
    ApproveAfterEdit,
    Cancel,
}

struct Reviewer<'a> {
    path: &'a Path,
    decision: Decision,
}

impl crate::User for Reviewer<'_> {
    fn wants_line_stats(&self) -> bool {
        true
    }

    fn line_stats(&self, _: usize, _: Vec<crate::LineStats>) {
        panic!("the proposal never reached publication")
    }

    fn approve(
        &self,
        event: &AgentEvent,
        offer: crate::Offer<'_>,
    ) -> std::result::Result<Option<crate::ApprovalReply>, RunError> {
        let Some(preview) = offer.preview else {
            panic!("missing replacement preview")
        };
        assert_eq!(preview.path, "code");
        assert_eq!(preview.before.as_deref(), Some(ORIGINAL));
        assert_eq!(preview.after, PROPOSED);
        let AgentEvent::ApprovalRequested { request, effects } = event else {
            return Err(RunError {
                code: "unexpected_prompt".into(),
            });
        };
        assert_eq!(effects.as_slice(), [Effect::Write("code".into())]);
        assert!(request.contains(&format!("Before Some({ORIGINAL:?})")));
        assert!(request.contains(&format!("After {PROPOSED:?}")));
        let error = |_| RunError {
            code: "fixture_io".into(),
        };
        assert_eq!(fs::read(self.path).map_err(error)?, ORIGINAL.as_bytes());
        match self.decision {
            Decision::Refuse => Ok(Some(crate::ApprovalReply::Refuse(Some(
                "keep the original".into(),
            )))),
            Decision::Cancel => Ok(None),
            Decision::ApproveAfterEdit => {
                // A concurrent edit of the same size invalidates this approval.
                fs::write(self.path, CONCURRENT).map_err(error)?;
                Ok(Some(crate::ApprovalReply::Once))
            }
        }
    }
}

async fn review(decision: Decision, expected: &str) -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir(&root)?;
    let path = root.join("code");
    fs::write(&path, ORIGINAL)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    access.set_collection(&root, true)?;
    mock(
        &server,
        json!([call(
            "draft",
            "delegate_edit",
            json!({"task":"Change the threshold."})
        )]),
    )
    .await;
    mock(&server, json!([call("r", "read", json!({"path":"code"}))])).await;
    mock(
        &server,
        json!([call(
            "e",
            "edit",
            json!({"path":"code","old_string":"threshold=3","new_string":"threshold=7"})
        )]),
    )
    .await;
    complete(&server).await;
    complete(&server).await;
    let reviewer = Reviewer {
        path: &path,
        decision,
    };
    let task = SessionOptions {
        mode: PermissionMode::Ask,
        user: Some(&reviewer),
        ..options()
    };
    let mut events = vec![];
    access
        .run(&root, "delegate the change", task, |event| {
            events.push(event);
            Ok(())
        })
        .await?;
    assert_eq!(fs::read(&path)?, expected.as_bytes());
    let evidence = access.evidence(&root, None)?;
    let refusals = evidence
        .iter()
        .filter(|entry| entry.kind == crate::evidence::Kind::Refusal)
        .collect::<Vec<_>>();
    if matches!(reviewer.decision, Decision::Refuse) {
        assert_eq!(refusals.len(), 1);
        assert!(refusals[0].text.contains("keep the original"));
        assert!(!refusals[0].text.contains("preview"));
    } else {
        assert!(refusals.is_empty());
    }
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, AgentEvent::ApprovalRequested { .. }))
            .count(),
        1
    );
    assert!(events.contains(&AgentEvent::ToolFinished {
        id: "draft".into(),
        ok: false,
    }));
    let Some(AgentEvent::Session { id }) = events.first() else {
        return Err("missing session".into());
    };
    let replay = access.events(&root, id, 0)?;
    assert!(events.iter().eq(replay.iter().map(|u| &u.event)));
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, AgentEvent::Checked(_)))
    );
    let sent = server.received_requests().await.ok_or("missing requests")?;
    assert_eq!(sent.len(), 5);
    let last = std::str::from_utf8(&sent[4].body)?;
    assert!(last.contains("refused or stale"));
    Ok(())
}

#[tokio::test]
#[ignore = "requires the real sandbox for delegated edits"]
async fn refusing_the_displayed_proposal_keeps_the_original_file() -> Result {
    review(Decision::Refuse, ORIGINAL).await
}

#[tokio::test]
#[ignore = "requires the real sandbox for delegated edits"]
async fn cancelling_the_preview_neither_writes_nor_records_a_refusal() -> Result {
    review(Decision::Cancel, ORIGINAL).await
}

#[tokio::test]
#[ignore = "requires the real sandbox for delegated edits"]
async fn approval_does_not_overwrite_an_edit_made_at_the_prompt() -> Result {
    review(Decision::ApproveAfterEdit, CONCURRENT).await
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "requires the real sandbox for delegated edits"]
async fn partial_publication_keeps_the_first_file_claimed_and_undoable() -> Result {
    use std::os::windows::fs::OpenOptionsExt;

    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir(&root)?;
    fs::write(root.join("code"), "original")?;
    fs::write(root.join("locked"), "unchanged")?;
    // Allow reads and snapshots, but prevent the second atomic replacement.
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(root.join("locked"))?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    mock(
        &server,
        json!([
            call("first", "delegate_edit", json!({"task":"Edit both files"})),
            call("second", "delegate_edit", json!({"task":"Replace code"}))
        ]),
    )
    .await;
    for version in ["first", "second"] {
        let mut reads = vec![call("r", "read", json!({"path":"code"}))];
        let mut writes = vec![call("w", "write", json!({"path":"code","content":version}))];
        if version == "first" {
            reads.push(call("r2", "read", json!({"path":"locked"})));
            writes.push(call(
                "w2",
                "write",
                json!({"path":"locked","content":"new"}),
            ));
        }
        mock(&server, json!(reads)).await;
        mock(&server, json!(writes)).await;
        complete(&server).await;
    }
    complete(&server).await;
    let mut events = vec![];
    let progress = super::verification::Progress::default();
    access
        .run(
            &root,
            "delegate edits",
            SessionOptions {
                user: Some(&progress),
                ..options()
            },
            |event| {
                events.push(event);
                Ok(())
            },
        )
        .await?;
    assert_eq!(
        progress.stats.into_inner()?,
        [(
            1,
            vec![crate::LineStats {
                path: "code".into(),
                added: 1,
                removed: 1
            }]
        )]
    );
    drop(lock);
    assert_eq!(fs::read_to_string(root.join("locked"))?, "unchanged");
    assert_eq!(fs::read_to_string(root.join("code"))?, "first");
    for id in ["first", "second"] {
        assert!(events.contains(&AgentEvent::ToolFinished {
            id: id.into(),
            ok: false,
        }));
    }
    let sent = server.received_requests().await.ok_or("requests")?;
    let reply = std::str::from_utf8(&sent.last().ok_or("final")?.body)?;
    assert!(reply.contains("conflict"));
    let Some(AgentEvent::Session { id }) = events.first() else {
        return Err("missing session".into());
    };
    access.undo(&root, id, 1)?;
    assert_eq!(fs::read_to_string(root.join("code"))?, "original");
    assert_eq!(fs::read_to_string(root.join("locked"))?, "unchanged");
    Ok(())
}
