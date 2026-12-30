use super::*;
use crate::access::tests::{FakeStore, temporary};
use secrecy::ExposeSecret;
use std::fs;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

type Test = Result<(), Box<dyn std::error::Error>>;

const ORIGINAL: &str = "original-test-key";
const CANDIDATE: &str = "candidate-test-key";

#[tokio::test]
async fn activation_and_retest_send_only_authorized_metadata() -> Test {
    for provider in NativeProvider::ALL {
        let tmp = tempfile::tempdir()?;
        let folder = tmp.path().join("project-never-in-request");
        fs::create_dir(&folder)?;
        let file = tmp.path().join("unpublished-file-name");
        let server = MockServer::start().await;
        let vault = Arc::new(FakeStore::default());
        let access = temporary(tmp.path(), &server, vault.clone());
        let blocked = access.import_provider_key(&folder, provider, &file).await;
        assert!(matches!(blocked, Err(AccessError::Consent)));
        assert!(matches!(
            access.test_connection(&folder, provider).await,
            Err(AccessError::Consent)
        ));
        access.set_provider(&folder, provider, true)?;
        fs::write(&file, CANDIDATE)?;
        let endpoint = match provider {
            NativeProvider::OpenAi => "/v1/models",
            NativeProvider::DeepSeek => "/models",
        };
        Mock::given(method("GET"))
            .and(path(endpoint))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"data":[{"id":provider.default_model()}]})),
            )
            .expect(2)
            .mount(&server)
            .await;
        access.import_provider_key(&folder, provider, &file).await?;
        let before = access.credential_status(provider)?;
        access.test_connection(&folder, provider).await?;
        assert_eq!(access.credential_status(provider)?, before);
        assert_eq!(vault.get(provider.id())?.expose_secret(), CANDIDATE);
        let requests = server.received_requests().await.ok_or("no log")?;
        assert_eq!(requests.len(), 2);
        for request in requests {
            assert!(request.body.is_empty() && request.url.query().is_none());
            assert_eq!(
                request.headers["authorization"],
                format!("Bearer {CANDIDATE}")
            );
            assert!(!format!("{:?}", request.headers).contains("project-never-in-request"));
        }
        let log = access.connections(&folder)?;
        assert_eq!(log.len(), 2);
        assert!(
            log.iter()
                .all(|item| item.kind == provider.id() && item.address.is_none())
        );
    }
    Ok(())
}

#[tokio::test]
async fn failed_timed_out_cancelled_and_stale_replacements_keep_the_original() -> Test {
    let provider = NativeProvider::DeepSeek;
    let tmp = tempfile::tempdir()?;
    let folder = tmp.path().join("project");
    fs::create_dir(&folder)?;
    let file = tmp.path().join("local-only-name");
    fs::write(&file, CANDIDATE)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(provider.id(), &ORIGINAL.into())?;
    let access = temporary(tmp.path(), &server, vault.clone());
    access.set_provider(&folder, provider, true)?;
    for (status, expected) in [
        (401, "invalid_api_key"),
        (402, "insufficient_quota"),
        (403, "provider_forbidden"),
        (429, "provider_busy"),
    ] {
        server.reset().await;
        Mock::given(method("GET"))
            .and(path("/models"))
            .respond_with(
                ResponseTemplate::new(status)
                    .insert_header("x-should-retry", "false")
                    .set_body_json(serde_json::json!({"error":{"message":CANDIDATE}})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let error = access
            .import_provider_key(&folder, provider, &file)
            .await
            .err()
            .ok_or("expected refusal")?;
        let refusal = error.connection_refusal(provider);
        assert_eq!(refusal.code, expected);
        let public = serde_json::to_string(&refusal)?;
        assert!(!public.contains(CANDIDATE) && !public.contains("local-only-name"));
        assert_eq!(vault.get(provider.id())?.expose_secret(), ORIGINAL);
    }
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/models"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"data":[]}))
                .set_delay(Duration::from_millis(350)),
        )
        .mount(&server)
        .await;
    let timeout = access
        .connection(&folder, provider, Some(&file), Duration::from_millis(15))
        .await;
    assert!(matches!(timeout, Err(AccessError::Timeout)));
    assert!(
        tokio::time::timeout(
            Duration::from_millis(30),
            access.import_provider_key(&folder, provider, &file)
        )
        .await
        .is_err()
    );
    for regrant in [false, true] {
        access.set_provider(&folder, provider, true)?;
        let before = server.received_requests().await.ok_or("log")?.len();
        let change = async {
            while server.received_requests().await.ok_or("log")?.len() == before {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            access.set_provider(&folder, provider, false)?;
            if regrant {
                access.set_provider(&folder, provider, true)?;
            }
            Ok::<_, Box<dyn std::error::Error>>(())
        };
        let (changed, result) = tokio::join!(
            tokio::time::timeout(Duration::from_secs(3), change),
            access.import_provider_key(&folder, provider, &file)
        );
        changed??;
        assert!(matches!(result, Err(AccessError::Consent)));
        assert_eq!(vault.get(provider.id())?.expose_secret(), ORIGINAL);
        assert!(access.credential_status(provider)?.imported_at.is_none());
    }
    Ok(())
}
