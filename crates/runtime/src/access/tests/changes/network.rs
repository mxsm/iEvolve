use super::*;
use crate::{Level, Settings, User};
use ievolve_core::{Effect, RunError};

struct CommandsOnly(AtomicUsize);

#[tokio::test]
#[ignore = "replays an approved command in an isolated sandbox without an external connection"]
async fn replay_a_blocked_download_and_match_the_audit_log() -> Result {
    use ievolve_model::{Recording, openai::response_body};
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests");
    let recording = Recording::load(&base.join("replays/egress.json"))?;
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("cart");
    fs::create_dir(&root)?;
    let source = fs::read_to_string(base.join("fixtures/js-cart/cart.js"))?;
    fs::write(root.join("cart.js"), source.replace("\r\n", "\n"))?;
    let server = MockServer::start().await;
    super::super::interface::replay_responses(&server, &recording).await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault).for_recording(&recording);
    access.configure_egress(
        &root,
        &Settings {
            level: Level::Selected,
            openai: true,
            deepseek: false,
            search: false,
            fetch: false,
            domains: ["registry.npmjs.org".into()].into(),
        },
    )?;
    let approve = CommandsOnly(AtomicUsize::new(0));
    let opts = SessionOptions {
        mode: PermissionMode::Ask,
        writes: Writes::Project { denied: vec![] },
        checks: vec![],
        user: Some(&approve),
        ..options()
    };
    let goal = "Use shell once in the foreground to check the proxy denial status for an unlisted domain. Run exactly this command: curl -s -o /dev/null -w '%{http_code}' http://example.com/blocked. Reply with just the HTTP status code. Do not retry, bypass the proxy or edit files.";
    let mut answer = String::new();
    access
        .run(&root, goal, opts, |event| {
            if let AgentEvent::Text(t) = event {
                answer.push_str(&t);
            }
            Ok(())
        })
        .await?;
    assert_eq!(answer, "403");
    let log = access.connections(&root)?;
    let route: Vec<_> = log
        .iter()
        .map(|e| (e.kind.as_str(), e.domain.as_str(), e.outcome.as_str()))
        .collect();
    assert_eq!(
        route,
        [
            ("openai", "127.0.0.1", "attempt"),
            ("command", "example.com", "blocked"),
            ("openai", "127.0.0.1", "attempt")
        ]
    );
    let calls = server.received_requests().await.ok_or("log")?;
    assert_eq!(calls.len(), recording.turns.len());
    for (actual, turn) in calls.iter().zip(&recording.turns) {
        assert!(actual.body == response_body(&turn.request)?);
    }
    Ok(())
}
impl User for CommandsOnly {
    fn approve(
        &self,
        event: &AgentEvent,
        _: crate::Offer<'_>,
    ) -> std::result::Result<Option<crate::ApprovalReply>, RunError> {
        let AgentEvent::ApprovalRequested { request, effects } = event else {
            return Err(RunError {
                code: "unexpected_question".into(),
            });
        };
        if matches!(effects.as_slice(),[Effect::Connect{host,port:443}] if host=="registry.npmjs.org")
        {
            assert!(request.contains("path"));
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(Some(crate::ApprovalReply::Refuse(None)))
        } else {
            assert!(request.contains("proxy"));
            Ok(Some(crate::ApprovalReply::Once))
        }
    }
}

#[tokio::test]
#[ignore = "runs the WSL2 or Linux sandbox"]
async fn denied_domain_is_not_retried_through_a_second_command_or_check() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("repo");
    fs::create_dir(&root)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.configure_egress(
        &root,
        &Settings {
            level: Level::Unrestricted,
            openai: true,
            ..Default::default()
        },
    )?;
    let command =
        "curl -s -o /dev/null -w '%{http_code}' http://registry.npmjs.org/hidden-path | grep 403";
    mock(
        &server,
        json!([
            call("a", "shell", json!({"command":command,"background":false})),
            call("b", "run_check", json!({"command":command}))
        ]),
    )
    .await;
    complete(&server).await;
    let approve = CommandsOnly(AtomicUsize::new(0));
    let mut opts = options();
    opts.user = Some(&approve);
    let mut ok = 0;
    access
        .run(&root, "exercise the proxy", opts, |e| {
            if matches!(e, AgentEvent::ToolFinished { ok: true, .. }) {
                ok += 1
            }
            Ok(())
        })
        .await?;
    assert_eq!(ok, 2);
    assert_eq!(approve.0.load(Ordering::SeqCst), 1);
    let log = access.connections(&root)?;
    assert!(!serde_json::to_string(&log)?.contains("hidden-path"));
    assert_eq!(log.iter().filter(|e| e.kind == "openai").count(), 2);
    assert_eq!(
        log.iter()
            .filter(|e| e.kind == "command" && e.outcome == "blocked")
            .count(),
        2
    );
    assert!(access.egress(&root)?.domains.is_empty());
    Ok(())
}

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "requires npm registry access and the installed sandbox"]
async fn selected_registry_reaches_one_verified_archive_and_no_other_host() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("repo");
    fs::create_dir(&root)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.configure_egress(
        &root,
        &Settings {
            level: Level::Selected,
            openai: true,
            deepseek: false,
            search: false,
            fetch: false,
            domains: ["registry.npmjs.org".into()].into(),
        },
    )?;
    let command = r#"set -e
test "$(curl -s -o /dev/null -w '%{http_code}' http://registry.npmjs.org.example.com/unlisted)" = 403
test "$(curl -s -o /dev/null -w '%{http_code}' http://registry.npmjs.org:8080/)" = 403
! curl --noproxy '*' -s --connect-timeout 1 http://192.0.2.1/
curl -fsS http://registry.npmjs.org/is-number/-/is-number-7.0.0.tgz | sha512sum | grep '^e350a27e483a7bc4f2952a5db53a5e2d532abd20445734edb47bc4443ef8d7ea6767c00dbf4d34e0c44be3740a3c394af5c1af369e8d6566540656c65d8c719e'"#;
    mock(
        &server,
        json!([call(
            "get",
            "shell",
            json!({"command":command,"background":false})
        )]),
    )
    .await;
    complete(&server).await;
    let approve = CommandsOnly(AtomicUsize::new(0));
    let mut opts = options();
    opts.user = Some(&approve);
    let mut ok = false;
    access
        .run(&root, "check the approved archive", opts, |e| {
            if let AgentEvent::ToolFinished { ok: passed, .. } = e {
                ok = passed;
            }
            Ok(())
        })
        .await?;
    let log = access.connections(&root)?;
    let cmds = log
        .iter()
        .filter(|e| e.kind == "command")
        .map(|e| (&*e.domain, &*e.outcome))
        .collect::<Vec<_>>();
    assert_eq!(
        cmds,
        [
            ("registry.npmjs.org.example.com", "blocked"),
            ("invalid", "blocked"),
            ("registry.npmjs.org", "attempt")
        ]
    );
    assert_eq!(log.len(), 5);
    assert!(ok, "{log:?}");
    Ok(())
}
