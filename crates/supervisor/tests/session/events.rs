use std::{sync::Barrier, thread};

use ievolve_core::AgentEvent;

use super::{A, BODY, Effect, Session, Store, Test, ToolOutput, Vault, code, command, request};

#[test]
fn both_builds_can_resume_a_journal_with_learning_metadata() -> Test {
    use ievolve_core::{Check, CheckResult, Verdict};
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    session.pin_packs(vec![])?;
    drop(session);

    // A fixed wire fixture exercises the reader even without the writer feature.
    let append = |record: serde_json::Value| -> Test {
        let mut store = Store::open_in(root, &vault)?;
        store.journal(&id)?.append(&serde_json::to_vec(&record)?)?;
        Ok(())
    };
    let digest = [7u8; 32];
    append(serde_json::json!({"Checkpoint": {"snapshot": A, "goal": [42, digest]}}))?;
    let mut session = Session::open(root, &vault, Some(&id))?;
    session.record_event(&AgentEvent::Checkpoint { message: 1 })?;
    let result = CheckResult {
        evidence: None,
        check: Check {
            shell: ievolve_core::CheckShell::PosixSh,
            requirement: "Tests".into(),
            command: "make test".into(),
        },
        started_ms: 1,
        duration_ms: 1,
        verdict: Verdict::Passed,
        output: String::new(),
    };
    session.add_project_checks(std::slice::from_ref(&result.check))?;
    session.record_event(&AgentEvent::Acceptance(session.checks().to_vec()))?;
    session.snapshot_taken(super::B)?;
    session.record_check(&result)?;
    session.record_event(&AgentEvent::Checked(result.clone()))?;
    session.record_event(&AgentEvent::Summary {
        changed: vec!["code".into()],
        checks: vec![result],
        verdict: Verdict::Passed,
    })?;
    drop(session);
    append(serde_json::json!({"VerifiedTask": {"message": 1, "snapshot": super::B}}))?;

    let mut session = Session::open(root, &vault, Some(&id))?;
    assert!(session.pack_pins().is_none());
    assert_eq!(session.undo_target(1)?, (A.into(), super::B.into()));
    assert_eq!(session.last_sequence(), 4);
    assert_eq!(session.checkpoint(super::B)?, 2);
    #[cfg(feature = "learning")]
    {
        let task = Session::verified_task(root, &vault, &id, 1)?;
        assert_eq!((task.goal_id, task.goal_sha), (42, digest));
    }
    Ok(())
}

#[test]
fn concurrent_watchers_catch_up_from_exclusive_per_session_cursors() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    let watch = |after| Session::events(root, &vault, &id, after);
    assert!(watch(0)?.is_empty());
    assert_eq!(code(watch(1)).as_deref(), Some("invalid_cursor"));
    let events = (1..=12)
        .map(|n| (n, AgentEvent::Text(format!("line {n}"))))
        .collect::<Vec<_>>();
    assert_eq!(session.record_event(&events[0].1)?, 1);
    let barrier = Barrier::new(3);
    thread::scope(|scope| -> Test {
        let start = || {
            barrier.wait();
            watch(0)
        };
        let a = scope.spawn(start);
        let b = scope.spawn(start);
        barrier.wait();
        for (n, event) in &events[1..] {
            assert_eq!(session.record_event(event)?, *n);
        }
        for handle in [a, b] {
            let mut prefix = handle.join().map_err(|_| "watcher panicked")??;
            let tail = prefix.last().ok_or("missing committed event")?.0;
            prefix.extend(watch(tail)?);
            assert_eq!(prefix, events);
        }
        Ok(())
    })?;
    assert_eq!(watch(3)?, events[3..]);
    assert!(watch(12)?.is_empty());
    assert_eq!(code(watch(u64::MAX)).as_deref(), Some("invalid_cursor"));
    let other = Session::open(root, &vault, None)?;
    assert!(Session::events(root, &vault, other.id(), 0)?.is_empty());
    assert!(Session::events(&root.join("other"), &vault, &id, 0).is_err());
    assert!(!root.join("other").exists());
    Ok(())
}

#[test]
fn encrypted_events_survive_restart_and_undo_without_changing_pending_work_or_wire_history() -> Test
{
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    let first = AgentEvent::Text("private provisional output".into());
    let approval = AgentEvent::ApprovalRequested {
        request: "private approval".into(),
        effects: vec![Effect::Unknown],
    };
    let last = AgentEvent::Unknown {
        protocol: "test".into(),
        payload: "raw".into(),
    };
    session.checkpoint(A)?;
    session.sent(&request()?, BODY)?;
    assert_eq!(session.record_event(&first)?, 1);
    assert_eq!(session.record_event(&AgentEvent::Discarded)?, 2);
    session.completed(&[])?;
    session.command_started(&command("s", "shell")?)?;
    assert_eq!(session.record_event(&approval)?, 3);
    drop(session);
    let mut session = Session::open(root, &vault, Some(&id))?;
    assert_eq!(session.pending_baseline(), Some(A));
    assert!(session.history().is_err());
    assert_eq!(
        Session::events(root, &vault, &id, 2)?,
        [(3, approval.clone())]
    );
    let output = ToolOutput {
        image: None,
        ok: true,
        output: "done".into(),
    };
    session.command_finished("s", &output)?;
    session.read_started(&command("r", "read")?)?;
    assert_eq!(session.record_event(&first)?, 4);
    assert_eq!(session.pending_reads().len(), 1);
    session.read_finished("r", &output)?;
    assert_eq!(session.unreported().len(), 2);
    assert_eq!(session.history()?.ok_or("request")?.items, request()?.items);
    session.rewind(1)?;
    assert!(session.history()?.is_none());
    drop(session);
    let mut session = Session::open(root, &vault, Some(&id))?;
    assert_eq!(session.record_event(&last)?, 5);
    assert_eq!(
        Session::events(root, &vault, &id, 0)?,
        [
            (1, first.clone()),
            (2, AgentEvent::Discarded),
            (3, approval),
            (4, first),
            (5, last),
        ]
    );
    assert_eq!(Session::observe(root, &vault, &id)?, [BODY]);
    let encrypted = std::fs::read(root.join("sessions").join(format!("{id}.log")))?;
    for value in ["private provisional output", "private approval"] {
        assert!(
            !encrypted
                .windows(value.len())
                .any(|b| b == value.as_bytes())
        );
    }
    Ok(())
}

#[test]
fn authenticated_duplicate_or_skipped_sequences_fail_closed_on_replay() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let root = dir.path();
    for sequence in [0, 1, 3, u64::MAX] {
        let mut session = Session::open(root, &vault, None)?;
        let id = session.id().to_owned();
        session.record_event(&AgentEvent::Discarded)?;
        drop(session);
        let mut store = Store::open_in(root, &vault)?;
        let invalid = serde_json::json!({"Event":{"sequence":sequence,"event":"Discarded"}});
        store.journal(&id)?.append(&serde_json::to_vec(&invalid)?)?;
        drop(store);
        assert!(Session::events(root, &vault, &id, 1).is_err());
        assert!(Session::open(root, &vault, Some(&id)).is_err());
    }
    Ok(())
}

#[test]
fn failed_event_serialization_does_not_advance_the_cursor() -> Test {
    #[cfg(windows)]
    let invalid = {
        use std::os::windows::ffi::OsStringExt;
        std::ffi::OsString::from_wide(&[0xd800])
    };
    #[cfg(unix)]
    let invalid = {
        use std::os::unix::ffi::OsStringExt;
        std::ffi::OsString::from_vec(vec![0xff])
    };
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let mut session = Session::open(dir.path(), &vault, None)?;
    let event = AgentEvent::ApprovalRequested {
        request: "invalid path".into(),
        effects: vec![Effect::Read(invalid.into())],
    };
    assert!(session.record_event(&event).is_err());
    assert_eq!(session.record_event(&AgentEvent::Discarded)?, 1);
    assert_eq!(
        Session::events(dir.path(), &vault, session.id(), 0)?,
        [(1, AgentEvent::Discarded)]
    );
    Ok(())
}
