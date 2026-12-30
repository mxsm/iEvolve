//! A missing sandbox must never turn a file approval into command authority.
use super::*;
use crate::{ApprovalReply, Control, Offer, SessionApprovals, approvals::Action};
use ievolve_core::{Check, CheckShell, Effect, RunError, Verdict};
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Reply {
    Session,
    Refuse,
    Race,
    Cancel,
    Unattended,
    InvalidBatch,
    Unexpected,
}

struct Reviewer<'a> {
    file: &'a Path,
    reply: Reply,
    prompts: AtomicUsize,
}

impl crate::User for Reviewer<'_> {
    fn interactive(&self) -> bool {
        self.reply != Reply::Unattended
    }

    fn approve(
        &self,
        event: &AgentEvent,
        offer: Offer<'_>,
    ) -> std::result::Result<Option<ApprovalReply>, RunError> {
        assert!(offer.file_only);
        assert!(!offer.session, "a file-only grant must be single use");
        let Some(preview) = offer.preview else {
            panic!("unexpected non-file prompt {event:?}")
        };
        let n = self.prompts.fetch_add(1, Ordering::SeqCst);
        let (path, before, after) = match n {
            0 => ("code", Some("one\r\n"), "two\r\n"),
            1 => ("code", Some("two\r\n"), "three\r\n"),
            2 => ("note", None, "reviewed"),
            _ => panic!("unexpected file review"),
        };
        assert_eq!(preview.path, path);
        assert_eq!(preview.before.as_deref(), before);
        assert_eq!(preview.after, after);
        assert!(
            matches!(event, AgentEvent::ApprovalRequested { effects, .. }
            if effects.as_slice() == [Effect::Write(path.into())])
        );
        Ok(match self.reply {
            // Even a controller that ignores offer.session cannot create a grant.
            Reply::Session => Some(ApprovalReply::Session),
            Reply::Cancel => None,
            Reply::Refuse => Some(ApprovalReply::Refuse(None)),
            Reply::Race => {
                fs::write(self.file, "new\r\n").map_err(|_| RunError {
                    code: "fixture_io".into(),
                })?;
                Some(ApprovalReply::Once)
            }
            Reply::Unattended | Reply::InvalidBatch | Reply::Unexpected => {
                panic!("edit must be refused before review")
            }
        })
    }
}

async fn exercise(mode: PermissionMode, plan: bool, reply: Reply, expected: &str) -> Result {
    run(mode, plan, reply, expected, true).await
}

async fn run(
    mode: PermissionMode,
    plan: bool,
    reply: Reply,
    expected: &str,
    disable_probe: bool,
) -> Result {
    let temp = crate::toolchains::tool_fixture()?;
    let root = temp.path().join("project");
    fs::create_dir_all(root.join("deploy"))?;
    let file = root.join("code");
    fs::write(&file, "one\r\n")?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    access.set_collection(&root, false)?;
    let approved = reply == Reply::Session;
    mock(
        &server,
        json!([call("read1", "read", json!({"path":"code"}))]),
    )
    .await;
    let mut edits = vec![call(
        "edit1",
        "edit",
        json!({"path":"code","old_string":"one","new_string":"two"}),
    )];
    if reply == Reply::InvalidBatch {
        edits.push(call(
            "masked",
            "write",
            json!({"path":"hidden","content":"[REDACTED]"}),
        ));
    }
    mock(&server, json!(edits)).await;
    if approved {
        mock(
            &server,
            json!([call("read2", "read", json!({"path":"code"}))]),
        )
        .await;
        mock(
            &server,
            json!([
                call(
                    "edit2",
                    "write",
                    json!({"path":"code","content":"three\r\n"})
                ),
                call(
                    "create",
                    "write",
                    json!({"path":"note","content":"reviewed"})
                ),
                call(
                    "protected",
                    "write",
                    json!({"path":"deploy/new","content":"bad"})
                ),
                call(
                    "config",
                    "write",
                    json!({"path":"ievolve-checks.json","content":"[]"})
                ),
                call(
                    "foreground",
                    "shell",
                    json!({"command":"exit 0","background":false})
                ),
                call(
                    "background",
                    "shell",
                    json!({"command":"exit 0","background":true})
                ),
                call("suite", "run_check", json!({"command":"exit 0"}))
            ]),
        )
        .await;
    }
    complete(&server).await;
    let reviewer = Reviewer {
        file: &file,
        reply,
        prompts: AtomicUsize::new(0),
    };
    let options = SessionOptions {
        mode,
        plan,
        user: Some(&reviewer),
        checks: vec![Check {
            shell: CheckShell::native(),
            requirement: "Required".into(),
            command: "exit 0".into(),
        }],
        ..options()
    };
    let grants = SessionApprovals::default();
    let mut control = Control::default().with_approvals(grants.clone());
    control.no_command_sandbox = disable_probe;
    #[cfg(windows)]
    if !disable_probe {
        let tool = temp.path().join("original-tool");
        fs::create_dir(&tool)?;
        access.set_sandbox_tools(&root, &[tool.to_string_lossy().into_owned()])?;
        fs::rename(&tool, temp.path().join("previous"))?;
        fs::create_dir(&tool)?;
    }
    let mut events = vec![];
    let outcome = access
        .run_numbered(&root, "Review text changes", options, control, |update| {
            if matches!(update.event, AgentEvent::Checkpoint { .. }) {
                grants.allow(Action::Edit {
                    path: "code".into(),
                });
            }
            events.push(update.event);
            Ok(())
        })
        .await;
    let prompts = match reply {
        Reply::Session => 3,
        Reply::Refuse | Reply::Cancel | Reply::Race => 1,
        _ => 0,
    };
    assert_eq!(
        reviewer.prompts.load(Ordering::SeqCst),
        prompts,
        "{outcome:?} {events:?}"
    );
    assert_eq!(fs::read_to_string(&file)?, expected);
    assert_eq!(root.join("note").exists(), approved);
    if reply == Reply::InvalidBatch {
        assert!(outcome.is_err());
        assert!(!root.join("hidden").exists());
        assert!(!events.iter().any(
            |e| matches!(e, AgentEvent::ToolStarted { id, .. } if id == "edit1" || id == "masked")
        ));
        return Ok(());
    }
    assert!(events.contains(&AgentEvent::ToolFinished {
        id: "edit1".into(),
        ok: approved
    }));
    if !approved {
        outcome?;
        assert!(!events.iter().any(|e| matches!(e, AgentEvent::Checked(_))));
        return Ok(());
    }
    assert!(
        matches!(&outcome, Err(e) if e.code == "not_verified"),
        "{outcome:?}"
    );
    for id in [
        "edit2",
        "create",
        "protected",
        "config",
        "foreground",
        "background",
        "suite",
    ] {
        assert!(
            events.contains(&AgentEvent::ToolFinished {
                id: id.into(),
                ok: matches!(id, "edit2" | "create")
            }),
            "{id}"
        );
    }
    let attempts = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Timing(t) if matches!(t.work, ievolve_core::Work::Verification { .. }) => {
                Some(t.outcome)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(attempts, [ievolve_core::TimingOutcome::Skipped]);
    assert!(grants.list().is_empty());
    for path in ["deploy/new", "ievolve-checks.json"] {
        assert!(!root.join(path).exists(), "{path}");
    }
    assert!(
        matches!(events.last(), Some(AgentEvent::Summary { checks, verdict: Verdict::NotVerified, .. })
        if checks.len() == 1 && checks[0].output.contains(if disable_probe { "sandbox_unavailable" } else { "sandbox_tools_changed" })
        && checks[0].verdict == Verdict::NotVerified && checks[0].evidence.is_none()
        && checks[0].duration_ms == 0)
    );
    let Some(AgentEvent::Session { id }) = events.first() else {
        return Err("missing session".into());
    };
    access.undo(&root, id, 1)?;
    assert_eq!(fs::read_to_string(&file)?, "one\r\n");
    assert!(!root.join("note").exists());
    Ok(())
}

#[tokio::test]
async fn a_masked_proposal_invalidates_the_batch_before_any_approval() -> Result {
    exercise(PermissionMode::Ask, false, Reply::InvalidBatch, "one\r\n").await
}

#[tokio::test]
async fn ask_can_approve_one_text_edit_at_a_time_but_cannot_run_checks() -> Result {
    exercise(PermissionMode::Ask, false, Reply::Session, "three\r\n").await
}

#[tokio::test]
async fn a_refusal_cancellation_or_changed_destination_blocks_the_edit() -> Result {
    for (reply, expected) in [
        (Reply::Refuse, "one\r\n"),
        (Reply::Cancel, "one\r\n"),
        (Reply::Race, "new\r\n"),
    ] {
        exercise(PermissionMode::Ask, false, reply, expected).await?;
    }
    Ok(())
}

#[tokio::test]
async fn planning_read_only_auto_and_unattended_runs_cannot_use_file_review() -> Result {
    for (mode, plan, reply) in [
        (PermissionMode::Ask, true, Reply::Unexpected),
        (PermissionMode::ReadOnly, false, Reply::Unexpected),
        (PermissionMode::Auto, false, Reply::Unexpected),
        (PermissionMode::Ask, false, Reply::Unattended),
    ] {
        exercise(mode, plan, reply, "one\r\n").await?;
    }
    Ok(())
}

#[cfg(windows)]
#[tokio::test]
async fn a_stale_native_tool_grant_allows_review_but_cannot_run_a_command() -> Result {
    run(
        PermissionMode::Ask,
        false,
        Reply::Session,
        "three\r\n",
        false,
    )
    .await
}

#[tokio::test]
async fn pause_during_file_approval_settles_the_journal_and_discards_late_answers() -> Result {
    use crate::PauseState;

    struct PauseAtApproval(Control, ApprovalReply);
    impl crate::User for PauseAtApproval {
        fn interactive(&self) -> bool {
            true
        }
        fn approve(
            &self,
            _: &AgentEvent,
            offer: Offer<'_>,
        ) -> std::result::Result<Option<ApprovalReply>, RunError> {
            assert_eq!(offer.preview.map(|p| p.path.as_str()), Some("note"));
            let PauseState::Running(token) = self.0.pause_state() else {
                panic!("missing native task")
            };
            assert!(self.0.request_pause(token));
            Ok(Some(self.1.clone()))
        }
    }

    for answer in [
        ApprovalReply::Session,
        ApprovalReply::Refuse(Some("late".into())),
    ] {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        fs::create_dir(&root)?;
        let server = MockServer::start().await;
        let vault = Arc::new(FakeStore::default());
        vault.save(NAME, &FAKE.into())?;
        let access = temporary(temp.path(), &server, vault);
        access.set(&root, true)?;
        access.set_collection(&root, false)?;
        mock(
            &server,
            json!([
                call("one", "write", json!({"path":"note","content":"first"})),
                call("two", "write", json!({"path":"next","content":"second"}))
            ]),
        )
        .await;
        complete(&server).await;
        let grants = SessionApprovals::default();
        let mut control = Control::default().with_approvals(grants.clone());
        control.no_command_sandbox = true;
        let reviewer = PauseAtApproval(control.clone(), answer);
        let opts = SessionOptions {
            mode: PermissionMode::Ask,
            user: Some(&reviewer),
            ..options()
        };
        let mut events = vec![];
        access
            .run_numbered(
                &root,
                "Review both files",
                opts,
                control.clone(),
                |update| {
                    if update.event == AgentEvent::Paused {
                        let PauseState::Paused(token) = control.pause_state() else {
                            panic!("missing pause")
                        };
                        assert!(control.resume_paused(token));
                    }
                    events.push(update.event);
                    Ok(())
                },
            )
            .await?;
        assert!(!root.join("note").exists() && !root.join("next").exists());
        assert!(grants.list().is_empty());
        assert!(events.contains(&AgentEvent::Resumed));
        assert!(events.contains(&AgentEvent::ToolSkipped {
            id: "two".into(),
            name: "write".into()
        }));
        let Some(AgentEvent::Session { id }) = events.first() else {
            return Err("missing session".into());
        };
        let replay = access.events(&root, id, 0)?;
        assert!(events.iter().eq(replay.iter().map(|u| &u.event)));
        assert!(
            !access
                .evidence(&root, None)?
                .iter()
                .any(|entry| entry.kind == crate::evidence::Kind::Refusal)
        );
        let sent = server.received_requests().await.ok_or("requests")?;
        assert_eq!(sent.len(), 2);
        let body = std::str::from_utf8(&sent[1].body)?;
        assert_eq!(body.matches("skipped_paused").count(), 2);
    }
    Ok(())
}
