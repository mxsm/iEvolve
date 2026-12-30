use ievolve_core::{AgentEvent, Check, CheckResult, Usage, Verdict};

use super::{
    A, B, BODY, Effect, ModelRequest, Session, Store, Test, ToolOutput, Vault, command, request,
};

fn usage(input: u64) -> AgentEvent {
    AgentEvent::Usage {
        tokens: Usage {
            input,
            output: 9,
            cached: 3,
            ..Default::default()
        },
        usd_micros: None,
    }
}

fn result(name: &str, verdict: Verdict) -> CheckResult {
    CheckResult {
        evidence: None,
        check: Check {
            shell: ievolve_core::CheckShell::PosixSh,
            requirement: name.into(),
            command: format!("check {name}"),
        },
        started_ms: 100,
        duration_ms: 10,
        verdict,
        output: "private check output".into(),
    }
}

fn segment() -> serde_json::Result<ModelRequest> {
    let mut next = request()?;
    next.items = vec![serde_json::from_str(
        r#"{ "type":"message", "content":"new\u0020segment", "extra":2.00 }"#,
    )?];
    Ok(next)
}

#[test]
fn segment_switch_is_durable_before_transport_and_preserves_the_original_wire_and_reply() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    let old = request()?;
    session.sent(&old, BODY)?;
    let reply = r#"{ "type": "message", "content":"private\u0020old reply", "n":1.00 }"#;
    session.completed(&[serde_json::from_str(reply)?])?;
    session.record_event(&usage(210_001))?;
    assert_eq!(session.last_input_tokens(), 210_001);
    let next = segment()?;
    let summary = "private local summary\n原任务仍然有效";
    session.start_segment(&next, summary)?;
    assert_eq!(session.last_input_tokens(), 0);
    assert!(session.completed(&[]).is_err());
    drop(session);
    let mut session = Session::open(root, &vault, Some(&id))?;
    assert_eq!(session.last_input_tokens(), 0);
    let restored = session.history()?.ok_or("missing segment")?;
    assert_eq!(serde_json::to_vec(&restored)?, serde_json::to_vec(&next)?);
    assert_eq!(Session::observe(root, &vault, &id)?, [BODY]);
    let original = Store::observe(root, &vault, &id)?;
    assert!(std::str::from_utf8(&original[1])?.contains(reply));
    let entry: serde_json::Value = serde_json::from_slice(&original[3])?;
    assert_eq!(entry["Segment"]["summary"], summary);
    let encrypted = std::fs::read(root.join("sessions").join(format!("{id}.log")))?;
    assert!(
        !encrypted
            .windows(summary.len())
            .any(|part| part == summary.as_bytes())
    );
    let body = serde_json::to_vec(&restored)?;
    session.sent(&restored, &body)?;
    session.completed(&[])?;
    session.record_event(&usage(300))?;
    drop(session);
    assert_eq!(Session::observe(root, &vault, &id)?, [BODY, &body]);
    assert_eq!(
        Session::open(root, &vault, Some(&id))?.last_input_tokens(),
        300
    );
    assert!(Store::observe(root, &vault, &id)?.starts_with(&original));
    Ok(())
}

#[test]
fn a_segment_cannot_bypass_pending_work_or_remove_refusals_checks_or_undelivered_results() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let mut session = Session::open(dir.path(), &vault, None)?;
    let id = session.id().to_owned();
    let next = segment()?;
    let check = result("Build", Verdict::Failed);
    let output = ToolOutput {
        image: None,
        ok: false,
        output: "not delivered".into(),
    };
    session.sent(&request()?, BODY)?;
    session.completed(&[])?;
    session.checkpoint(A)?;
    session.refuse(&[Effect::Unknown])?;
    session.update_checks(std::slice::from_ref(&check.check), &[])?;
    session.record_check(&check)?;
    session.start_plan()?;
    session.propose_plan("Review this proposal")?;
    session.read_started(&command("r", "read")?)?;
    assert!(session.start_segment(&next, "one").is_err());
    session.read_finished("r", &output)?;
    session.command_started(&command("s", "shell")?)?;
    assert!(session.start_segment(&next, "two").is_err());
    session.accept_unknown("s", &output)?;
    session.snapshot_taken(B)?;
    session.start_segment(&next, "three")?;
    drop(session);
    let mut session = Session::open(dir.path(), &vault, Some(&id))?;
    assert_eq!(session.pending_plan(), Some("Review this proposal"));
    assert_eq!(session.refusals(), [Effect::Unknown]);
    assert_eq!(session.unfinished(), ["Build"]);
    assert_eq!(session.checks(), [check.check]);
    assert_eq!(session.unreported().len(), 2);
    assert_eq!(session.uncertain_commands().len(), 1);
    assert!(session.command_started(&command("s", "shell")?).is_err());
    assert_eq!(session.undo_target(1)?, (A.into(), B.into()));
    session.rewind(1)?;
    assert_eq!(
        session.history()?.ok_or("missing prior request")?.items,
        request()?.items
    );
    assert_eq!(session.refusals(), [Effect::Unknown]);
    Ok(())
}

#[test]
fn branch_progress_tracks_plan_checks_paths_and_last_usage_at_each_checkpoint() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("source");
    let vault = Vault::default();
    let mut session = Session::open(&root, &vault, None)?;
    let id = session.id().to_owned();
    session.sent(&request()?, BODY)?;
    session.completed(&[])?;
    session.record_event(&AgentEvent::Plan(vec!["superseded".into()]))?;
    session.record_event(&AgentEvent::Plan(vec![
        "Update docs".into(),
        "Build".into(),
    ]))?;
    session.record_event(&AgentEvent::Summary {
        changed: vec!["b".into(), "a".into(), "a".into()],
        checks: vec![
            result("Build", Verdict::Failed),
            result("Tests", Verdict::NotVerified),
        ],
        verdict: Verdict::Failed,
    })?;
    session.record_event(&usage(8_000))?;
    session.record_event(&usage(10_000))?;
    session.checkpoint(A)?;
    session.start_segment(&segment()?, "Continue the task")?;
    assert_eq!(session.changed_files(), ["a", "b"]);
    assert_eq!(session.unfinished(), ["Update docs", "Build", "Tests"]);
    session.record_event(&AgentEvent::Checked(result("Build", Verdict::Passed)))?;
    // Legacy labels carry no requirement identity, even when the wording matches.
    assert_eq!(session.unfinished(), ["Update docs", "Build", "Tests"]);
    session.record_event(&AgentEvent::Summary {
        changed: vec!["c".into(), "a".into()],
        checks: vec![result("Tests", Verdict::Passed)],
        verdict: Verdict::Passed,
    })?;
    session.snapshot_taken(B)?;
    session.checkpoint(B)?;
    drop(session);

    let mut session = Session::open(&root, &vault, Some(&id))?;
    assert_eq!(session.changed_files(), ["a", "b", "c"]);
    assert_eq!(session.unfinished(), ["Update docs", "Build"]);
    assert_eq!(session.last_input_tokens(), 0);
    let child = session.fork_to(1, &dir.path().join("child"), &vault)?;
    session.rewind(1)?;
    drop(session);
    let restored = Session::open(&root, &vault, Some(&id))?;
    for branch in [child, restored] {
        assert_eq!(branch.changed_files(), ["a", "b"]);
        assert_eq!(branch.unfinished(), ["Update docs", "Build", "Tests"]);
        assert_eq!(branch.last_input_tokens(), 10_000);
        assert_eq!(branch.history()?.ok_or("request")?.items, request()?.items);
    }
    Ok(())
}

#[test]
fn last_input_item_count_excludes_outputs_and_round_trips_with_segment_checkpoints() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("source");
    let vault = Vault::default();
    let mut session = Session::open(&root, &vault, None)?;
    let id = session.id().to_owned();
    assert_eq!(session.last_input_items(), 0);
    session.sent(&request()?, BODY)?;
    session.completed(&[serde_json::from_str(
        r#"{"type":"message","content":"reply"}"#,
    )?])?;
    session.record_event(&usage(200_001))?;
    assert_eq!(session.last_input_items(), 1);
    assert_eq!(session.history()?.ok_or("request")?.items.len(), 2);
    session.checkpoint(A)?;
    session.start_segment(&segment()?, "new segment")?;
    assert_eq!(session.last_input_items(), 0);
    let mut next = segment()?;
    next.items.extend(request()?.items);
    session.sent(&next, &serde_json::to_vec(&next)?)?;
    drop(session);
    let mut session = Session::open(&root, &vault, Some(&id))?;
    assert_eq!(session.last_input_items(), 2);
    assert_eq!(session.last_input_tokens(), 0);
    let child = session.fork_to(1, &dir.path().join("fork"), &vault)?;
    session.rewind(1)?;
    for branch in [session, child] {
        assert_eq!(branch.last_input_items(), 1);
        assert_eq!(branch.last_input_tokens(), 200_001);
    }
    Ok(())
}

#[test]
fn restoring_a_checkpoint_does_not_reinstate_explicitly_removed_checks_as_tasks() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let mut session = Session::open(&dir.path().join("source"), &vault, None)?;
    let failed = result("Build", Verdict::Failed);
    session.update_checks(std::slice::from_ref(&failed.check), &[])?;
    session.record_check(&failed)?;
    assert_eq!(session.unfinished(), ["Build"]);
    session.checkpoint(A)?;
    session.update_checks(&[], &[failed.check.requirement])?;
    let child = session.fork_to(1, &dir.path().join("fork"), &vault)?;
    session.rewind(1)?;
    for branch in [session, child] {
        assert!(branch.checks().is_empty());
        assert!(branch.unfinished().is_empty());
    }
    Ok(())
}

#[test]
fn empty_summaries_and_incomplete_tool_pairs_cannot_replace_the_previous_context() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let mut session = Session::open(dir.path(), &vault, None)?;
    session.sent(&request()?, BODY)?;
    session.completed(&[])?;
    session.record_event(&usage(200_500))?;
    assert!(session.start_segment(&segment()?, "  ").is_err());
    let mut next = segment()?;
    next.items.push(serde_json::from_str(
        r#"{"type":"function_call","name":"read","call_id":"c","arguments":"{}"}"#,
    )?);
    assert!(session.start_segment(&next, "summary").is_err());
    assert_eq!(session.history()?.ok_or("request")?.items, request()?.items);
    assert_eq!(session.last_input_tokens(), 200_500);
    next.items.push(serde_json::from_str(
        r#"{"type":"function_call_output","call_id":"c","output":"text"}"#,
    )?);
    session.start_segment(&next, "summary")?;
    assert_eq!(session.history()?.ok_or("request")?.items, next.items);
    Ok(())
}

#[test]
fn a_shared_child_receipt_survives_restart_without_resizing_the_parent_context() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    let parent = usage(200_000);
    let child = usage(1200);
    assert_eq!(session.record_event(&parent)?, 1);
    assert_eq!(session.record_child_usage(&child)?, 2);
    assert!(
        session
            .record_child_usage(&AgentEvent::Text("unexpected".into()))
            .is_err()
    );
    assert_eq!(session.last_input_tokens(), 200_000);
    drop(session);
    let reopened = Session::open(root, &vault, Some(&id))?;
    assert_eq!(reopened.last_input_tokens(), 200_000);
    assert_eq!(
        Session::events(root, &vault, &id, 0)?,
        [(1, parent), (2, child)]
    );
    Ok(())
}
