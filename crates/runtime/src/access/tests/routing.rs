use super::*;
use crate::NativeProvider::{DeepSeek, OpenAi};
use serde_json::json;

const SECOND: &str = "second-private-value";

fn completed() -> ResponseTemplate {
    answer_with_calls(json!([{
        "type":"message","role":"assistant","content":[{"type":"output_text","text":"Ready"}]
    }]))
}

#[tokio::test]
async fn routes_only_the_selected_key_and_eligible_context() -> Result {
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("first");
    let other = tmp.path().join("second");
    fs::create_dir(&project)?;
    fs::create_dir(&other)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    vault.save(DeepSeek.id(), &SECOND.into())?;
    let access = temporary(tmp.path(), &server, vault);
    access.set_provider(&project, OpenAi, true)?;
    access.set_provider(&other, OpenAi, true)?;
    access.set_provider(&project, DeepSeek, true)?;
    access.memory_command(
        &project,
        "/remember Compatibility | parser | legacy.rs | old-wire-fixture",
    )?;
    access.memory_command(&project, "/memory pin 1")?;
    access.set_collection(&project, true)?;
    let mut grants = access.egress(&project)?;
    grants.search = true;
    access.configure_egress(&project, &grants)?;

    for (provider, route, key) in [
        (DeepSeek, "/responses", SECOND),
        (OpenAi, "/v1/responses", FAKE),
    ] {
        Mock::given(method("POST"))
            .and(path(route))
            .and(wiremock::matchers::header(
                "authorization",
                format!("Bearer {key}"),
            ))
            .respond_with(completed())
            .expect(1)
            .mount(&server)
            .await;
        let run = access
            .clone()
            .with_model(provider.select(provider.default_model(), None)?);
        let goal = format!("Explain legacy.rs {FAKE} {SECOND}");
        if provider == DeepSeek {
            assert!(
                run.run_session(&other, None, &goal, crate::DEFAULT_LIMITS, None, |_| Ok(()))
                    .await
                    .is_err_and(|e| e.code == "project_consent_required")
            );
        }
        run.run_session(&project, None, &goal, crate::DEFAULT_LIMITS, None, |_| {
            Ok(())
        })
        .await?;
        let requests = server.received_requests().await.ok_or("requests")?;
        let request = requests.last().ok_or("request")?;
        assert_eq!(request.url.path(), route);
        let body = String::from_utf8(request.body.clone())?;
        assert!(!body.contains(FAKE) && !body.contains(SECOND));
        assert!(body.contains(provider.default_model()));
        assert_eq!(body.contains("old-wire-fixture"), provider == OpenAi);
        assert_eq!(body.contains("memory_search"), provider == OpenAi);
        if provider == DeepSeek {
            assert!(!body.contains("web_search") && !body.contains("delegate"));
            assert!(run.evidence(&project, None)?.is_empty());
        }
        let log = access.connections(&project)?;
        assert_eq!(log.last().map(|c| c.kind.as_str()), Some(provider.id()));
        assert!(access.connections(&other)?.is_empty());
    }
    Ok(())
}

#[tokio::test]
async fn deepseek_revocation_stops_retries_even_if_openai_remains_granted() -> Result {
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("work");
    fs::create_dir(&project)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(DeepSeek.id(), &SECOND.into())?;
    let access = temporary(tmp.path(), &server, vault);
    for provider in NativeProvider::ALL {
        access.set_provider(&project, provider, true)?;
    }
    let revoke = access.clone();
    let target = project.clone();
    let client = access.native_provider(
        project.clone(),
        DeepSeek,
        PriceTable::default(),
        |_| Ok(()),
        move |report| {
            if matches!(report, Report::Retry { .. }) {
                assert!(revoke.set_provider(&target, DeepSeek, false).is_ok());
            }
        },
    )?;
    let mut input = request(&client)?;
    assert!(client.stream(&input).await.is_err());
    input.model = DeepSeek.default_model().into();
    input.effort = "high".into();
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(ResponseTemplate::new(503).insert_header("retry-after-ms", "1"))
        .expect(1)
        .mount(&server)
        .await;
    let mut stream = client.stream(&input).await?;
    assert!(
        matches!(stream.next().await, Some(Err(ModelError::NeedsUser{code})) if code == "project_consent_required")
    );
    assert!(access.permits_provider(&project, OpenAi));
    assert!(!access.permits_provider(&project, DeepSeek));
    Ok(())
}
