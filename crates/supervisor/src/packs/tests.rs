use std::sync::OnceLock;

use ievolve_core::{AgentEvent, ModelRequest, ToolCall, ToolOutput};
use ievolve_store::{
    Store,
    credentials::{CredentialError, Credentials},
};
use secrecy::SecretString;

use crate::{PackPin, Session};

type Test = Result<(), Box<dyn std::error::Error>>;

#[derive(Default)]
struct Vault(OnceLock<SecretString>);

impl Credentials for Vault {
    fn save(&self, _: &str, secret: &SecretString) -> Result<(), CredentialError> {
        self.0
            .set(secret.clone())
            .map_err(|_| CredentialError::Unavailable)
    }

    fn get(&self, _: &str) -> Result<SecretString, CredentialError> {
        self.0.get().cloned().ok_or(CredentialError::Missing)
    }
}

fn pin(version: u32) -> PackPin {
    PackPin {
        id: "message-format".into(),
        version,
        content_sha: "ab01".repeat(16),
    }
}

#[cfg(feature = "learning")]
#[test]
fn only_the_next_invocation_can_compare_a_pack_failure() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let mut session = Session::open(dir.path(), &vault, None)?;
    let id = session.id().to_owned();
    let approval = "ab01".repeat(8);
    let check = ievolve_core::Check {
        shell: ievolve_core::CheckShell::PosixSh,
        requirement: "reader".into(),
        command: "test -s order.proto".into(),
    };
    let start = AgentEvent::Session { id: id.clone() };
    session.record_event(&start)?;
    session.pin_approved_packs(vec![pin(1)], [(pin(1).id, approval.clone())].into())?;
    let before = "1".repeat(40);
    let after = "2".repeat(40);
    let message = session.checkpoint(&before)?;
    session.snapshot_taken(&after)?;
    session.record_pack_failure(&pin(1).id, message, &after, [1; 32])?;
    assert!(session.pack_failure().is_none());
    session.add_project_checks(std::slice::from_ref(&check))?;
    session.record_pack_failure(&pin(1).id, message, &before, [1; 32])?;
    assert!(session.pack_failure().is_none());
    session.record_pack_failure(&pin(1).id, message, &after, [1; 32])?;
    drop(session);

    let open = || Session::open(dir.path(), &vault, Some(&id));
    let mut resumed = open()?;
    let proof = resumed.pack_failure().ok_or("missing failure")?;
    assert_eq!(proof.pin, pin(1));
    assert_eq!(proof.approval, approval);
    assert_eq!(proof.snapshot, after);
    assert_eq!(proof.checks, [check]);
    assert_eq!(proof.tools, [1; 32]);
    assert_eq!(Session::events(dir.path(), &vault, &id, 0)?.len(), 1);
    resumed.record_event(&start)?;
    drop(resumed);
    let mut resumed = open()?;
    assert!(resumed.pack_failure().is_none());
    resumed.record_pack_failure(&pin(1).id, message, &after, [1; 32])?;
    resumed.skip_packs()?;
    drop(resumed);
    assert!(open()?.pack_failure().is_none());
    Ok(())
}

#[cfg(feature = "learning")]
#[test]
fn a_pack_check_can_block_the_latest_message_without_an_edit() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let mut session = Session::open(dir.path(), &vault, None)?;
    let id = session.id().to_owned();
    session.record_event(&AgentEvent::Session { id: id.clone() })?;
    session.pin_approved_packs(vec![pin(1)], [(pin(1).id, "ab01".repeat(8))].into())?;
    session.add_project_checks(&[ievolve_core::Check {
        shell: ievolve_core::CheckShell::PosixSh,
        requirement: "reader".into(),
        command: "test -s order.proto".into(),
    }])?;
    let snapshot = "1".repeat(40);
    let earlier = session.checkpoint(&snapshot)?;
    let latest = session.checkpoint(&snapshot)?;
    session.record_pack_failure(&pin(1).id, earlier, &snapshot, [1; 32])?;
    assert!(session.pack_failure().is_none());
    assert!(!session.history.owns_task_snapshot(latest, &snapshot));
    session.record_pack_failure(&pin(1).id, latest, &snapshot, [1; 32])?;
    drop(session);
    let resumed = Session::open(dir.path(), &vault, Some(&id))?;
    assert_eq!(
        resumed
            .pack_failure()
            .ok_or("missing no-edit failure")?
            .snapshot,
        snapshot
    );
    Ok(())
}

#[cfg(feature = "learning")]
#[test]
fn pack_trial_task_survives_resume_but_ends_on_completion_or_opt_out() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let mut session = Session::open(dir.path(), &vault, None)?;
    let id = session.id().to_owned();
    let start = AgentEvent::Session { id: id.clone() };
    let first = session.record_event(&start)?;
    let approval = "ab01".repeat(8);
    let approvals = [(pin(1).id, approval.clone())];
    assert!(
        session
            .pin_approved_packs(vec![], approvals.clone().into())
            .is_err()
    );
    assert!(
        session
            .pin_approved_packs(vec![pin(1)], [(pin(1).id, "invalid".into())].into())
            .is_err()
    );
    session.pin_approved_packs(vec![pin(1)], approvals.into())?;
    session.record_event(&AgentEvent::Checkpoint { message: 1 })?;
    drop(session);

    let mut resumed = Session::open(dir.path(), &vault, Some(&id))?;
    resumed.record_event(&start)?;
    assert_eq!(resumed.pack_task_sequence(), Some(first));
    assert_eq!(resumed.pack_approval(&pin(1).id), Some(approval.as_str()));
    resumed.finish_packs()?;
    assert_eq!(resumed.pack_task_sequence(), None);
    assert_eq!(resumed.pack_approval(&pin(1).id), None);
    let next = resumed.record_event(&start)?;
    resumed.pin_packs(vec![pin(1)])?;
    assert_ne!(first, next);
    assert_eq!(resumed.pack_task_sequence(), Some(next));
    assert_eq!(resumed.pack_approval(&pin(1).id), None);
    resumed.skip_packs()?;
    assert_eq!(resumed.pack_task_sequence(), None);
    Ok(())
}

#[test]
fn unfinished_pins_survive_restart_until_explicit_completion_even_when_empty() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    let resume = || Session::open(root, &vault, Some(&id));
    assert_eq!(session.pack_pins(), None);
    session.pin_packs(vec![pin(1)])?;
    session.command_started(&ToolCall {
        call_id: "cmd".into(),
        name: "shell".into(),
        arguments: serde_json::from_str("{}")?,
    })?;
    drop(session);

    let mut session = resume()?;
    assert_eq!(session.pack_pins(), Some([pin(1)].as_slice()));
    assert!(session.finish_packs().is_err());
    session.pack_note("message-format v1 suspended during recovery")?;
    assert!(session.pending_command().is_some());
    session.command_finished(
        "cmd",
        &ToolOutput {
            ok: false,
            output: "interrupted".into(),
            image: None,
        },
    )?;
    assert!(session.pin_packs(vec![pin(2)]).is_err());
    assert_eq!(session.pack_pins(), Some([pin(1)].as_slice()));
    session.finish_packs()?;
    drop(session);

    let mut session = resume()?;
    assert_eq!(session.pack_pins(), None);
    session.pin_packs(vec![])?;
    drop(session);
    let mut session = resume()?;
    assert_eq!(session.pack_pins(), Some([].as_slice()));
    assert!(session.pin_packs(vec![pin(2)]).is_err());
    session.finish_packs()?;
    session.pin_packs(vec![pin(2)])?;
    assert_eq!(session.pack_pins(), Some([pin(2)].as_slice()));
    Ok(())
}

#[test]
fn opting_out_narrows_an_interrupted_task_until_completion() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    session.pin_packs(vec![pin(1)])?;
    drop(session);

    let mut session = Session::open(root, &vault, Some(&id))?;
    session.skip_packs()?;
    drop(session);

    let mut session = Session::open(root, &vault, Some(&id))?;
    assert_eq!(session.pack_pins(), Some([].as_slice()));
    assert!(session.pin_packs(vec![pin(1)]).is_err());
    session.finish_packs()?;
    session.pin_packs(vec![pin(2)])?;
    Ok(())
}

#[test]
fn pack_audit_is_private_and_does_not_follow_forks_or_undo() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    let request = ModelRequest {
        model: "test".into(),
        effort: "low".into(),
        tools: Default::default(),
        items: vec![],
        max_output_tokens: 32,
    };
    let body = serde_json::to_vec(&request)?;
    let note = "message-format v1 skipped because suspended";
    session.pin_packs(vec![pin(1)])?;
    session.checkpoint(&"a".repeat(40))?;
    session.sent(&request, &body)?;
    session.pack_note(note)?;
    session.completed(&[])?;
    assert_eq!(session.record_event(&AgentEvent::Discarded)?, 1);
    drop(session);

    let mut session = Session::open(root, &vault, Some(&id))?;
    assert_eq!(
        serde_json::to_vec(&session.history()?.ok_or("no request")?)?,
        body
    );
    assert_eq!(Session::observe(root, &vault, &id)?, [body]);
    assert_eq!(
        Session::events(root, &vault, &id, 0)?,
        [(1, AgentEvent::Discarded)]
    );
    assert!(session.refusals().is_empty());
    assert!(session.checks().is_empty());
    let records = String::from_utf8(Store::observe(root, &vault, &id)?.concat())?;
    assert!(records.contains(note));
    let log = std::fs::read(root.join("sessions").join(format!("{id}.log")))?;
    assert!(
        !log.windows(note.len())
            .any(|window| window == note.as_bytes())
    );

    let other = Session::open(root, &vault, None)?;
    assert_eq!(other.pack_pins(), None);
    let fork = session.fork_to(1, &root.join("fork"), &Vault::default())?;
    assert_eq!(fork.pack_pins(), None);
    assert_eq!(session.pack_pins(), Some([pin(1)].as_slice()));
    session.rewind(1)?;
    drop(session);
    let resumed = Session::open(root, &vault, Some(&id))?;
    assert_eq!(resumed.pack_pins(), None);
    assert_eq!(resumed.last_sequence(), 1);
    Ok(())
}

#[test]
fn invalid_pack_records_are_rejected_before_commit_and_on_replay() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    assert!(session.finish_packs().is_err());
    assert!(session.pack_note("no pins").is_err());
    assert!(session.pin_packs(vec![pin(1), pin(2)]).is_err());
    for invalid in [
        pin(0),
        PackPin {
            id: "".into(),
            ..pin(1)
        },
        PackPin {
            id: "../outside".into(),
            ..pin(1)
        },
        PackPin {
            id: "a".repeat(65),
            ..pin(1)
        },
        PackPin {
            content_sha: "a".repeat(63),
            ..pin(1)
        },
        PackPin {
            content_sha: "g".repeat(64),
            ..pin(1)
        },
    ] {
        assert!(session.pin_packs(vec![invalid]).is_err());
    }
    assert!(Store::observe(root, &vault, &id)?.is_empty());
    session.pin_packs(vec![pin(1)])?;
    assert!(session.pack_note(" ").is_err());
    assert!(session.pack_note("line\nbreak").is_err());
    assert!(session.pack_note(&"a".repeat(4097)).is_err());
    drop(session);

    let mut store = Store::open_in(root, &vault)?;
    let mut journal = store.journal(&id)?;
    let duplicate = journal.records()[0].clone();
    journal.append(&duplicate)?;
    drop(journal);
    drop(store);
    assert!(Session::open(root, &vault, Some(&id)).is_err());
    assert!(Session::events(root, &vault, &id, 0).is_err());
    Ok(())
}
