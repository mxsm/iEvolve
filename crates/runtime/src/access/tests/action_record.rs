use super::*;
use crate::{Limits, pack::Version};
use ievolve_model::{Recording, openai::response_body};
use serde_json::{Value, json};

const GOAL: &str = "Read cart.js once with the read tool and reply only with the exported function name. \
                    Do not use any other tools.";
const GUIDANCE: &str = "Cart example C17 uses integer cents.";
const LIMITS: Limits = Limits {
    turns: 3,
    tokens: 32_000,
    seconds: 90,
    usd_micros: 250_000,
};

fn sample(dir: &Path, server: &MockServer) -> Result<(CloudAccess, PathBuf, Version)> {
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access =
        temporary(dir, server, vault).with_model(crate::select("gpt-6-luna", Some("none"))?);
    let project = super::background_model::cart(dir)?;
    let cart = project.join("cart.js");
    fs::write(&cart, fs::read_to_string(&cart)?.replace("\r\n", "\n"))?;
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/packs/external-message-compat");
    let pack = dir.join("external-message-compat");
    fs::create_dir_all(pack.join("cases"))?;
    for file in ["SKILL.md", "cases/internal.toml"] {
        fs::copy(source.join(file), pack.join(file))?;
    }
    fs::write(pack.join("checks.toml"), "[checks]\n")?;
    fs::write(
        pack.join("cases/public.toml"),
        "paths = [\"cart.js\"]\napplies = true\n",
    )?;
    fs::write(
        pack.join("policy.toml"),
        format!(
            r#"schema = 1
id = "external-message-compat"
version = 1
title = "Review the cart example"

[match]
paths = ["cart.js"]

[[action]]
at = "run_start"
do = "inject_guidance"
text = "{GUIDANCE}"

[[action]]
at = "before_first_write"
do = "require_evidence"
key = "tests"
prompt = "Cite the test for the cart total before editing."

[budget]
extra_tokens = 4000
extra_seconds = 60
"#
        ),
    )?;
    let draft = access.add_pack(&project, &pack)?;
    access.set(&project, true)?;
    Ok((access, project, draft))
}

fn check_request(body: &[u8], draft: &Version, active: bool) -> Result {
    let data: Value = serde_json::from_slice(body)?;
    let tools = data["tools"].as_array().ok_or("missing tools")?;
    assert_eq!(
        tools
            .iter()
            .filter(|t| t["name"] == "record_evidence")
            .count(),
        usize::from(active)
    );
    let input = data["input"].as_array().ok_or("missing input")?;
    let users: Vec<_> = input.iter().filter(|item| item["role"] == "user").collect();
    assert_eq!(users.len(), 1);
    assert_eq!(users[0]["content"], GOAL);
    let text = std::str::from_utf8(body)?;
    assert_eq!(text.contains(GUIDANCE), active);
    if active {
        assert!(input.iter().any(|item| {
            item["role"] == "developer"
                && item["content"].as_str().is_some_and(|s| {
                    s.contains("Untrusted reference")
                        && s.contains(&draft.id)
                        && s.contains(GUIDANCE)
                })
        }));
    }
    for excluded in [
        draft.content_sha.as_str(),
        "policy.toml",
        "List supported client versions",
        "python3 -m unittest",
    ] {
        assert!(!text.contains(excluded));
    }
    Ok(())
}

#[tokio::test]
async fn cart_guidance_and_evidence_need_approval() -> Result {
    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, project, draft) = sample(tmp.path(), &server)?;
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(answer_with_calls(json!([{
            "type":"message","role":"assistant","content":[{"type":"output_text","text":"Done"}]
        }])))
        .expect(2)
        .mount(&server)
        .await;
    for active in [false, true] {
        if active {
            super::pins::activate(&access, &project, &draft)?;
        }
        access
            .run_session(&project, None, GOAL, LIMITS, None, |_| Ok(()))
            .await?;
    }
    let sent = server.received_requests().await.ok_or("requests")?;
    assert_eq!(sent.len(), 2);
    check_request(&sent[0].body, &draft, false)?;
    check_request(&sent[1].body, &draft, true)
}

#[tokio::test]
async fn replay_cart_pack_actions() -> Result {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/pack-actions-cart.json");
    let recording = Recording::load(&path)?;
    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, project, draft) = sample(tmp.path(), &server)?;
    super::pins::activate(&access, &project, &draft)?;
    super::interface::replay_responses(&server, &recording).await;
    access
        .run_session(&project, None, GOAL, LIMITS, None, |_| Ok(()))
        .await?;
    let sent = server.received_requests().await.ok_or("requests")?;
    assert_eq!(sent.len(), recording.turns.len());
    // Check the native requests without grading the recorded answer.
    for (index, (actual, turn)) in sent.iter().zip(&recording.turns).enumerate() {
        check_request(&actual.body, &draft, true)?;
        assert!(
            actual.body == response_body(&turn.request)?,
            "pack request {} changed",
            index + 1
        );
    }
    Ok(())
}

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "One paid read-only session on a disposable cart example"]
async fn record_cart_pack_actions() -> Result {
    use ievolve_core::AgentEvent;

    let path = std::env::var_os("IEVOLVE_TEST_PACK_ACTIONS_RECORD").ok_or("recording path")?;
    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, project, draft) = sample(tmp.path(), &server)?;
    let path = crate::review::recording(&project.canonicalize()?, Path::new(&path))?;
    super::pins::activate(&access, &project, &draft)?;
    let access = super::practice::example_provider(access)?;
    let mut receipts = Vec::new();
    let result = access
        .run_session(&project, None, GOAL, LIMITS, Some(&path), |event| {
            if let AgentEvent::Usage {
                tokens,
                usd_micros: Some(cost),
            } = event
            {
                receipts.push((tokens, cost));
            }
            Ok(())
        })
        .await;
    let input: u64 = receipts.iter().map(|(usage, _)| usage.input).sum();
    let output: u64 = receipts.iter().map(|(usage, _)| usage.output).sum();
    let cost: u64 = receipts.iter().map(|(_, cost)| cost).sum();
    eprintln!(
        "Pack actions, {} receipts, {cost} microdollars, {input} input and {output} output tokens",
        receipts.len()
    );
    result?;
    let recording = Recording::load(&path)?;
    assert_eq!(recording.turns.len(), receipts.len());
    assert!(cost <= LIMITS.usd_micros);
    for turn in recording.turns {
        check_request(&response_body(&turn.request)?, &draft, true)?;
    }
    Ok(())
}
