use super::super::{Result, background_model};
use crate::pack::judge;
use ievolve_core::{ModelEvent, ModelRequest, Stop};
use ievolve_model::{Recording, Replay};
use ievolve_policy::pack::trigger::{Answer, FileDiff};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn cart_request(root: &Path) -> Result<(PathBuf, ModelRequest)> {
    let project = background_model::cart(root)?;
    let sample =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/packs/external-message-compat");
    let folder = root.join("external-message-compat");
    fs::create_dir_all(folder.join("cases"))?;
    for name in [
        "SKILL.md",
        "policy.toml",
        "checks.toml",
        "cases/internal.toml",
        "cases/public.toml",
    ] {
        fs::copy(sample.join(name), folder.join(name))?;
    }
    let pack = crate::pack::check_pack(&folder)?;
    let question = pack.question().ok_or("missing sample question")?;
    // Preserve the exact replay input across CRLF and LF checkouts.
    let cart = fs::read_to_string(project.join("cart.js"))?.replace("\r\n", "\n");
    let selection = crate::select("gpt-6-luna", Some("none"))?;
    let request = judge::request(
        &selection,
        question,
        &[FileDiff {
            path: "cart.js",
            diff: cart.as_bytes(),
        }],
    )?;
    assert!(request.tools.is_empty());
    let [item] = request.items.as_slice() else {
        return Err("expected one isolated prompt".into());
    };
    let message: serde_json::Value = serde_json::from_str(item.raw.get())?;
    let text = message["content"].as_str().ok_or("expected plain text")?;
    let (_, data) = text.split_once('\n').ok_or("missing change data")?;
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(data)?,
        serde_json::json!({"question":question, "files":[{"path":"cart.js","change":cart}]})
    );
    for forbidden in [
        pack.id(),
        "content_sha",
        "decided_by",
        "approval",
        "policy.toml",
        "replay-old-messages",
        "python3 -m unittest",
        "supported_versions",
        "cart.test.js",
    ] {
        assert!(!text.contains(forbidden));
    }
    Ok((project, request))
}

#[tokio::test]
async fn replay_cart_pack_question() -> Result {
    let dir = tempfile::tempdir()?;
    let (_, request) = cart_request(dir.path())?;
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/pack-question-cart.json");
    let run = Recording::load(&path)?;
    let [turn] = run.turns.as_slice() else {
        return Err("expected a single question".into());
    };
    let [
        ModelEvent::Item(item),
        ModelEvent::Finished {
            stop: Stop::Complete,
            usage,
        },
    ] = turn.events.as_slice()
    else {
        return Err("expected one complete answer".into());
    };
    assert!(usage.input > 0 && usage.output > 0);
    // Preserve the actual answer, even if the model classified the example incorrectly.
    let reply = crate::background::model::output(item)?;
    let observed =
        serde_json::from_value(serde_json::Value::String(reply.trim().to_ascii_lowercase()))
            .unwrap_or(Answer::Uncertain);
    let replay = Replay::new(run)?;
    assert_eq!(judge::classify(&replay, &request, None).await?, observed);
    assert_eq!(replay.remaining()?, 0);
    Ok(())
}

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "One paid classification request for a disposable cart example"]
async fn record_cart_pack_question() -> Result {
    use super::super::{FakeStore, practice::example_provider, temporary};
    use crate::{Limits, capture::Capture, meter::Meter};
    use ievolve_core::{AgentEvent, ModelError};
    use std::sync::{Arc, Mutex, OnceLock};

    let path = std::env::var_os("IEVOLVE_TEST_PACK_QUESTION_RECORD").ok_or("recording path")?;
    let dir = tempfile::tempdir()?;
    let (project, request) = cart_request(dir.path())?;
    let path = crate::review::recording(&project, Path::new(&path))?;
    let server = wiremock::MockServer::start().await;
    let access = example_provider(temporary(
        dir.path(),
        &server,
        Arc::new(FakeStore::default()),
    ))?;
    access.set(&project, true)?;
    let meter = Meter::limited(Limits {
        turns: 1,
        usd_micros: 100_000,
        tokens: 8_000,
        seconds: 60,
    });
    let deadline = meter.deadline();
    let meter = Arc::new(Mutex::new(meter));
    let capture = Capture::default();
    let sent = capture.clone();
    // The meter can refund an unbilled failure. Still send this example only once.
    let once = OnceLock::new();
    let client = access.metered_transport(
        &project,
        None,
        meter.clone(),
        move |safe| sent.sent(safe),
        move || once.set(()).map_err(|_| ModelError::InvalidItem),
    )?;
    let answer = tokio::time::timeout_at(
        deadline.into(),
        judge::classify(&client, &request, Some(&capture)),
    )
    .await??;
    capture.save(&path)?;
    let receipts = meter.lock().map_err(|_| "meter unavailable")?.receipts();
    let [
        AgentEvent::Usage {
            tokens,
            usd_micros: Some(cost),
        },
    ] = receipts.as_slice()
    else {
        return Err("expected one usage receipt".into());
    };
    eprintln!(
        "Pack question {answer:?}, {cost} microdollars, {} input and {} output tokens",
        tokens.input, tokens.output
    );
    assert!(tokens.input > 0 && tokens.output > 0);
    assert_eq!(
        *cost,
        ievolve_model::openai::PriceTable::default().estimate(&request.model, tokens)?
    );
    Ok(())
}
