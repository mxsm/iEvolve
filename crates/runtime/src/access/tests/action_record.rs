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
async fn pack_events_are_replayable_without_private_commands_or_prompts() -> Result {
    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, project, draft) = sample(tmp.path(), &server)?;
    Mock::given(method("POST"))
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
        let mut events = vec![];
        access
            .run_session(&project, None, GOAL, LIMITS, None, |e| {
                events.push(e);
                Ok(())
            })
            .await?;
        let Some(ievolve_core::AgentEvent::Session { id }) = events.first() else {
            return Err("session".into());
        };
        let history: Vec<_> = access
            .events(&project, id, 0)?
            .into_iter()
            .map(|u| u.event)
            .collect();
        assert_eq!(history, events);
        let values = serde_json::to_value(&events)?;
        let entries = values
            .as_array()
            .ok_or("events")?
            .iter()
            .filter_map(|e| e.get("Pack"))
            .collect::<Vec<_>>();
        assert_eq!(!entries.is_empty(), active);
        if active {
            for e in &entries {
                assert_eq!(e["id"], draft.id);
                assert_eq!(e["version"], draft.version);
                assert_eq!(e["content_sha"], draft.content_sha);
                assert_eq!(e["effect_claim"], "unproven");
                assert!(!e.to_string().contains(GUIDANCE));
                assert!(!e.to_string().contains("cart.js"));
            }
            assert!(entries.iter().any(|e| e["moment"] == "run_start"
                && e["action"] == "match"
                && e["reason"] == "path"
                && e["result"] == "apply"));
            assert!(
                entries
                    .iter()
                    .any(|e| e["action"] == "inject_guidance" && e["result"] == "supplied")
            );
            assert!(entries.iter().any(|e| e["moment"] == "before_finish"
                && e["action"] == "match"
                && e["result"] == "skip"));
        }
    }
    Ok(())
}

#[tokio::test]
async fn replay_cart_without_packs() -> Result {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/without-packs-cart.json");
    cart_turn(&path, None, Setup::OptOut).await
}

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "One paid opt-out run on a disposable cart example"]
async fn record_cart_without_packs() -> Result {
    let path = std::env::var_os("IEVOLVE_TEST_WITHOUT_PACKS_RECORD").ok_or("recording path")?;
    cart_turn(
        Path::new(&path),
        Some(super::practice::example_provider),
        Setup::OptOut,
    )
    .await
}

#[tokio::test]
async fn replay_cart_with_reserved_evidence() -> Result {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/holdout-cart.json");
    let baseline = Recording::load(&path.with_file_name("without-packs-cart.json"))?;
    let reserved = Recording::load(&path)?;
    assert!(!reserved.turns.is_empty());
    assert_eq!(reserved.turns.len(), baseline.turns.len());
    for (actual, prior) in reserved.turns.iter().zip(&baseline.turns) {
        assert!(
            response_body(&actual.request)? == response_body(&prior.request)?,
            "a holdout changed an unrelated model request"
        );
    }
    cart_turn(&path, None, Setup::Holdout).await
}

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "One paid read-only run on a disposable cart example"]
async fn record_cart_with_reserved_evidence() -> Result {
    let path = std::env::var_os("IEVOLVE_TEST_HOLDOUT_RECORD").ok_or("recording path")?;
    assert!(!Path::new(&path).try_exists()?);
    cart_turn(
        Path::new(&path),
        Some(super::practice::example_provider),
        Setup::Holdout,
    )
    .await
}

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "One paid read-only session with a disposable trial version"]
async fn record_cart_with_canary() -> Result {
    let path = std::env::var_os("IEVOLVE_TEST_CANARY_RECORD").ok_or("recording path")?;
    assert!(!Path::new(&path).try_exists()?);
    cart_turn(
        Path::new(&path),
        Some(super::practice::example_provider),
        Setup::Canary,
    )
    .await
}

#[tokio::test]
async fn replay_cart_with_canary() -> Result {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/canary-cart.json");
    cart_turn(&path, None, Setup::Canary).await
}

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "One paid read-only cart task after returning to an empty selection"]
async fn record_cart_after_rollback() -> Result {
    let path = std::env::var_os("IEVOLVE_TEST_ROLLBACK_RECORD").ok_or("recording path")?;
    assert!(!Path::new(&path).try_exists()?);
    cart_turn(
        Path::new(&path),
        Some(super::practice::example_provider),
        Setup::Rollback,
    )
    .await
}

#[tokio::test]
async fn replay_cart_after_rollback() -> Result {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/rollback-cart.json");
    let old = Recording::load(&path.with_file_name("without-packs-cart.json"))?;
    let new = Recording::load(&path)?;
    let first = |r: &Recording| -> Result<Vec<u8>> {
        Ok(response_body(
            &r.turns.first().ok_or("first request")?.request,
        )?)
    };
    assert!(
        first(&old)? == first(&new)?,
        "rollback changed the first model request"
    );
    cart_turn(&path, None, Setup::Rollback).await
}

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "One paid cart task with an approved pack and no requested edits"]
async fn record_cart_pack_metrics() -> Result {
    let path = std::env::var_os("IEVOLVE_TEST_METRICS_RECORD").ok_or("recording path")?;
    assert!(!Path::new(&path).try_exists()?);
    cart_turn(
        Path::new(&path),
        Some(super::practice::example_provider),
        Setup::Metrics,
    )
    .await
}

#[tokio::test]
async fn replay_cart_pack_metrics() -> Result {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/metrics-cart.json");
    cart_turn(&path, None, Setup::Metrics).await
}

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "One paid cart task after two simulated trial misfires"]
async fn record_cart_after_suspension() -> Result {
    let path = std::env::var_os("IEVOLVE_TEST_SUSPENSION_RECORD").ok_or("recording path")?;
    assert!(!Path::new(&path).try_exists()?);
    cart_turn(
        Path::new(&path),
        Some(super::practice::example_provider),
        Setup::Suspension,
    )
    .await
}

#[tokio::test]
async fn replay_cart_after_suspension() -> Result {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/suspension-cart.json");
    cart_turn(&path, None, Setup::Suspension).await
}

enum Setup {
    OptOut,
    Holdout,
    Canary,
    Rollback,
    Metrics,
    Suspension,
}

type ExampleProvider = fn(CloudAccess) -> Result<CloudAccess>;

async fn cart_turn(path: &Path, live: Option<ExampleProvider>, setup: Setup) -> Result {
    use crate::{Action, Control, PermissionMode, SessionOptions, Writes};
    use ievolve_core::AgentEvent;
    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, project, draft) = sample(tmp.path(), &server)?;
    let canary = matches!(setup, Setup::Canary);
    let metrics = matches!(setup, Setup::Metrics);
    let enabled = canary || metrics;
    let suspended = matches!(setup, Setup::Suspension);
    let (control, label) = match setup {
        Setup::Suspension => {
            super::pins::canary(&access, &project, &draft)?;
            let store = access.project_store(&project)?;
            let approved = store.active_packs()?.pop().ok_or("missing trial")?;
            let grant = store.approved_id(&approved)?.ok_or("missing approval")?;
            let simulated = crate::pack::Measurements {
                triggered: true,
                unchanged: Some(true),
                ..Default::default()
            };
            for task in ["first", "second"] {
                store.record_pack_use(&approved, &grant, task, &simulated)?;
            }
            assert!(store.active_packs()?.is_empty());
            (Control::default(), "Suspension")
        }
        Setup::Metrics => {
            super::pins::activate(&access, &project, &draft)?;
            (Control::default(), "Metrics")
        }
        Setup::Rollback => {
            super::pins::activate(&access, &project, &draft)?;
            let decision = access.rollback_pack(&project, &draft.id)?;
            assert_eq!(decision.selected, None);
            assert_eq!(decision.effect_claim, "unproven");
            (Control::default(), "Rollback")
        }
        Setup::Canary => {
            super::pins::canary(&access, &project, &draft)?;
            (Control::default(), "Canary")
        }
        Setup::OptOut => {
            super::pins::activate(&access, &project, &draft)?;
            (Control::default().without_packs(), "Opt out")
        }
        Setup::Holdout => {
            super::eval_holdout::reserve(&access, &project)?;
            (Control::default(), "Holdout")
        }
    };
    let (access, record) = if let Some(provider) = live {
        let output = crate::review::recording(&project.canonicalize()?, path)?;
        (provider(access)?, Some(output))
    } else {
        let recording = Recording::load(path)?;
        super::interface::replay_responses(&server, &recording).await;
        (access.for_recording(&recording), None)
    };
    let task = Action::Run {
        goal: GOAL,
        options: SessionOptions {
            id: None,
            limits: LIMITS,
            record: record.as_deref(),
            mode: if metrics {
                PermissionMode::Ask
            } else {
                PermissionMode::ReadOnly
            },
            writes: if metrics {
                Writes::Project { denied: vec![] }
            } else {
                Writes::Disabled
            },
            checks: vec![],
            remove_checks: vec![],
            plan: false,
            approve_plan: false,
            user: None,
        },
    };
    let mut usage = Vec::new();
    let mut applied = false;
    let mut notices = 0;
    let result = access
        .act_controlled(&project, task, control, |update| {
            match update.event {
                AgentEvent::PackNotice {
                    pack,
                    version,
                    effect_claim,
                    reason,
                    recovery,
                } => {
                    assert!(suspended);
                    assert_eq!((pack.as_str(), version), (draft.id.as_str(), draft.version));
                    assert_eq!(effect_claim, "unproven");
                    assert_eq!(reason, "misfires");
                    assert!(!recovery.is_empty());
                    notices += 1;
                }
                AgentEvent::Pack(event) if enabled => {
                    assert_eq!(event.id, draft.id);
                    assert_eq!(event.effect_claim, "unproven");
                    applied |= event.action == "match" && event.result == "apply";
                }
                AgentEvent::Pack(_) | AgentEvent::Question { .. } => {
                    panic!("unexpected pack or prompt")
                }
                AgentEvent::Usage {
                    tokens,
                    usd_micros: Some(cost),
                } => usage.push((tokens, cost)),
                _ => {}
            }
            Ok(())
        })
        .await;
    let input: u64 = usage.iter().map(|(t, _)| t.input).sum();
    let output: u64 = usage.iter().map(|(t, _)| t.output).sum();
    let cost: u64 = usage.iter().map(|(_, cost)| cost).sum();
    if live.is_some() {
        eprintln!(
            "{label}, {} receipts, {cost} microdollars, {input} input and {output} output tokens",
            usage.len()
        );
    }
    result?;
    assert_eq!(applied, enabled);
    assert_eq!(notices, usize::from(suspended));
    let history = access.pack_uses(&project, &draft.id)?;
    if suspended {
        assert_eq!(history.len(), 2);
        assert!(history.iter().all(|row| row.misfire()));
    } else if metrics {
        assert_eq!(history.len(), 1);
        let row = &history[0];
        assert!(row.measured.triggered);
        assert_eq!(row.measured.unchanged, Some(true));
        assert!(row.misfire() && !row.wrong);
        assert!(row.measured.estimated_tokens > 0);
        assert_eq!(row.measured.extra_tokens, 0);
        assert_eq!(row.effect_claim, "unproven");
        let marked = access.mark_pack_wrong(&project, &draft.id, row.number)?;
        assert!(marked.misfire() && marked.wrong);
        assert_eq!(access.pack_uses(&project, &draft.id)?, [marked]);
    } else {
        assert!(history.is_empty());
    }
    if canary {
        let store = access.project_store(&project)?;
        let target = store.approval_target(&draft.id, draft.version)?;
        assert_eq!(target.uses, 0, "a read-only run cannot promote a canary");
    }
    let recording = Recording::load(path)?;
    assert_eq!(recording.turns.len(), usage.len());
    assert!(cost <= LIMITS.usd_micros);
    let sent = server.received_requests().await.ok_or("requests")?;
    if live.is_none() {
        assert_eq!(sent.len(), recording.turns.len());
    }
    for (index, turn) in recording.turns.iter().enumerate() {
        let body = response_body(&turn.request)?;
        check_request(&body, &draft, enabled)?;
        if suspended {
            let text = std::str::from_utf8(&body)?;
            assert!(
                !text.contains("misfires")
                    && !text.contains("PackNotice")
                    && !text.contains(&draft.id)
            );
        }
        assert!(!std::str::from_utf8(&body)?.contains("SEALED_EVAL_PRIVATE"));
        super::eval_holdout::assert_separate(&body, GOAL)?;
        if live.is_none() {
            assert!(
                sent[index].body == body,
                "{label} request {} changed",
                index + 1
            );
        }
    }
    Ok(())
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
        .for_recording(&recording)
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
