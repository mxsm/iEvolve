use super::*;
use crate::{Level, Settings, User};
use ievolve_core::{AgentEvent, Effect, RunError};
use serde_json::json;

#[test]
fn a_download_error_describes_only_the_approved_broker_route() {
    let result = crate::terminal::update(
        ievolve_commands::Update {
            unsupported: false,
            status: Some(7),
            output: "curl: (7) Failed to connect".into(),
        },
        false,
    );
    assert!(!result.ok);
    assert!(result.output.contains("through the configured proxy"));
    assert!(!result.output.contains("network access is blocked"));
}

#[tokio::test]
async fn native_grants_are_bound_to_project_provider_and_actual_host() -> Result {
    use crate::NativeProvider::{DeepSeek, OpenAi};
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let access = temporary(temp.path(), &server, Arc::new(FakeStore::default()));
    let (a, b) = (temp.path().join("one"), temp.path().join("two"));
    fs::create_dir(&a)?;
    fs::create_dir(&b)?;
    access.configure_egress(
        &a,
        &Settings {
            level: Level::Unrestricted,
            domains: [DeepSeek.host().into()].into(),
            ..Settings::default()
        },
    )?;
    let audit = access.model_audit(a.clone(), Some(DeepSeek));
    assert!(audit(DeepSeek.host()).is_err());
    access.set_provider(&a, OpenAi, true)?;
    assert!(audit(DeepSeek.host()).is_err());
    access.set_provider(&a, DeepSeek, true)?;
    assert!(audit(OpenAi.host()).is_err());
    assert!(audit("api.deepseek.com.example.org").is_err());
    audit(DeepSeek.host())?;
    assert!(access.connections(&b)?.is_empty());
    assert!(!access.permits_provider(&b, DeepSeek));
    access.set_provider(&b, DeepSeek, true)?;
    assert!(!access.permits_provider(&b, OpenAi));
    access.set_provider(&a, DeepSeek, false)?;
    assert!(audit(DeepSeek.host()).is_err());
    assert!(access.permits_provider(&a, OpenAi));
    assert!(access.permits_provider(&b, DeepSeek));
    assert!(access.egress(&a)?.domains.contains(DeepSeek.host()));
    let log = access.connections(&a)?;
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].kind, "deepseek");
    assert_eq!(log[0].domain, DeepSeek.host());
    assert!(log[0].address.is_none());
    access.set_provider(&b, DeepSeek, false)?;
    assert_eq!(access.egress(&b)?, Settings::default());
    Ok(())
}

#[tokio::test]
async fn failing_audit_stops_before_any_request() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("repo");
    fs::create_dir(&root)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    let entries = fs::read_dir(temp.path().join("state/consent"))?;
    let file = entries.into_iter().next().ok_or("record")??.path();
    let mut name = file.file_stem().ok_or("id")?.to_owned();
    name.push(".connections");
    fs::write(temp.path().join("state").join(name), "torn")?;
    let client = access.provider(root, Default::default(), |_| {})?;
    assert!(
        matches!(client.list_models().await,Err(ModelError::NeedsUser{code}) if code=="connection_log_failed")
    );
    assert!(server.received_requests().await.ok_or("log")?.is_empty());
    Ok(())
}

fn options() -> crate::SessionOptions<'static> {
    crate::SessionOptions {
        id: None,
        limits: crate::DEFAULT_LIMITS,
        record: None,
        mode: crate::PermissionMode::ReadOnly,
        writes: crate::Writes::Disabled,
        checks: vec![],
        remove_checks: vec![],
        plan: false,
        approve_plan: false,
        user: None,
    }
}

struct Approve(bool);
impl User for Approve {
    fn approve(
        &self,
        event: &AgentEvent,
        _: crate::Offer<'_>,
    ) -> std::result::Result<Option<crate::ApprovalReply>, RunError> {
        assert!(
            matches!(event,AgentEvent::ApprovalRequested{request,effects}
            if request.contains("api.openai.com") && request.contains("conversation")
            && matches!(effects.as_slice(),[Effect::Connect{host,port:443}] if host=="api.openai.com"))
        );
        Ok(Some(if self.0 {
            crate::ApprovalReply::Once
        } else {
            crate::ApprovalReply::Refuse(None)
        }))
    }
}

#[tokio::test]
async fn repository_cannot_grant_access_and_unrestricted_requires_first_approval() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("repo");
    fs::create_dir_all(root.join(".ievolve"))?;
    fs::write(
        root.join(".ievolve/config.json"),
        r#"{"level":"Unrestricted","openai":true,"domains":["example.com"]}"#,
    )?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault.clone());
    assert_eq!(access.egress(&root)?, Settings::default());
    let domain_only = Settings {
        level: Level::Selected,
        domains: ["api.openai.com".into()].into(),
        ..Default::default()
    };
    access.configure_egress(&root, &domain_only)?;
    assert!(!access.check_consent(&root));
    assert!(
        access
            .run_session(&root, None, "no", crate::DEFAULT_LIMITS, None, |_| Ok(()))
            .await
            .is_err()
    );
    access.configure_egress(
        &root,
        &Settings {
            level: Level::Unrestricted,
            ..Default::default()
        },
    )?;
    let mut session = None;
    let mut opts = options();
    opts.user = Some(&Approve(false));
    let result = access
        .run(&root, "not sent", opts, |event| {
            if let AgentEvent::Session { id } = event {
                session = Some(id);
            }
            Ok(())
        })
        .await;
    assert!(result.is_err_and(|e| e.code == "project_consent_required"));
    assert!(!access.check_consent(&root));
    assert_eq!(vault.reads.load(Ordering::SeqCst), 0);
    assert!(access.connections(&root)?.is_empty());
    Mock::given(method("POST")).and(path("/v1/responses"))
        .respond_with(answer_with_calls(json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"OK"}]}]))).expect(2).mount(&server).await;
    for first in [true, false] {
        let mut opts = options();
        if first {
            opts.user = Some(&Approve(true));
        }
        access.run(&root, "approved", opts, |_| Ok(())).await?;
    }
    assert!(access.check_consent(&root));
    let denied = session.ok_or("denied session")?;
    assert!(
        access
            .run_session(
                &root,
                Some(&denied),
                "retry",
                crate::DEFAULT_LIMITS,
                None,
                |_| Ok(())
            )
            .await
            .is_err()
    );
    assert_eq!(access.connections(&root)?.len(), 2);
    Ok(())
}

#[tokio::test]
async fn one_audit_entry_per_dispatched_model_attempt_including_retries() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("repo");
    fs::create_dir(&root)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(503).insert_header("retry-after-ms", "1"))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data":[]})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"input_tokens":7})))
        .mount(&server)
        .await;
    let client = access.provider(root.clone(), Default::default(), |_| {})?;
    client.list_models().await?;
    client.count_tokens(&request(&client)?).await?;
    access.set(&root, false)?;
    assert!(client.list_models().await.is_err());
    let entries = access.connections(&root)?;
    assert_eq!(
        entries.len(),
        server.received_requests().await.ok_or("log")?.len()
    );
    assert_eq!(entries.len(), 3);
    assert!(
        entries
            .iter()
            .all(|e| e.kind == "openai" && e.outcome == "attempt" && e.domain == "127.0.0.1")
    );
    assert!(!serde_json::to_string(&entries)?.contains(FAKE));
    Ok(())
}
