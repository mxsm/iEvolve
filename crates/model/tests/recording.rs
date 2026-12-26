use futures_executor::block_on;
use ievolve_core::*;
use ievolve_model::{Recording, Replay, Turn, encode};
use ievolve_testkit::FakeModel;
use std::path::Path;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn request() -> Result<ModelRequest> {
    Ok(ModelRequest {
        model: "fixture".into(),
        effort: "none".into(),
        max_output_tokens: 128,
        tools: [].into(),
        items: vec![encode(NewInput::User(
            "How does rust-count handle empty lines?".into(),
        ))?],
    })
}

fn collect(provider: &dyn ModelProvider, req: &ModelRequest) -> Result<Vec<ModelEvent>> {
    let mut stream = block_on(provider.stream(req))?;
    let mut events = Vec::new();
    while let Some(event) = block_on(stream.next()) {
        events.push(event?);
    }
    Ok(events)
}

fn fixture() -> Result<Recording> {
    let item = serde_json::from_str(
        r#"{ "type":"message", "role":"assistant", "content":"It skips them.", "number":1.00 }"#,
    )?;
    let model = FakeModel::new([vec![
        Ok(ModelEvent::Text("It skips ".into())),
        Ok(ModelEvent::Text("them.".into())),
        Ok(ModelEvent::Item(item)),
        Ok(ModelEvent::Finished {
            stop: Stop::Complete,
            usage: Usage::default(),
        }),
    ]]);
    let req = request()?;
    let events = collect(&model, &req)?;
    Ok(Recording {
        model: req.model.clone(),
        effort: req.effort.clone(),
        date: "2026-12-26".into(),
        turns: vec![Turn {
            request: req,
            events,
        }],
    })
}

#[test]
fn round_trip_matches_two_independent_replays() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("trial.json");
    let original = fixture()?;
    original.save(&path)?;
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/rust-count.json");
    for source in [&path, &golden] {
        for _ in 0..2 {
            let replay = Replay::new(Recording::load(source)?)?;
            assert_eq!(collect(&replay, &request()?)?, original.turns[0].events);
            assert_eq!(replay.remaining()?, 0);
        }
    }
    Ok(())
}

#[test]
fn never_replaces_a_recording_with_private_content() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("trial.json");
    let mut recording = fixture()?;
    recording.save(&path)?;
    let before = std::fs::read(&path)?;
    for raw in [
        r#"{"type":"message","request_id":"private"}"#,
        r#"{"type":"message","text":"Bearer private","text":"harmless"}"#,
        r#"{"type":"message","\u0068eaders":{}}"#,
        r#"{"type":"message","ghp_sensitive":"key"}"#,
        r#"{"type":"message","headers":{"Authorization":"private"}}"#,
        r#"{"type":"reasoning","encrypted_content":"private"}"#,
        r#"{"type":"message","content":"sk-test-fake-not-a-real-credential-000000"}"#,
    ] {
        recording.turns[0].request.items[0] = serde_json::from_str(raw)?;
        assert!(recording.save(&path).is_err());
        assert_eq!(std::fs::read(&path)?, before);
    }
    Ok(())
}
