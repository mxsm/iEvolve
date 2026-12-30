//! Exercise the actual Codex opening brief through a read-only model session.
//! The host's independent checks and evidence decisions are tested separately.
use super::*;
#[cfg(feature = "live")]
use crate::access::tests::example_provider;
use crate::access::tests::replay_responses;
use ievolve_core::AgentEvent;
use ievolve_model::{Recording, openai::response_body};
use wiremock::MockServer;

const LIMITS: crate::Limits = crate::Limits {
    turns: 3,
    tokens: 32_000,
    seconds: 90,
    usd_micros: 250_000,
};

#[tokio::test]
async fn replay_external_pack_cart() -> Test {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/external-pack-cart.json");
    cart(&path, None, false).await
}

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "One paid read-only session with the external cart brief"]
async fn record_external_pack_cart() -> Test {
    let path = std::env::var_os("IEVOLVE_TEST_EXTERNAL_PACK_RECORD").ok_or("recording path")?;
    cart(Path::new(&path), Some(example_provider), false).await
}

#[tokio::test]
async fn replay_desktop_brief_without_the_omitted_pack() -> Test {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/desktop-brief.json");
    cart(&path, None, true).await
}

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "One paid read-only session with the desktop worker brief"]
async fn record_desktop_brief() -> Test {
    let path = std::env::var_os("IEVOLVE_TEST_DIALOG_RECORD").ok_or("recording path")?;
    assert!(!Path::new(&path).try_exists()?);
    cart(Path::new(&path), Some(example_provider), true).await
}

fn opening(worker: &Path, desktop: bool) -> Test<String> {
    let host = tempfile::tempdir()?;
    let root = host.path().join("cart");
    let access = isolated(host.path())?;
    let version = sample(host.path(), &access, &root, CHECK)?;
    activate(&access, &root, &version)?;
    let scope = desktop.then(ievolve_supervisor::TaskScope::default);
    let mut packs = Packs::selected(&access, &root, GOAL, "codex", false, scope.as_ref())?;
    let mut brief = Brief::selected(&access, &root, GOAL, &[], Audience::Cloud, scope.as_ref())?;
    let mut launch = json!({});
    packs.prepare(&mut brief, &mut launch)?;
    assert_eq!(launch.to_string().contains(CHECK), !desktop);
    assert!(brief.prompt.contains(GOAL));
    for reference in [
        "cart-review",
        "Amounts are integer cents.",
        "Cite the cart function declaration.",
        "record_evidence",
        "final reply",
    ] {
        assert_eq!(brief.prompt.contains(reference), !desktop);
    }
    for private in [
        "task MCP",
        "policy.toml",
        "checks.toml",
        CHECK,
        "approval",
        "approved",
        "active_version",
        "content_sha",
        "matched_at_start",
        &version.content_sha,
    ] {
        assert!(!brief.prompt.contains(private));
    }
    fs::create_dir(worker)?;
    fs::copy(root.join("cart.js"), worker.join("cart.js"))?;
    Ok(brief.prompt)
}

type ExampleProvider = fn(CloudAccess) -> Test<CloudAccess>;

async fn cart(path: &Path, live: Option<ExampleProvider>, desktop: bool) -> Test {
    run_brief(path, live, desktop, |project| opening(project, desktop)).await
}

fn comparison_opening(project: &Path) -> Test<String> {
    let host = tempfile::tempdir()?;
    let source = host.path().join("cart");
    let access = isolated(host.path())?;
    let cart = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/js-cart/cart.js");
    fs::create_dir(&source)?;
    fs::write(
        source.join("cart.js"),
        fs::read_to_string(cart)?.replace("\r\n", "\n"),
    )?;
    access.set(&source, true)?;
    let checks = [ievolve_core::Check {
        shell: ievolve_core::CheckShell::PosixSh,
        requirement: "Keep the public cart function".into(),
        command: "grep -q totalCents cart.js".into(),
    }];
    let scope = ievolve_supervisor::TaskScope {
        ask: true,
        ..Default::default()
    };
    let brief = Brief::selected(
        &access,
        &source,
        "Use the read tool once on cart.js. Report the exported name and the item property used for the number of units. Do not use other tools.",
        &checks,
        Audience::Cloud,
        Some(&scope),
    )?;
    assert!(brief.prompt.contains("Keep the public cart function"));
    assert!(!brief.prompt.contains("other candidate"));
    fs::create_dir(project)?;
    fs::copy(source.join("cart.js"), project.join("cart.js"))?;
    Ok(brief.prompt)
}

#[tokio::test]
async fn comparison_replays_one_isolated_brief_with_the_shared_checks() -> Test {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/desktop-comparison.json");
    run_brief(&path, None, true, comparison_opening).await
}

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "one paid read-only sample with the shared comparison checks"]
async fn record_desktop_comparison() -> Test {
    let path = std::env::var_os("IEVOLVE_TEST_DIALOG_RECORD").ok_or("recording path")?;
    assert!(!Path::new(&path).try_exists()?);
    run_brief(
        Path::new(&path),
        Some(example_provider),
        true,
        comparison_opening,
    )
    .await
}

async fn run_brief(
    path: &Path,
    live: Option<ExampleProvider>,
    desktop: bool,
    build: impl FnOnce(&Path) -> Test<String>,
) -> Test {
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("cart");
    let prompt = build(&project)?;
    let server = MockServer::start().await;
    let mut access = isolated(tmp.path())?.with_model(crate::select("gpt-6-luna", Some("none"))?);
    access.bundled_skills = &[];
    access.endpoint = server.uri();
    access.set(&project, true)?;
    assert!(access.pack_versions(&project)?.is_empty());
    let (access, record) = if let Some(provider) = live {
        let output = crate::review::recording(&project.canonicalize()?, path)?;
        (provider(access)?, Some(output))
    } else {
        access
            .credentials
            .save(crate::access::NAME, &"synthetic-only-credential".into())?;
        let recording = Recording::load(path)?;
        replay_responses(&server, &recording).await;
        (access.for_recording(&recording), None)
    };

    let mut receipts = Vec::new();
    let result = access
        .run_session(
            &project,
            None,
            &prompt,
            LIMITS,
            record.as_deref(),
            |event| {
                match event {
                    AgentEvent::Pack(_) => panic!("worker received a pack"),
                    AgentEvent::Usage {
                        tokens,
                        usd_micros: Some(cost),
                    } => receipts.push((tokens, cost)),
                    _ => {}
                }
                Ok(())
            },
        )
        .await;
    let cost: u64 = receipts.iter().map(|(_, cost)| cost).sum();
    if live.is_some() {
        let input: u64 = receipts.iter().map(|(tokens, _)| tokens.input).sum();
        let output: u64 = receipts.iter().map(|(tokens, _)| tokens.output).sum();
        eprintln!(
            "External pack, {} receipts, {cost} microdollars, {input} input and {output} output tokens",
            receipts.len()
        );
    }
    result?;
    let recording = Recording::load(path)?;
    assert_eq!(recording.model, "gpt-6-luna");
    assert_eq!(recording.effort, "none");
    assert_eq!(recording.turns.len(), receipts.len());
    assert!(cost <= LIMITS.usd_micros);
    let sent = server.received_requests().await.ok_or("requests")?;
    if live.is_none() {
        assert_eq!(sent.len(), recording.turns.len());
    }
    for (index, turn) in recording.turns.iter().enumerate() {
        let body = response_body(&turn.request)?;
        let request: Value = serde_json::from_slice(&body)?;
        let input = request["input"].as_array().ok_or("missing input")?;
        let mut users = input.iter().filter(|item| item["role"] == "user");
        assert_eq!(users.next().ok_or("missing user")?["content"], prompt);
        assert!(users.next().is_none());
        assert!(!std::str::from_utf8(&body)?.contains(CHECK));
        if desktop {
            assert!(!std::str::from_utf8(&body)?.contains("cart-review"));
        }
        let tools = request["tools"].as_array().ok_or("missing tools")?;
        assert!(tools.iter().all(|tool| tool["name"] != "record_evidence"));
        if live.is_none() {
            assert!(sent[index].body == body, "request {} changed", index + 1);
        }
    }
    Ok(())
}
