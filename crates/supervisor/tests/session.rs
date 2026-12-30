use std::{collections::HashMap, sync::Mutex};

use ievolve_core::{Effect, Item, ModelRequest, RunError, ToolCall, ToolOutput};
use ievolve_store::{
    Store,
    credentials::{CredentialError, Credentials},
};
use ievolve_supervisor::Session;
use secrecy::SecretString;

#[path = "session/checks.rs"]
mod checks;
#[path = "session/events.rs"]
mod events;
#[path = "session/fork.rs"]
mod fork;
#[path = "session/models.rs"]
mod models;
#[path = "session/plans.rs"]
mod plans;
#[path = "session/recovery.rs"]
mod recovery;
#[path = "session/segments.rs"]
mod segments;

type Test = Result<(), Box<dyn std::error::Error>>;

#[derive(Default)]
struct Vault(Mutex<HashMap<String, SecretString>>);

impl Credentials for Vault {
    fn save(&self, name: &str, secret: &SecretString) -> Result<(), CredentialError> {
        self.0
            .lock()
            .map_err(|_| CredentialError::Unavailable)?
            .insert(name.into(), secret.clone());
        Ok(())
    }

    fn get(&self, name: &str) -> Result<SecretString, CredentialError> {
        self.0
            .lock()
            .map_err(|_| CredentialError::Unavailable)?
            .get(name)
            .cloned()
            .ok_or(CredentialError::Missing)
    }
}

const BODY: &[u8] = br#" { "model":"test","input":[{ "type":"message", "content":"[REDACTED]\u003f" }], "tools":[{ "strict":true }] }
"#;

fn request() -> serde_json::Result<ModelRequest> {
    serde_json::from_str(
        r#"{
        "model":"test","effort":"medium","max_output_tokens":128,
        "tools":[{ "strict":true }],
        "items":[{ "type":"message", "content":"[REDACTED]\u003f" }]
    }"#,
    )
}

fn code<T>(result: Result<T, RunError>) -> Option<String> {
    result.err().map(|err| err.code)
}

const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const C: &str = "cccccccccccccccccccccccccccccccccccccccc";

#[test]
fn rewind_restores_the_previous_conversation_and_plan_but_never_forgets_refusals_or_audit() -> Test
{
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let root = dir.path();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    assert!(session.checkpoint("not a snapshot").is_err());
    assert_eq!(session.checkpoint(A)?, 1);
    session.start_plan()?;
    let first = request()?;
    session.sent(&first, BODY)?;
    session.completed(&[])?;
    session.propose_plan("before the second message")?;
    session.snapshot_taken(B)?;
    assert_eq!(session.checkpoint(B)?, 2);
    session.approve_plan_at("before the second message", session.proposal_revision())?;
    let mut second = request()?;
    second.items.push(serde_json::from_str(
        r#"{"type":"message","role":"user","content":"new"}"#,
    )?);
    let body = serde_json::to_vec(&second)?;
    session.sent(&second, &body)?;
    session.completed(&[])?;
    session.snapshot_taken(C)?;
    session.refuse(&[Effect::Unknown])?;
    drop(session);

    let mut session = Session::open(root, &vault, Some(&id))?;
    assert_eq!(session.undo_target(1)?, (A.into(), C.into()));
    assert_eq!(session.undo_target(2)?, (B.into(), C.into()));
    assert!(session.undo_target(0).is_err());
    assert!(session.rewind(3).is_err());
    session.rewind(2)?;
    drop(session);
    let mut session = Session::open(root, &vault, Some(&id))?;
    assert_eq!(session.latest_snapshot(), Some(B));
    assert_eq!(session.pending_plan(), Some("before the second message"));
    assert_eq!(session.refusals(), [Effect::Unknown]);
    assert_eq!(
        session.history()?.ok_or("missing prior request")?.items,
        first.items
    );
    assert!(session.rewind(2).is_err());
    assert_eq!(Session::observe(root, &vault, &id)?, [BODY, &body]);
    session.rewind(1)?;
    assert_eq!(session.latest_snapshot(), Some(A));
    assert!(!session.in_plan());
    assert!(session.history()?.is_none());
    assert_eq!(session.refusals(), [Effect::Unknown]);
    assert_eq!(session.checkpoint(A)?, 1);
    Ok(())
}

#[test]
fn detected_divergence_blocks_older_undo_targets_across_restart() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let root = dir.path();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    assert_eq!(session.checkpoint(A)?, 1);
    session.snapshot_taken(B)?;
    assert_eq!(session.checkpoint(C)?, 2);
    assert!(session.undo_target(1).is_err());
    assert_eq!(session.undo_target(2)?, (C.into(), C.into()));
    session.command_started(&command("one", "shell")?)?;
    session.diverged()?;
    session.refuse(&[Effect::Write("deploy".into())])?;
    session.snapshot_taken(A)?;
    session.command_finished(
        "one",
        &ToolOutput {
            image: None,
            ok: false,
            output: "blocked".into(),
        },
    )?;
    drop(session);
    let mut session = Session::open(root, &vault, Some(&id))?;
    assert!(session.rewind(1).is_err());
    assert!(session.rewind(2).is_err());
    assert_eq!(session.refusals(), [Effect::Write("deploy".into())]);
    assert_eq!(session.checkpoint(A)?, 3);
    assert_eq!(session.undo_target(3)?, (A.into(), A.into()));
    Ok(())
}

#[test]
fn snapshots_after_interrupted_edits_cannot_clear_check_first_or_allow_undo() -> Test {
    for name in ["edit", "write", "run_check"] {
        let dir = tempfile::tempdir()?;
        let vault = Vault::default();
        let root = dir.path();
        let mut session = Session::open(root, &vault, None)?;
        let id = session.id().to_owned();
        session.checkpoint(A)?;
        let call = command("unsafe", name)?;
        session.command_started(&call)?;
        session.snapshot_taken(B)?;
        drop(session);
        let mut session = Session::open(root, &vault, Some(&id))?;
        assert_eq!(session.latest_snapshot(), Some(B));
        assert!(session.undo_target(1).is_err());
        assert!(session.rewind(1).is_err());
        assert!(session.checkpoint(B).is_err());
        assert!(session.command_started(&call).is_err());
        assert!(session.history().is_err());
        session.command_finished(
            "unsafe",
            &ToolOutput {
                image: None,
                ok: true,
                output: "checked".into(),
            },
        )?;
        assert_eq!(session.undo_target(1)?, (A.into(), B.into()));
        session.rewind(1)?;
        assert!(session.command_started(&call).is_err());
    }
    Ok(())
}

fn command(id: &str, name: &str) -> serde_json::Result<ToolCall> {
    Ok(ToolCall {
        call_id: id.into(),
        name: name.into(),
        arguments: serde_json::from_str(if name == "shell" {
            r#"{ "command":"private-command", "background":true }"#
        } else {
            r#"{ "action":"stop", "id":"job" }"#
        })?,
    })
}

#[test]
fn explicit_refusals_are_unique_encrypted_and_scoped_to_the_session() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    let blocked = Effect::Write("refused-path".into());
    assert!(session.refusals().is_empty());
    assert!(session.refuse(&[]).is_err());
    session.refuse(&[Effect::Unknown, Effect::Unknown])?;
    session.refuse(&[blocked.clone(), Effect::Unknown, blocked.clone()])?;
    session.refuse(std::slice::from_ref(&blocked))?;
    assert_eq!(Store::observe(root, &vault, &id)?.len(), 2);
    session.start_plan()?;
    session.propose_plan("approved work")?;
    session.approve_plan_at("approved work", session.proposal_revision())?;
    drop(session);

    let mut resumed = Session::open(root, &vault, Some(&id))?;
    assert_eq!(resumed.refusals(), [Effect::Unknown, blocked]);
    resumed.refuse(&[Effect::Unknown])?;
    assert_eq!(Store::observe(root, &vault, &id)?.len(), 5);
    assert!(Session::observe(root, &vault, &id)?.is_empty());
    let encrypted = std::fs::read(root.join("sessions").join(format!("{id}.log")))?;
    let path = b"refused-path";
    assert!(!encrypted.windows(path.len()).any(|chunk| chunk == path));
    let other = Session::open(root, &vault, None)?;
    assert!(other.refusals().is_empty());
    Ok(())
}

#[test]
fn planning_survives_interruptions_before_sending_or_presenting_a_plan() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    assert!(!session.in_plan());
    assert!(session.propose_plan("early").is_err());
    assert!(
        session
            .approve_plan_at("early", session.proposal_revision())
            .is_err()
    );
    session.start_plan()?;
    drop(session);

    let mut session = Session::open(root, &vault, Some(&id))?;
    assert!(session.in_plan());
    assert!(session.pending_plan().is_none());
    assert!(session.propose_plan(" \n\t").is_err());
    assert!(
        session
            .approve_plan_at("", session.proposal_revision())
            .is_err()
    );
    session.sent(&request()?, BODY)?;
    drop(session);

    let mut session = Session::open(root, &vault, Some(&id))?;
    assert!(session.in_plan());
    assert!(session.pending_plan().is_none());
    session.completed(&[])?;
    session.propose_plan("obsolete")?;
    session.start_plan()?;
    drop(session);

    let mut session = Session::open(root, &vault, Some(&id))?;
    assert!(session.in_plan());
    assert!(session.pending_plan().is_none());
    assert!(
        session
            .approve_plan_at("obsolete", session.proposal_revision())
            .is_err()
    );
    assert_eq!(Session::observe(root, &vault, &id)?, [BODY]);
    Ok(())
}

#[test]
fn only_the_exact_latest_encrypted_plan_can_be_approved_once_in_its_session() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    let plan = "private-plan\n检查 café \n";
    session.start_plan()?;
    session.propose_plan("old")?;
    session.propose_plan(plan)?;
    drop(session);
    let encrypted = std::fs::read(root.join("sessions").join(format!("{id}.log")))?;
    assert!(!encrypted.windows(12).any(|chunk| chunk == b"private-plan"));
    let mut other = Session::open(root, &vault, None)?;
    assert!(!other.in_plan());
    assert!(
        other
            .approve_plan_at(plan, other.proposal_revision())
            .is_err()
    );
    let mut session = Session::open(root, &vault, Some(&id))?;
    assert!(session.in_plan());
    assert_eq!(session.pending_plan(), Some(plan));
    for changed in [
        "old",
        plan.trim(),
        &plan.replace('\n', "\r\n"),
        &plan.replace('é', "e\u{301}"),
    ] {
        assert!(
            session
                .approve_plan_at(changed, session.proposal_revision())
                .is_err()
        );
        assert!(session.in_plan());
        assert_eq!(session.pending_plan(), Some(plan));
    }
    session.approve_plan_at(plan, session.proposal_revision())?;
    assert!(!session.in_plan());
    assert!(session.pending_plan().is_none());
    assert!(
        session
            .approve_plan_at(plan, session.proposal_revision())
            .is_err()
    );
    drop(session);
    let mut session = Session::open(root, &vault, Some(&id))?;
    assert!(!session.in_plan());
    assert!(session.pending_plan().is_none());
    assert!(
        session
            .approve_plan_at(plan, session.proposal_revision())
            .is_err()
    );
    assert!(Session::observe(root, &vault, &id)?.is_empty());
    Ok(())
}

#[test]
fn replays_cannot_bypass_the_approval_content_check() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    session.start_plan()?;
    session.propose_plan("current")?;
    drop(session);
    let mut store = Store::open_in(root, &vault)?;
    store
        .journal(&id)?
        .append(br#"{"PlanApproved":{"seen":"old"}}"#)?;
    drop(store);
    assert!(Session::open(root, &vault, Some(&id)).is_err());
    Ok(())
}

#[test]
fn command_records_are_encrypted_and_ordered_without_changing_the_wire_history() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    let request = request()?;
    let start = command("launch", "shell")?;
    let stop = command("cleanup-job", "process")?;
    let started = ToolOutput {
        image: None,
        ok: true,
        output: "job".into(),
    };
    let stopped = ToolOutput {
        image: None,
        ok: false,
        output: "private-output".into(),
    };
    session.sent(&request, BODY)?;
    session.completed(&[])?;
    assert!(session.command_finished("launch", &started).is_err());
    assert!(
        session
            .command_started(&command("unknown", "other")?)
            .is_err()
    );
    session.command_started(&start)?;
    assert!(session.command_started(&start).is_err());
    assert!(session.command_finished("wrong", &started).is_err());
    session.command_finished("launch", &started)?;
    assert!(session.command_finished("launch", &started).is_err());
    drop(session);

    let mut session = Session::open(root, &vault, Some(&id))?;
    assert!(session.command_started(&start).is_err());
    let next = serde_json::to_vec(&request)?;
    session.sent(&request, &next)?;
    session.completed(&[])?;
    session.command_started(&stop)?;
    session.command_finished("cleanup-job", &stopped)?;
    drop(session);

    let session = Session::open(root, &vault, Some(&id))?;
    assert!(session.pending_command().is_none());
    assert_eq!(
        session.history()?.ok_or("missing request")?.items,
        request.items
    );
    assert_eq!(Session::observe(root, &vault, &id)?, [BODY, &next]);
    let records = Store::observe(root, &vault, &id)?;
    assert_eq!(records.len(), 8);
    let record = |i: usize| serde_json::from_slice::<serde_json::Value>(&records[i]);
    assert_eq!(
        record(2)?["CommandStarted"]["call"],
        serde_json::to_value(start)?
    );
    assert_eq!(
        record(3)?["CommandFinished"],
        serde_json::json!({"id":"launch","result":started})
    );
    assert_eq!(
        record(6)?["CommandStarted"]["call"],
        serde_json::to_value(stop)?
    );
    assert_eq!(
        record(7)?["CommandFinished"],
        serde_json::json!({"id":"cleanup-job","result":stopped})
    );
    let encrypted = std::fs::read(root.join("sessions").join(format!("{id}.log")))?;
    for text in ["private-command", "private-output"] {
        assert!(
            !encrypted
                .windows(text.len())
                .any(|chunk| chunk == text.as_bytes())
        );
    }
    Ok(())
}

#[test]
fn interruption_after_intent_requires_reconciliation_before_continuing() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    session.sent(&request()?, BODY)?;
    session.completed(&[])?;
    let intent = command("first", "shell")?;
    session.command_started(&intent)?;
    drop(session);
    let mut resumed = Session::open(root, &vault, Some(&id))?;
    let pending = resumed.pending_command().ok_or("lost command intent")?;
    assert_eq!(serde_json::to_vec(pending)?, serde_json::to_vec(&intent)?);
    assert_eq!(
        code(resumed.history()).as_deref(),
        Some("command_check_required")
    );
    assert!(resumed.sent(&request()?, BODY).is_err());
    assert!(resumed.command_started(&intent).is_err());
    assert!(
        resumed
            .command_started(&command("retry", "shell")?)
            .is_err()
    );
    assert_eq!(Session::observe(root, &vault, &id)?, [BODY]);
    assert_eq!(Store::observe(root, &vault, &id)?.len(), 3);
    resumed.command_finished(
        "first",
        &ToolOutput {
            image: None,
            ok: false,
            output: "checked".into(),
        },
    )?;
    assert!(resumed.pending_command().is_none());
    assert!(resumed.history()?.is_some());
    Ok(())
}

#[test]
fn watches_an_active_session_and_reopens_an_exact_attempt_with_its_reply() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let root = dir.path();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    assert!(session.history()?.is_none());
    let mut request = request()?;
    session.sent(&request, BODY)?;
    assert_eq!(Session::observe(root, &vault, &id)?, [BODY]);
    assert_eq!(
        code(Session::open(root, &vault, Some(&id))).as_deref(),
        Some("session_busy")
    );
    let other = Session::open(root, &vault, None)?;
    assert_ne!(other.id(), id);
    assert!(Session::observe(root, &vault, other.id())?.is_empty());
    let reply: Vec<Item> = serde_json::from_str(
        r#"[
        { "type":"reasoning","score":1.00,"encrypted_content":"fixture" },
        { "type":"message", "content":"答复" }
    ]"#,
    )?;
    session.completed(&reply)?;
    drop(session);
    request.items.extend(reply);
    let resumed = Session::open(root, &vault, Some(&id))?;
    let history = resumed.history()?.ok_or("missing history")?;
    assert_eq!(serde_json::to_vec(&history)?, serde_json::to_vec(&request)?);
    assert_eq!(Session::observe(root, &vault, &id)?, [BODY]);
    Ok(())
}

#[test]
fn retries_record_each_body_and_interruption_keeps_only_the_last_request() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let mut session = Session::open(dir.path(), &vault, None)?;
    let id = session.id().to_owned();
    let mut request = request()?;
    session.sent(&request, BODY)?;
    request.max_output_tokens *= 2;
    let retry_body = serde_json::to_vec(&request)?;
    session.sent(&request, &retry_body)?;
    drop(session);
    let mut resumed = Session::open(dir.path(), &vault, Some(&id))?;
    assert_eq!(
        serde_json::to_vec(&resumed.history()?.ok_or("missing retry")?)?,
        retry_body
    );
    assert_eq!(
        Session::observe(dir.path(), &vault, &id)?,
        [BODY, &retry_body]
    );
    let pending: Vec<Item> = serde_json::from_str(
        r#"[
        {"type":"reasoning","text":"about to read a file"},
        {"type":"function_call","call_id":"a","name":"read","arguments":"{}"}
    ]"#,
    )?;
    resumed.completed(&pending)?;
    drop(resumed);
    let mut resumed = Session::open(dir.path(), &vault, Some(&id))?;
    assert_eq!(
        resumed.history()?.ok_or("missing previous request")?.items,
        request.items
    );
    request.items.extend(pending);
    request.items.push(serde_json::from_str(
        r#"{"type":"function_call_output","call_id":"a","output":"read"}"#,
    )?);
    let next = serde_json::to_vec(&request)?;
    resumed.sent(&request, &next)?;
    drop(resumed);
    let final_session = Session::open(dir.path(), &vault, Some(&id))?;
    assert_eq!(
        serde_json::to_vec(&final_session.history()?.ok_or("missing output")?)?,
        next
    );
    assert_eq!(
        Session::observe(dir.path(), &vault, &id)?,
        [BODY, &retry_body, &next]
    );
    Ok(())
}

#[test]
fn resuming_a_missing_project_does_not_create_a_store_or_credentials() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("unknown");
    let vault = Vault::default();
    let id = "1234567890abcdef1234567890abcdef";
    assert_eq!(
        code(Session::open(&root, &vault, Some(id))).as_deref(),
        Some("session_missing")
    );
    assert!(!root.exists());
    assert!(vault.0.lock().map_err(|_| "vault unavailable")?.is_empty());
    Ok(())
}

#[test]
fn ids_are_project_local_and_invalid_ids_never_resume() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let project_a = dir.path().join("a");
    let project_b = dir.path().join("b");
    let mut a = Session::open(&project_a, &vault, None)?;
    a.sent(&request()?, BODY)?;
    let b = Session::open(&project_b, &vault, None)?;
    for id in ["", "../outside", a.id()] {
        assert_eq!(
            code(Session::open(&project_b, &vault, Some(id))).as_deref(),
            Some("session_missing")
        );
        assert_eq!(
            code(Session::observe(&project_b, &vault, id)).as_deref(),
            Some("session_missing")
        );
    }
    assert!(b.history()?.is_none());
    assert_eq!(Session::observe(&project_a, &vault, a.id())?, [BODY]);
    Ok(())
}

#[test]
fn rejects_orphan_completions_and_unknown_journal_records() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let mut session = Session::open(dir.path(), &vault, None)?;
    let id = session.id().to_owned();
    assert!(session.completed(&[]).is_err());
    session.sent(&request()?, BODY)?;
    session.completed(&[])?;
    assert!(session.completed(&[]).is_err());
    drop(session);
    let mut store = Store::open_in(dir.path(), &vault)?;
    store.journal(&id)?.append(br#"{"unknown":"sensitive"}"#)?;
    drop(store);
    assert_eq!(
        code(Session::open(dir.path(), &vault, Some(&id))).as_deref(),
        Some("session_failed")
    );
    assert_eq!(
        code(Session::observe(dir.path(), &vault, &id)).as_deref(),
        Some("session_failed")
    );
    Ok(())
}

#[test]
fn a_declined_action_is_remembered_without_blocking_its_effects() -> Test {
    let root = tempfile::tempdir()?;
    let vault = Vault::default();
    let file = Effect::Write("cart.js".into());
    let mut session = Session::open(root.path(), &vault, None)?;
    assert!(session.decline(&[]).is_err());
    session.decline(&[Effect::Unknown, Effect::Unknown])?;
    session.decline(&[file.clone(), Effect::Unknown])?;
    let id = session.id().to_owned();
    drop(session);
    let session = Session::open(root.path(), &vault, Some(&id))?;
    assert_eq!(session.declined(), [Effect::Unknown, file]);
    assert!(session.refusals().is_empty());
    Ok(())
}
