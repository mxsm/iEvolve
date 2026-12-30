use ievolve_core::{AgentEvent, Check};

use super::{A, B, BODY, Effect, Session, Store, Test, ToolOutput, Vault, command, request};

#[test]
fn a_file_review_limit_survives_later_scopes_and_both_kinds_of_fork() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let mut parent = Session::open(&dir.path().join("source"), &vault, None)?;
    assert!(!parent.files_only());
    parent.checkpoint(A)?;
    parent.sent(&request()?, BODY)?;
    parent.completed(&[])?;
    parent.snapshot_taken(B)?;
    parent.desktop_scope(ievolve_supervisor::TaskScope {
        files_only: true,
        ..Default::default()
    })?;
    parent.desktop_scope(Default::default())?;
    assert!(parent.files_only());
    for (name, message) in [("fork", Some(1)), ("copy", None)] {
        let root = dir.path().join(name);
        let child = parent.copy_to(message, &root, &vault)?;
        let id = child.id().to_owned();
        drop(child);
        let reopened = Session::open(&root, &vault, Some(&id))?;
        assert!(reopened.files_only());
    }
    Ok(())
}

#[test]
fn forks_restore_the_selected_request_without_grants_or_unrelated_audit_entries() -> Test {
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("source");
    let target = dir.path().join("target");
    let vault = Vault::default();
    let mut parent = Session::open(&source, &vault, None)?;
    parent.checkpoint(A)?;
    parent.sent(&request()?, BODY)?;
    let reply = serde_json::from_str(r#"{ "type": "message", "content": "recorded\u0020reply" }"#)?;
    parent.completed(&[reply])?;
    let expected = parent.history()?.ok_or("missing conversation")?;
    parent.snapshot_taken(B)?;
    parent.checkpoint(B)?;
    parent.sent(&request()?, BODY)?;
    parent.completed(&[])?;
    parent.record_event(&AgentEvent::Text("future event".into()))?;
    parent.refuse(&[Effect::Write("deploy".into()), Effect::Unknown])?;
    parent.decline(&[Effect::Write("cart.js".into())])?;
    parent.start_plan()?;
    parent.propose_plan("future plan")?;
    let required = Check {
        shell: ievolve_core::CheckShell::PosixSh,
        requirement: "test".into(),
        command: "cargo test".into(),
    };
    let removed = Check {
        shell: ievolve_core::CheckShell::PosixSh,
        requirement: "build".into(),
        command: "cargo build".into(),
    };
    parent.add_project_checks(&[required.clone(), removed.clone()])?;
    parent.update_checks(&[], std::slice::from_ref(&removed.requirement))?;
    let opaque = command("opaque", "shell")?;
    parent.command_started(&opaque)?;
    assert!(parent.fork_to(2, &target, &vault).is_err());
    assert!(!target.exists());
    parent.accept_unknown(
        "opaque",
        &ToolOutput {
            image: None,
            ok: false,
            output: "later result".into(),
        },
    )?;
    parent.diverged()?;
    let original = Store::observe(&source, &vault, parent.id())?;
    assert!(parent.fork_snapshot(0).is_err());
    assert!(parent.fork_snapshot(3).is_err());
    assert_eq!(parent.fork_snapshot(2)?, B);
    let child = parent.fork_to(2, &target, &vault)?;
    assert_ne!(parent.id(), child.id());
    let id = child.id().to_owned();
    drop(child);
    let mut child = Session::open(&target, &vault, Some(&id))?;
    assert_eq!(
        child
            .history()?
            .ok_or("missing inherited conversation")?
            .items,
        expected.items
    );
    assert_eq!(child.refusals(), parent.refusals());
    assert_eq!(child.declined(), parent.declined());
    assert!(child.in_plan());
    assert!(child.pending_plan().is_none());
    assert!(child.had_background());
    assert_eq!(child.uncertain_commands().len(), 1);
    assert!(child.unreported().is_empty());
    assert!(child.command_started(&opaque).is_err());
    child.add_project_checks(&[removed])?;
    assert_eq!(child.checks(), [required]);
    assert_eq!(child.checkpoint(A)?, 1);
    assert_eq!(child.record_event(&AgentEvent::Discarded)?, 1);
    assert!(Session::observe(&target, &vault, &id)?.is_empty());
    let text = String::from_utf8(Store::observe(&target, &vault, &id)?.concat())?;
    for omitted in ["future event", "future plan", "later result"] {
        assert!(!text.contains(omitted));
    }
    assert_eq!(original, Store::observe(&source, &vault, parent.id())?);
    Ok(())
}

#[test]
fn a_fork_before_the_first_message_has_no_later_conversation_and_cannot_replay_a_seed() -> Test {
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("source");
    let target = dir.path().join("target");
    let vault = Vault::default();
    let mut parent = Session::open(&source, &vault, None)?;
    parent.start_plan()?;
    parent.checkpoint(A)?;
    parent.sent(&request()?, BODY)?;
    parent.completed(&[])?;
    parent.propose_plan("proposal")?;
    parent.approve_plan_at("proposal", parent.proposal_revision())?;
    let child = parent.fork_to(1, &target, &vault)?;
    assert!(child.history()?.is_none());
    assert!(child.in_plan());
    let id = child.id().to_owned();
    drop(child);
    let seed = Store::observe(&target, &vault, &id)?.remove(0);
    let mut store = Store::open_in(&target, &vault)?;
    store.journal(&id)?.append(&seed)?;
    drop(store);
    assert!(Session::open(&target, &vault, Some(&id)).is_err());
    Ok(())
}
