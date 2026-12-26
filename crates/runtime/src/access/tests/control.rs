use super::*;
use crate::{Control, DEFAULT_LIMITS};
use ievolve_core::AgentEvent;

#[test]
fn controls_and_job_updates_reach_the_other_end() {
    let ui = Control::default();
    let worker = ui.clone();
    worker.jobs_changed(vec!["1 build".into()]);
    assert_eq!(ui.jobs(), ["1 build"]);
    assert!(!worker.cancelled());
    ui.cancel();
    assert!(worker.cancelled());
    assert!(!Control::default().cancelled());
}

#[tokio::test]
async fn a_second_terminal_can_follow_but_neither_control_nor_undo_even_while_idle() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("repo");
    fs::create_dir(&project)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let writer = temporary(temp.path(), &server, vault.clone());
    let reader = temporary(temp.path(), &server, vault);
    assert!(writer.claim(&project, None).is_err());
    writer.set(&project, true)?;
    let (controller, id) = writer.claim(&project, None)?;
    assert_eq!(
        reader
            .claim(&project, Some(&id))
            .err()
            .ok_or("claimed twice")?
            .code,
        "session_busy"
    );
    assert_eq!(
        reader
            .undo(&project, &id, 1)
            .err()
            .ok_or("reader undo")?
            .code,
        "session_busy"
    );
    let run = reader
        .run_session(&project, Some(&id), "no", DEFAULT_LIMITS, None, |_| Ok(()))
        .await;
    assert_eq!(run.err().ok_or("reader controlled")?.code, "session_busy");
    Mock::given(method("POST")).and(path("/v1/responses"))
        .respond_with(answer_with_calls(serde_json::json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Hello"}]}])))
        .expect(1).mount(&server).await;
    controller
        .run_session(&project, Some(&id), "hi", DEFAULT_LIMITS, None, |_| Ok(()))
        .await?;
    let mut subscription = reader.follow(&project, &id, 0);
    assert_eq!(
        subscription.next().await?.event,
        AgentEvent::Session { id: id.clone() }
    );
    assert!(reader.claim(&project, Some(&id)).is_err());
    drop(controller);
    let (next, _) = reader.claim(&project, Some(&id))?;
    next.undo(&project, &id, 1)?;
    let events = reader.events(&project, &id, 0)?;
    assert!(events.len() >= 3);
    assert!(matches!(
        events.last().map(|u| &u.event),
        Some(AgentEvent::Rewound { message: 1 })
    ));
    Ok(())
}
