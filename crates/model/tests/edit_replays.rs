use std::path::Path;

use futures_executor::block_on;
use ievolve_core::{ModelEvent, ModelProvider, Stop};
use ievolve_model::{Recording, Replay, openai::PriceTable};
use serde_json::Value;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[test]
fn default_matches_the_selected_trial() -> Result<()> {
    let recording = Recording::load(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/config-terra.json"),
    )?;
    assert_eq!(recording.model, ievolve_model::openai::DEFAULT_MODEL);
    assert_eq!(recording.effort, ievolve_model::openai::DEFAULT_EFFORT);
    let tool: Value = serde_json::from_str(recording.turns[0].request.tools[0].get())?;
    assert_eq!(tool["name"], "search_replace");
    Ok(())
}

#[test]
fn replay_the_config_change_with_both_edit_formats() -> Result<()> {
    for (format, kind, model, expected_micros) in [
        ("replace", "function_call", "gpt-6.2-sol", 1320),
        ("patch", "apply_patch_call", "gpt-6.2-sol", 3830),
        ("terra", "function_call", "gpt-6.1-terra", 640),
    ] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../tests/replays/config-{format}.json"));
        let data = Recording::load(&path)?;
        assert_eq!(data.model, model);
        assert_eq!(data.effort, "medium");
        assert_eq!(data.turns.len(), 2);
        let replay = Replay::new(data.clone())?;
        let mut request = data.turns[0].request.clone();
        let mut total = 0;
        let mut called = false;
        for (index, turn) in data.turns.iter().enumerate() {
            let mut stream = block_on(replay.stream(&request))?;
            let mut events = Vec::new();
            while let Some(event) = block_on(stream.next()) {
                let event = event?;
                match &event {
                    ModelEvent::Item(item) => {
                        let value: Value = serde_json::from_str(item.raw.get())?;
                        assert!(value.get("id").is_none());
                        if value["type"] == kind {
                            assert_eq!(index, 0);
                            assert_eq!(value["call_id"], "fixture1");
                            if kind == "function_call" {
                                assert_eq!(value["name"], "search_replace");
                                let args: Value = serde_json::from_str(
                                    value["arguments"].as_str().ok_or("arguments")?,
                                )?;
                                assert_eq!(args["path"], "client.ini");
                                assert_eq!(args["old"], "retries = 2");
                                assert_eq!(args["new"], "retries = 5");
                            } else {
                                let op = &value["operation"];
                                assert_eq!(op["type"], "update_file");
                                assert_eq!(op["path"], "client.ini");
                                assert!(
                                    op["diff"]
                                        .as_str()
                                        .ok_or("diff")?
                                        .contains("-retries = 2\n+retries = 5")
                                );
                            }
                            called = true;
                        }
                        request.items.push(item.clone());
                    }
                    ModelEvent::Finished { stop, usage } => {
                        assert_eq!(*stop, Stop::Complete);
                        total += PriceTable::default().estimate(&data.model, usage)?;
                    }
                    _ => {}
                }
                events.push(event);
            }
            assert_eq!(events, turn.events);
            if index == 0 {
                let result = data.turns[1].request.items.last().ok_or("tool result")?;
                let tool: Value = serde_json::from_str(result.raw.get())?;
                assert_eq!(tool["type"], format!("{kind}_output"));
                assert_eq!(tool["call_id"], "fixture1");
                request.items.push(result.clone());
            }
        }
        assert!(called);
        assert_eq!(total, expected_micros);
        assert_eq!(replay.remaining()?, 0);
    }
    Ok(())
}
