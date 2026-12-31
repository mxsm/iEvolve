use super::*;
use crate::{
    LaunchOptions, PermissionMode, PlanState, SessionMode, SessionOptions, ToolUpdate, User,
};
use ievolve_core::AgentEvent;
use serde_json::json;

fn message(text: &str) -> serde_json::Value {
    json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]}])
}

async fn reply(server: &MockServer, items: serde_json::Value) {
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(answer_with_calls(items))
        .up_to_n_times(1)
        .mount(server)
        .await;
}

#[tokio::test]
async fn leaving_a_plan_starts_ordinary_work_without_an_approval() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("work");
    fs::create_dir(&root)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    for text in ["Inspect tests first.", "Working."] {
        reply(&server, message(text)).await;
    }
    let mut launch = LaunchOptions::default();
    launch.choose(SessionMode::Plan);
    let mut id = String::new();
    let turn = launch.turn(false);
    access
        .run(&root, "Plan the work", turn, |event| {
            if let AgentEvent::Session { id: new } = event {
                id = new;
            }
            Ok(())
        })
        .await?;
    let state = access.plan_state(&root, &id)?;
    assert!(matches!(&state, PlanState::Proposed(text) if text.contains("Inspect tests first.")));
    // A mode without a plan does not end planning by itself.
    launch.choose(SessionMode::ReadOnly);
    access.leave_plan(&root, &id)?;
    assert_eq!(access.plan_state(&root, &id)?, PlanState::None);
    let next = SessionOptions {
        id: Some(&id),
        ..launch.turn(false)
    };
    access.run(&root, "Go on", next, |_| Ok(())).await?;
    let requests = access.watch(&root, &id)?;
    let last = String::from_utf8(requests.last().ok_or("no request")?.clone())?;
    assert!(!last.contains("The user approved the proposed plan"));
    let approve = SessionOptions {
        id: Some(&id),
        ..LaunchOptions {
            mode: PermissionMode::Ask,
            ..launch
        }
        .turn(true)
    };
    let refused = access.run(&root, "Go", approve, |_| Ok(())).await;
    assert_eq!(
        refused.err().map(|e| e.code),
        Some("no_pending_plan".into())
    );
    Ok(())
}

#[tokio::test]
async fn only_a_saved_mode_replaces_the_default_of_the_interface() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let access = temporary(temp.path(), &server, Arc::new(FakeStore::default()));
    assert_eq!(access.interface_mode()?, PermissionMode::Ask);
    for (saved, expected) in [
        (json!({"theme":"dark"}), PermissionMode::Ask),
        (json!({"mode":"read"}), PermissionMode::ReadOnly),
        (json!({"mode":"each"}), PermissionMode::Ask),
    ] {
        let old = access.consent.preferences()?;
        access
            .consent
            .replace_preferences(old.as_deref(), saved.to_string().as_bytes())?;
        assert_eq!(access.interface_mode()?, expected);
    }
    Ok(())
}

#[derive(Default)]
struct Watcher(Mutex<Vec<ToolUpdate>>);

impl User for Watcher {
    fn tool(&self, update: ToolUpdate) {
        if let Ok(mut updates) = self.0.lock() {
            updates.push(update);
        }
    }
}

#[tokio::test]
#[ignore = "needs the local command runner and helper"]
async fn command_details_reach_only_the_active_client_and_are_masked() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("work");
    fs::create_dir(&root)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    // The command builds the key and a marker, so neither appears in its text.
    let (start, end) = FAKE.split_at(FAKE.len() / 2);
    let command = format!("printf '%s%s\\n' '{start}' '{end}'; printf 'only-%s\\n' here; exit 3");
    let call = json!([{
        "type":"function_call", "call_id":"run", "name":"shell",
        "arguments":json!({"command":command,"background":false}).to_string()
    }]);
    reply(&server, call).await;
    reply(&server, message("Done.")).await;
    let watcher = Watcher::default();
    let options = SessionOptions {
        user: Some(&watcher),
        ..LaunchOptions {
            mode: PermissionMode::Auto,
            ..Default::default()
        }
        .turn(false)
    };
    let mut events = vec![];
    access
        .run(&root, "Run it", options, |event| {
            events.push(event);
            Ok(())
        })
        .await?;
    let updates = watcher.0.lock().map_err(|_| "lock")?;
    let [
        ToolUpdate::Started { id, command: shown },
        ToolUpdate::Finished {
            id: finished,
            output,
            exit,
            ok,
            hidden,
            ..
        },
    ] = updates.as_slice()
    else {
        return Err(format!("unexpected updates: {}", updates.len()).into());
    };
    assert_eq!((id.as_str(), finished.as_str()), ("run", "run"));
    assert!(shown.contains("exit 3"));
    assert_eq!((*exit, *ok, *hidden), (Some(3), false, 0));
    assert!(output.contains("only-here") && output.contains("[REDACTED]"));
    assert!(!output.contains(FAKE));
    let Some(AgentEvent::Session { id }) = events.first() else {
        return Err("missing session".into());
    };
    let live = serde_json::to_string(&events)?;
    let replayed = access.events(&root, id, 0)?;
    let replayed = serde_json::to_string(&replayed.iter().map(|u| &u.event).collect::<Vec<_>>())?;
    for text in [live, replayed] {
        assert!(!text.contains("only-here") && !text.contains("exit 3"));
    }
    Ok(())
}

#[test]
fn a_long_result_keeps_its_end_and_counts_the_rest() {
    let lines: Vec<_> = (1..=1000).map(|n| format!("line {n}")).collect();
    let result = |output: String| ievolve_core::ToolOutput {
        image: None,
        ok: true,
        output,
    };
    let body = json!({"output":lines.join("\n"),"exit":0}).to_string();
    for text in [body.clone(), format!("Nothing was saved.\n{body}")] {
        let update = ToolUpdate::finished("a", &result(text), Duration::ZERO, &FAKE.into());
        let ToolUpdate::Finished {
            output,
            hidden,
            exit,
            ..
        } = update
        else {
            panic!("expected a result");
        };
        assert_eq!(output.lines().count() + hidden, 1000);
        assert!(
            output.ends_with("line 1000") && output.starts_with(&format!("line {}", hidden + 1))
        );
        assert_eq!(exit, Some(0));
    }
    let wide = json!({"output":"文".repeat(40_000),"exit":0}).to_string();
    let update = ToolUpdate::finished("a", &result(wide), Duration::ZERO, &FAKE.into());
    assert!(matches!(update, ToolUpdate::Finished { output, .. } if output.len() <= 32 * 1024));
    // A terminal hides control codes, so they must not hide part of a key.
    let (start, end) = FAKE.split_at(FAKE.len() / 2);
    let split = format!("\u{1b}[32mok\u{1b}[0m {start}\u{1b}[0m{end}\n50%\r100%\n");
    let update = ToolUpdate::finished("a", &result(split), Duration::ZERO, &FAKE.into());
    assert!(
        matches!(update, ToolUpdate::Finished { output, .. } if output == "ok [REDACTED]\n100%")
    );
    let plain = ToolUpdate::finished(
        "a",
        &result("Not run.".into()),
        Duration::ZERO,
        &FAKE.into(),
    );
    assert!(
        matches!(plain, ToolUpdate::Finished { output, exit: None, .. } if output == "Not run.")
    );
}

#[tokio::test]
async fn the_interface_saves_its_choices_without_touching_other_settings() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("work");
    fs::create_dir(&root)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    let access = temporary(temp.path(), &server, vault.clone());
    let missing = crate::Readiness {
        key: Some(false),
        allowed: false,
    };
    assert_eq!(access.readiness(&root), missing);
    vault.save(NAME, &FAKE.into())?;
    access.set(&root, true)?;
    let ready = access.readiness(&root);
    assert_eq!((ready.key, ready.allowed), (Some(true), true));
    // A saved model does not decide about permissions.
    let local = crate::select("qwen3:1.7b", None)?;
    access.save_default_model(&local)?;
    assert_eq!(access.interface_mode()?, crate::PermissionMode::Ask);
    let prefs = access.preferences()?;
    assert_eq!(prefs.model, local.model);
    assert_eq!(
        prefs.theme,
        crate::desktop::UserPreferences::default().theme
    );
    assert_eq!(access.keeps_history(), None);
    for keep in [true, false] {
        access.keep_history(keep)?;
        assert_eq!(access.keeps_history(), Some(keep));
    }
    assert_eq!(access.preferences()?.model, local.model);
    assert!(
        server
            .received_requests()
            .await
            .is_some_and(|r| r.is_empty())
    );
    Ok(())
}
