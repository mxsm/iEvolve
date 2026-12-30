use ievolve_supervisor::FileState::{Applied, Conflict, Unchanged};
use serde_json::{json, value::to_raw_value};
use sha2::{Digest, Sha256};

use super::{A, B, BODY, C, Session, Store, Test, ToolCall, ToolOutput, Vault, command, request};

fn call(id: &str, name: &str, args: serde_json::Value) -> serde_json::Result<ToolCall> {
    Ok(ToolCall {
        call_id: id.into(),
        name: name.into(),
        arguments: to_raw_value(&args)?,
    })
}

fn output(ok: bool) -> ToolOutput {
    ToolOutput {
        image: None,
        ok,
        output: "private tool output".into(),
    }
}

#[test]
fn proposal_intent_binds_each_file_and_call_across_restart_and_undo() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let mut session = Session::open(dir.path(), &vault, None)?;
    let id = session.id().to_owned();
    let edit = call(
        "proposal",
        "delegate_edit",
        json!({"task":"sensitive prompt"}),
    )?;
    let files: &[ievolve_supervisor::ProposalChange<'_>] = &[
        ("src/lib.rs", Some(b"sensitive before"), b"sensitive after"),
        ("empty", None, b""),
    ];
    assert!(session.proposal_started(&edit, files).is_err());
    session.checkpoint(A)?;
    session.snapshot_taken(B)?;
    session.proposal_started(&edit, files)?;
    session.snapshot_taken(C)?;
    drop(session);
    let mut session = Session::open(dir.path(), &vault, Some(&id))?;
    assert_eq!(session.pending_baseline(), Some(B));
    assert!(session.history().is_err());
    let pending = session.pending_proposal().ok_or("missing proposal")?;
    assert_eq!(pending.len(), 2);
    assert_eq!(pending[0].path(), "src/lib.rs");
    assert_eq!(pending[0].state(Some(b"sensitive before")), Unchanged);
    assert_eq!(pending[0].state(Some(b"sensitive after")), Applied);
    assert_eq!(pending[0].state(None), Conflict);
    assert_eq!(pending[1].state(None), Unchanged);
    assert_eq!(pending[1].state(Some(b"")), Applied);
    assert_eq!(pending[1].state(Some(b"other")), Conflict);
    for frame in Store::observe(dir.path(), &vault, &id)? {
        assert!(!std::str::from_utf8(&frame)?.contains("sensitive"));
    }
    session.command_finished("proposal", &output(true))?;
    assert!(session.pending_proposal().is_none());
    session.sent(&request()?, BODY)?;
    drop(session);
    let mut session = Session::open(dir.path(), &vault, Some(&id))?;
    assert_eq!(session.unverified_proposal_paths(), ["empty", "src/lib.rs"]);
    assert!(session.proposal_started(&edit, files).is_err());
    session.rewind(1)?;
    assert!(session.unverified_proposal_paths().is_empty());
    assert!(session.proposal_started(&edit, files).is_err());
    Ok(())
}

#[test]
fn partial_proposal_keeps_only_the_applied_files_pending_after_restart() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let mut session = Session::open(dir.path(), &vault, None)?;
    let id = session.id().to_owned();
    session.checkpoint(A)?;
    session.proposal_started(
        &call("p", "delegate_edit", json!({}))?,
        &[("b", None, b"1"), ("a", None, b"2")],
    )?;
    session.snapshot_taken(B)?;
    assert!(session.proposal_finished("p", &output(false), 3).is_err());
    assert!(session.proposal_finished("p", &output(true), 1).is_err());
    session.proposal_finished("p", &output(false), 1)?;
    drop(session);
    let reopened = Session::open(dir.path(), &vault, Some(&id))?;
    assert_eq!(reopened.unverified_proposal_paths(), ["b"]);
    Ok(())
}

#[test]
fn proposal_rejects_invalid_or_ambiguous_destinations_before_reserving_id() -> Test {
    let dir = tempfile::tempdir()?;
    let mut session = Session::open(dir.path(), &Vault::default(), None)?;
    let edit = call("p", "delegate_edit", json!({}))?;
    session.checkpoint(A)?;
    assert!(session.proposal_started(&edit, &[]).is_err());
    for path in ["../other", ".git/config", ".env", "a//b", "first"] {
        assert!(
            session
                .proposal_started(&edit, &[("first", None, b"one"), (path, None, b"two")])
                .is_err()
        );
    }
    assert!(
        session
            .proposal_started(&edit, &[("a", Some(b"same"), b"same")])
            .is_err()
    );
    assert!(
        session
            .proposal_started(&command("p", "write")?, &[("a", None, b"after")])
            .is_err()
    );
    session.proposal_started(&edit, &[("a", None, b"after")])?;
    session.command_finished("p", &output(false))?;
    assert!(session.unverified_proposal_paths().is_empty());
    Ok(())
}

#[test]
fn delayed_parent_verification_tracks_proposal_changes_at_each_checkpoint() -> Test {
    use ievolve_core::{AgentEvent, Check, CheckResult, Verdict};

    let dir = tempfile::tempdir()?;
    let mut session = Session::open(dir.path(), &Vault::default(), None)?;
    let receipt = CheckResult {
        evidence: None,
        check: Check {
            shell: ievolve_core::CheckShell::PosixSh,
            requirement: "works".into(),
            command: "cargo test".into(),
        },
        started_ms: 10,
        duration_ms: 1,
        verdict: Verdict::Passed,
        output: String::new(),
    };
    session.add_project_checks(std::slice::from_ref(&receipt.check))?;
    session.checkpoint(A)?;
    session.proposal_started(
        &call("p", "delegate_edit", json!({}))?,
        &[("src/x", None, b"x")],
    )?;
    session.snapshot_taken(B)?;
    session.command_finished("p", &output(true))?;
    session.checkpoint(B)?;
    session.record_event(&AgentEvent::Summary {
        changed: vec!["src/x".into()],
        checks: vec![],
        verdict: Verdict::NotVerified,
    })?;
    assert_eq!(session.unverified_proposal_paths(), ["src/x"]);
    assert_eq!(session.proposal_checkpoint("src/x"), Some(A));
    assert_eq!(session.proposal_checkpoint("other"), None);
    session.record_check(&receipt)?;
    assert_eq!(session.unverified_proposal_paths(), ["src/x"]);
    session.record_event(&AgentEvent::Summary {
        changed: vec!["src/x".into()],
        checks: vec![receipt],
        verdict: Verdict::Passed,
    })?;
    assert!(session.unverified_proposal_paths().is_empty());
    assert_eq!(session.proposal_checkpoint("src/x"), None);
    session.rewind(2)?;
    assert_eq!(session.unverified_proposal_paths(), ["src/x"]);
    assert_eq!(session.proposal_checkpoint("src/x"), Some(A));
    Ok(())
}

#[test]
fn interrupted_edits_preserve_only_path_and_hashes_and_the_original_snapshot() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    let edit = call(
        "change",
        "edit",
        json!({
            "path": "src/lib.rs",
            "old_string": "sensitive before",
            "new_string": "sensitive after"
        }),
    )?;
    let before = b"sensitive before\r\n";
    let after = b"sensitive after\r\n";
    assert_eq!(session.file_state(None), None);
    session.checkpoint(A)?;
    session.snapshot_taken(B)?;
    session.file_started(&edit, Some(before), after)?;
    session.snapshot_taken(C)?;
    drop(session);
    let mut session = Session::open(root, &vault, Some(&id))?;
    assert_eq!(session.latest_snapshot(), Some(C));
    assert_eq!(session.pending_baseline(), Some(B));
    assert_eq!(session.file_state(Some(after)), Some(Applied));
    assert_eq!(session.file_state(Some(before)), Some(Unchanged));
    assert_eq!(
        session.file_state(Some(b"sensitive after\n")),
        Some(Conflict)
    );
    assert_eq!(session.file_state(None), Some(Conflict));
    assert!(session.sent(&request()?, BODY).is_err());
    let pending = session.pending_command().ok_or("missing edit")?;
    assert_eq!(pending.call_id, "change");
    assert_eq!(
        serde_json::to_value(&pending.arguments)?,
        json!({"path":"src/lib.rs"})
    );
    let records = Store::observe(root, &vault, &id)?;
    let text = std::str::from_utf8(&records[2])?;
    assert!(!text.contains("sensitive"));
    let record: serde_json::Value = serde_json::from_str(text)?;
    assert_eq!(
        record["FileStarted"]["before"],
        json!(Sha256::digest(before).as_slice())
    );
    assert_eq!(
        record["FileStarted"]["after"],
        json!(Sha256::digest(after).as_slice())
    );
    session.command_finished("change", &output(true))?;
    assert!(session.pending_baseline().is_none());
    assert!(session.file_state(Some(after)).is_none());
    assert_eq!(session.unreported().len(), 1);
    assert_eq!(session.unreported()[0].0.name, "edit");
    Ok(())
}

#[test]
fn interrupted_creates_distinguish_missing_from_empty_and_never_infer_legacy_writes() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let mut session = Session::open(dir.path(), &vault, None)?;
    let id = session.id().to_owned();
    let write = call("new", "write", json!({"path":"empty","content":""}))?;
    session.file_started(&write, None, b"")?;
    drop(session);
    let mut session = Session::open(dir.path(), &vault, Some(&id))?;
    assert_eq!(session.file_state(None), Some(Unchanged));
    assert_eq!(session.file_state(Some(b"")), Some(Applied));
    assert_eq!(session.file_state(Some(b"other")), Some(Conflict));
    session.command_finished("new", &output(true))?;
    assert!(session.file_started(&write, None, b"").is_err());
    session.command_started(&command("legacy", "write")?)?;
    assert_eq!(session.file_state(None), None);
    assert_eq!(session.file_state(Some(b"")), None);
    Ok(())
}

#[test]
fn malformed_paths_and_other_tool_names_cannot_create_a_file_intent() -> Test {
    let dir = tempfile::tempdir()?;
    let mut session = Session::open(dir.path(), &Vault::default(), None)?;
    for path in [
        "",
        "/outside",
        "a/../file",
        "../file",
        "a/./b",
        "a//b",
        "C:/outside",
        ".Git/config",
        ".gitignore",
        ".env.local",
        "a/file:stream",
        "NUL",
        "a\0b",
        "[REDACTED]",
    ] {
        let write = call("x", "write", json!({"path":path,"content":"new"}))?;
        assert!(
            session.file_started(&write, None, b"new").is_err(),
            "{path}"
        );
    }
    for (name, args) in [
        ("edit", json!({})),
        ("write", json!({"path": 2})),
        ("shell", json!({"path":"x"})),
    ] {
        assert!(
            session
                .file_started(&call("x", name, args)?, None, b"new")
                .is_err()
        );
    }
    assert!(session.pending_command().is_none());
    session.file_started(
        &call("x", "write", json!({"path":"src/file","content":"new"}))?,
        None,
        b"new",
    )?;
    Ok(())
}

#[test]
fn parallel_reads_resume_in_start_order_and_only_the_matching_completion_can_resolve_them() -> Test
{
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let root = dir.path();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    session.checkpoint(A)?;
    session.sent(&request()?, BODY)?;
    session.completed(&[])?;
    let first = call("b", "read", json!({"path":"b"}))?;
    let second = call("c", "search", json!({"query":"term"}))?;
    let third = call("a", "read", json!({"path":"a"}))?;
    assert!(session.read_started(&command("x", "shell")?).is_err());
    session.read_started(&first)?;
    assert!(session.read_started(&first).is_err());
    session.read_started(&second)?;
    session.read_started(&third)?;
    assert!(session.command_finished("b", &output(true)).is_err());
    assert!(session.read_finished("unknown", &output(true)).is_err());
    session.read_finished("c", &output(false))?;
    drop(session);
    let mut session = Session::open(root, &vault, Some(&id))?;
    assert_eq!(
        serde_json::to_value(session.pending_reads())?,
        json!([first, third])
    );
    assert!(session.pending_command().is_none());
    assert!(session.history().is_err());
    assert!(session.sent(&request()?, BODY).is_err());
    assert!(session.checkpoint(B).is_err());
    assert!(session.rewind(1).is_err());
    assert!(session.command_started(&command("x", "shell")?).is_err());
    assert!(session.read_started(&second).is_err());
    assert!(session.read_finished("c", &output(false)).is_err());
    assert_eq!(session.unreported().len(), 1);
    assert_eq!(session.unreported()[0].1, output(false));
    session.read_finished("a", &output(true))?;
    assert!(session.history().is_err());
    session.read_finished("b", &output(true))?;
    assert!(session.history()?.is_some());
    assert!(session.command_started(&command("b", "shell")?).is_err());
    assert_eq!(
        session
            .unreported()
            .iter()
            .map(|(c, _)| c.call_id.as_str())
            .collect::<Vec<_>>(),
        ["c", "a", "b"]
    );
    assert_eq!(Session::observe(root, &vault, &id)?, [BODY]);
    session.sent(&request()?, BODY)?;
    drop(session);
    let session = Session::open(root, &vault, Some(&id))?;
    assert!(session.unreported().is_empty());
    assert!(session.pending_reads().is_empty());
    Ok(())
}

#[test]
fn uncertain_commands_remain_identifiable_across_sends_rewinds_and_restart() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let mut session = Session::open(dir.path(), &vault, None)?;
    let id = session.id().to_owned();
    let call = command("opaque", "shell")?;
    session.checkpoint(A)?;
    assert!(session.accept_unknown("opaque", &output(false)).is_err());
    session.command_started(&call)?;
    assert!(session.accept_unknown("wrong", &output(false)).is_err());
    session.accept_unknown("opaque", &output(false))?;
    assert_eq!(session.unreported().len(), 1);
    assert!(session.command_finished("opaque", &output(true)).is_err());
    session.sent(&request()?, BODY)?;
    session.rewind(1)?;
    drop(session);
    let mut session = Session::open(dir.path(), &vault, Some(&id))?;
    assert_eq!(
        serde_json::to_value(session.uncertain_commands())?,
        json!([call])
    );
    assert!(session.unreported().is_empty());
    assert!(session.command_started(&call).is_err());
    Ok(())
}

#[test]
fn commands_remember_background_and_unreported_results_across_restart_until_send_or_rewind() -> Test
{
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let mut session = Session::open(dir.path(), &vault, None)?;
    let id = session.id().to_owned();
    let fg = call("fg", "shell", json!({"command":"true","background":false}))?;
    session.checkpoint(A)?;
    session.command_started(&fg)?;
    assert!(!session.had_background());
    assert!(
        session
            .read_started(&call("x", "read", json!({"path":"x"}))?)
            .is_err()
    );
    session.snapshot_taken(B)?;
    assert_eq!(session.pending_baseline(), Some(A));
    session.command_finished("fg", &output(false))?;
    session.command_started(&command("bg", "shell")?)?;
    drop(session);
    let mut session = Session::open(dir.path(), &vault, Some(&id))?;
    assert!(session.had_background());
    assert_eq!(session.pending_baseline(), Some(B));
    assert_eq!(session.unreported().len(), 1);
    assert_eq!(session.unreported()[0].0.call_id, "fg");
    session.command_finished("bg", &output(true))?;
    assert_eq!(session.unreported().len(), 2);
    session.rewind(1)?;
    drop(session);
    let session = Session::open(dir.path(), &vault, Some(&id))?;
    assert!(session.had_background());
    assert!(session.unreported().is_empty());
    assert!(!Session::open(dir.path(), &vault, None)?.had_background());
    Ok(())
}

#[test]
fn only_one_lost_receipt_can_follow_a_durable_publication_prefix() -> Test {
    use ievolve_supervisor::PublicationIntent;
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let mut session = Session::open(dir.path(), &vault, None)?;
    let id = session.id().to_owned();
    session.checkpoint(A)?;
    let shell = call(
        "batch",
        "shell",
        json!({"command":"create","background":false}),
    )?;
    let intent = PublicationIntent::new(
        "batch",
        &[
            ("one", Some(b"old"), b"1"),
            ("two", None, b"2"),
            ("three", None, b"3"),
        ],
        false,
    )?;
    assert!(session.begin_publication(intent.clone()).is_err());
    session.command_started(&shell)?;
    session.begin_publication(intent.clone())?;
    assert!(session.begin_publication(intent).is_err());
    assert!(session.file_published("other", 0).is_err());
    assert!(session.file_published("batch", 1).is_err());
    session.file_published("batch", 0)?;
    assert!(session.file_published("batch", 0).is_err());
    assert!(session.command_finished("batch", &output(true)).is_err());
    assert!(
        session
            .proposal_finished("batch", &output(true), 3)
            .is_err()
    );
    drop(session);
    let mut session = Session::open(dir.path(), &vault, Some(&id))?;
    let batch = session.pending_publication().ok_or("intent missing")?;
    assert_eq!(batch.completed(), 1);
    let status = batch.inspect(|path| {
        Ok(match path {
            "one" => Some(b"1".to_vec()),
            "two" => Some(b"2".to_vec()),
            _ => None,
        })
    });
    assert_eq!(status.applied, ["one", "two"]);
    assert_eq!(status.pending, ["three"]);
    let conflict = batch.inspect(|path| {
        Ok(match path {
            "one" => Some(b"old".to_vec()),
            "three" => Some(b"3".to_vec()),
            _ => None,
        })
    });
    assert_eq!(conflict.conflicts, ["one", "three"]);
    assert!(
        session
            .reconcile_publication("batch", status.clone(), output(true))
            .is_err()
    );
    session.reconcile_publication("batch", status, output(false))?;
    assert_eq!(session.unverified_proposal_paths(), ["one", "two"]);
    drop(session);
    let session = Session::open(dir.path(), &vault, Some(&id))?;
    assert!(session.pending_command().is_none());
    assert_eq!(session.unverified_proposal_paths(), ["one", "two"]);
    assert_eq!(session.uncertain_commands().len(), 1);
    Ok(())
}
