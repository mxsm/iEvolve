use super::*;
mod exchange;
use crate::desktop::{
    CompleteNativeSetup, ConnectionChange, ConnectionOperation, Prompts, StartupMode,
};
use ConnectionOperation::*;
use serde_json::json;

fn change(
    d: &Desktop,
    project: &str,
    provider: NativeProvider,
    op: ConnectionOperation,
) -> Result<ConnectionChange> {
    Ok(ConnectionChange {
        project: project.into(),
        revision: d.native_connections(project)?.data.revision,
        provider,
        op,
    })
}

async fn review(
    d: &Desktop,
    prompts: &Prompts,
    change: ConnectionChange,
    allow: bool,
    file: Option<PathBuf>,
) -> Result<std::result::Result<ActionResult, crate::Refusal>> {
    let project = change.project.clone();
    let provider = change.provider;
    let op = change.op;
    let desktop = d.clone();
    let task = tokio::task::spawn_blocking(move || desktop.change_connection(change, || file));
    let review = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            if let Some(request) = d.knowledge_review(&project)?.data {
                return Ok::<_, crate::Refusal>(request);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await??;
    let native = review.native.as_ref().ok_or("native facts")?;
    assert_eq!(native.provider, provider);
    assert_eq!(native.host, provider.host());
    assert_eq!(native.op, op);
    let visible = serde_json::to_string(&review)?;
    assert!(!visible.contains(FAKE) && !visible.contains("private-input"));
    assert!(matches!(
        prompts.approve(&review.session, &review.id, &review.digest, allow),
        ActionResult::Done { .. }
    ));
    Ok(task.await?)
}

#[tokio::test]
async fn native_views_bind_each_provider_to_a_project_and_a_live_revision() -> Result {
    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let owner = temporary(tmp.path(), &server, Arc::new(FakeStore::default()));
    let a = tmp.path().join("first");
    let b = tmp.path().join("second");
    fs::create_dir(&a)?;
    fs::create_dir(&b)?;
    let one = owner.remember_project(&a)?;
    let two = owner.remember_project(&b)?;
    let prompts = Prompts::default();
    let desktop = Desktop::new(owner.clone()).with_prompts(prompts.clone());
    let file = tmp.path().join("private-input");
    fs::write(&file, FAKE)?;
    for provider in NativeProvider::ALL {
        let route = match provider {
            NativeProvider::OpenAi => "/v1/models",
            NativeProvider::DeepSeek => "/models",
        };
        Mock::given(method("GET"))
            .and(path(route))
            .respond_with(ResponseTemplate::new(401).set_body_json(json!({
                "error": {"code": "invalid_api_key", "message": "private-input"}
            })))
            .up_to_n_times(1)
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(route))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"data":[{"id":provider.default_model()}]})),
            )
            .expect(2)
            .mount(&server)
            .await;
        let row = |id: &str| -> Result<_> {
            // Reopen the owner for each assertion so cancelled or failed
            // transitions must also recover correctly after a restart.
            let data = Desktop::new(owner.clone()).native_connections(id)?.data;
            assert_eq!(data.providers.len(), 2);
            assert_eq!(data.profiles.len(), 6);
            assert!(!serde_json::to_string(&data)?.contains(FAKE));
            Ok(data
                .providers
                .into_iter()
                .find(|p| p.provider == provider)
                .ok_or("missing provider")?)
        };
        assert_eq!(row(&one)?.next, Some(Grant));
        assert!(!row(&one)?.has_key);
        let mut forged = change(&desktop, &one, provider, Grant)?;
        forged.project.clone_from(&two);
        assert!(matches!(
            desktop.act(Action::NativeConnection(forged)),
            ActionResult::Stale
        ));
        let denied = review(
            &desktop,
            &prompts,
            change(&desktop, &one, provider, Grant)?,
            false,
            None,
        )
        .await?;
        assert!(denied.is_err_and(|e| e.code == "approval_declined"));
        assert!(!row(&one)?.granted);
        let old = change(&desktop, &one, provider, Grant)?;
        review(
            &desktop,
            &prompts,
            change(&desktop, &one, provider, Grant)?,
            true,
            None,
        )
        .await??;
        assert!(matches!(
            desktop.act(Action::NativeConnection(old)),
            ActionResult::Stale
        ));
        assert_eq!(row(&one)?.next, Some(Import));
        let cancelled = review(
            &desktop,
            &prompts,
            change(&desktop, &one, provider, Import)?,
            true,
            None,
        )
        .await?;
        assert!(cancelled.is_err_and(|e| e.code == "approval_declined"));
        assert_eq!(row(&one)?.next, Some(Import));
        let invalid = review(
            &desktop,
            &prompts,
            change(&desktop, &one, provider, Import)?,
            true,
            Some(file.clone()),
        )
        .await?;
        assert!(invalid.is_err_and(|error| {
            error.code == "invalid_api_key"
                && !error
                    .details
                    .values()
                    .any(|value| value.contains("private-input"))
        }));
        let rejected = row(&one)?;
        assert!(rejected.granted && !rejected.has_key && !rejected.configured);
        assert_eq!(rejected.next, Some(Import));
        assert_eq!(rejected.imported_at, None);
        let pending = change(&desktop, &one, provider, Import)?;
        owner.set_provider(&a, provider, false)?;
        owner.set_provider(&a, provider, true)?;
        assert!(matches!(
            desktop.change_connection(pending, || panic!("stale picker"))?,
            ActionResult::Stale
        ));
        review(
            &desktop,
            &prompts,
            change(&desktop, &one, provider, Import)?,
            true,
            Some(file.clone()),
        )
        .await??;
        assert!(row(&one)?.configured && row(&one)?.imported_at.is_some());
        assert_eq!(row(&one)?.next, None);
        assert!(row(&one)?.operations.contains(&Replace));
        assert!(row(&two)?.has_key && !row(&two)?.granted);
        assert_eq!(row(&two)?.next, Some(Grant));
        let d = desktop.clone();
        let test = change(&desktop, &one, provider, Test)?;
        let result =
            tokio::task::spawn_blocking(move || d.act(Action::NativeConnection(test))).await?;
        assert!(matches!(result, ActionResult::Done { .. }), "{result:?}");
    }
    review(
        &desktop,
        &prompts,
        change(&desktop, &two, NativeProvider::OpenAi, Grant)?,
        true,
        None,
    )
    .await??;
    let matrix = |key: &str| -> Result<Vec<_>> {
        Ok(Desktop::new(owner.clone())
            .native_connections(key)?
            .data
            .providers
            .into_iter()
            .map(|p| (p.provider, p.granted, p.has_key, p.configured))
            .collect())
    };
    use NativeProvider::{DeepSeek, OpenAi};
    let both = [(OpenAi, true, true, true), (DeepSeek, true, true, true)];
    let only_openai = [(OpenAi, true, true, true), (DeepSeek, false, true, false)];
    assert_eq!(matrix(&one)?, both);
    assert_eq!(matrix(&two)?, only_openai);
    let original = desktop.preferences()?.data;
    assert_eq!(original.values.model, DEFAULT_MODEL);
    let view = desktop.native_connections(&one)?.data;
    let start = || {
        Action::CompleteNativeSetup(CompleteNativeSetup {
            project: one.clone(),
            revision: view.revision.clone(),
            preferences: original.revision.clone(),
            provider: NativeProvider::DeepSeek,
        })
    };
    assert!(matches!(desktop.act(start()), ActionResult::Done { .. }));
    assert!(matches!(desktop.act(start()), ActionResult::Stale));
    let prefs = desktop.preferences()?.data.values;
    assert_eq!(prefs.model, "deepseek-flash");
    assert_eq!(prefs.effort, "high");
    assert_eq!(prefs.startup, StartupMode::ReadOnly);
    assert!(matches!(prefs.mode, GrantMode::Read));
    assert!(matches!(
        desktop.act(Action::NativeConnection(change(
            &desktop,
            &one,
            NativeProvider::DeepSeek,
            Revoke
        )?)),
        ActionResult::Done { .. }
    ));
    assert!(owner.permits_provider(&a, NativeProvider::OpenAi));
    assert!(!owner.permits_provider(&a, NativeProvider::DeepSeek));
    let requests = server.received_requests().await.ok_or("requests")?;
    assert_eq!(matrix(&one)?, only_openai);
    assert_eq!(matrix(&two)?, only_openai);
    assert_eq!(requests.len(), 6);
    assert!(requests.iter().all(|r| r.body.is_empty()));
    Ok(())
}

#[test]
fn a_webview_cannot_choose_key_files_endpoints_or_approval_text() {
    let mut action = json!({"type":"nativeConnection","project":"one","revision":"old","op":"import","provider":"deepseek"});
    assert!(serde_json::from_value::<Action>(action.clone()).is_ok());
    for field in ["key", "path", "url", "host", "prompt", "approval", "model"] {
        let mut forged = action.clone();
        forged[field] = "not allowed".into();
        assert!(serde_json::from_value::<Action>(forged).is_err());
    }
    action["provider"] = "other".into();
    assert!(serde_json::from_value::<Action>(action).is_err());
}
