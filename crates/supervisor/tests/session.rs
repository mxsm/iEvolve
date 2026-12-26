use std::{collections::HashMap, sync::Mutex};

use ievolve_core::{Item, ModelRequest, RunError};
use ievolve_store::{
    Store,
    credentials::{CredentialError, Credentials},
};
use ievolve_supervisor::Session;
use secrecy::SecretString;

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
