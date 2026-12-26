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
