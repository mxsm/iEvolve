use super::*;
use ievolve_kernel::{Control, run_controlled};
use std::time::Duration;
use tokio::time::Instant;

fn until(control: &Control) -> (std::time::Instant, &Control) {
    (
        (Instant::now() + Duration::from_secs(30)).into_std(),
        control,
    )
}

#[tokio::test]
async fn steering_follows_every_tool_result_in_the_batch_exactly_once() -> Test {
    let control = Control::default();
    let tools: Vec<Arc<dyn Tool>> = vec![
        Probe::new()?,
        Probe::named("write", RetrySafety::CheckFirst)?,
    ];
    let model = FakeModel::new([
        vec![
            Ok(ModelEvent::Item(call("a", "a")?)),
            Ok(ModelEvent::Item(named_call("b", "write", "file_change")?)),
            Ok(finished(Stop::Complete, 1)),
        ],
        vec![
            Ok(ModelEvent::Text("done".into())),
            Ok(finished(Stop::Complete, 1)),
        ],
    ]);
    let handle = control.clone();
    run_controlled(
        &model,
        &tools,
        request(&model, &tools)?,
        LIMITS,
        |_| Ok(1),
        move |e| {
            if let AgentEvent::ToolStarted { id, .. } = e {
                handle.steer(format!("extra {id}"));
            }
            Ok(())
        },
        until(&control),
    )
    .await?;
    let requests = model.requests()?;
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[1].items[3..],
        [
            model.encode(NewInput::ToolResult {
                call_id: "a".into(),
                output: "result a".into()
            })?,
            model.encode(NewInput::ToolResult {
                call_id: "b".into(),
                output: "result b".into()
            })?,
            model.encode(NewInput::User("extra a".into()))?,
            model.encode(NewInput::User("extra b".into()))?,
        ]
    );
    assert!(control.take_pending().is_empty());
    Ok(())
}

#[tokio::test]
async fn steering_during_a_text_only_reply_continues_within_the_same_budget() -> Test {
    for turns in [1, 2] {
        let control = Control::default();
        let reply = item(json!({"type":"message","content":"first"}))?;
        let model = FakeModel::new([
            vec![
                Ok(ModelEvent::Item(reply.clone())),
                Ok(finished(Stop::Complete, 1)),
            ],
            vec![
                Ok(ModelEvent::Text("last".into())),
                Ok(finished(Stop::Complete, 1)),
            ],
        ]);
        let result = run_controlled(
            &model,
            &[],
            request(&model, &[])?,
            Limits { turns, ..LIMITS },
            |_| Ok(1),
            |event| {
                if event == AgentEvent::Text("first".into()) {
                    control.steer("follow up".into());
                }
                Ok(())
            },
            until(&control),
        )
        .await;
        let requests = model.requests()?;
        assert_eq!(requests.len(), turns as usize);
        if turns == 1 {
            assert!(result.is_err_and(|e| e.code == "turn_limit"));
            assert_eq!(control.take_pending(), ["follow up"]);
        } else {
            result?;
            assert_eq!(
                requests[1].items[1..],
                [reply, model.encode(NewInput::User("follow up".into()))?]
            );
        }
        assert!(control.take_pending().is_empty());
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn cancel_wakes_stalled_provider_and_stream_before_the_deadline() -> Test {
    struct Blocked(bool);
    impl ModelProvider for Blocked {
        fn encode(&self, _: NewInput) -> Result<Item, ModelError> {
            Err(ModelError::InvalidItem)
        }
        fn stream<'a>(
            &'a self,
            _: &'a ModelRequest,
        ) -> BoxFut<'a, Result<Box<dyn ModelStream>, ModelError>> {
            Box::pin(async move {
                if self.0 {
                    std::future::pending::<()>().await;
                }
                Ok(Box::new(Blocked(false)) as Box<dyn ModelStream>)
            })
        }
    }
    impl ModelStream for Blocked {
        fn next(&mut self) -> BoxFut<'_, Option<Result<ModelEvent, ModelError>>> {
            Box::pin(std::future::pending())
        }
    }
    for setup in [true, false] {
        let control = Control::default();
        let start = Instant::now();
        let model = Blocked(setup);
        let child = control.child();
        let stop = async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            control.cancel();
        };
        let task = run_controlled(
            &model,
            &[],
            request(&FakeModel::new([]), &[])?,
            LIMITS,
            |_| Ok(1),
            |_| Ok(()),
            until(&control),
        );
        let subtask = run_controlled(
            &model,
            &[],
            request(&FakeModel::new([]), &[])?,
            LIMITS,
            |_| Ok(1),
            |_| Ok(()),
            until(&child),
        );
        let (result, child_result, ()) = tokio::join!(task, subtask, stop);
        assert!(result.is_err_and(|e| e.code == "interrupted"));
        assert!(child_result.is_err_and(|e| e.code == "interrupted"));
        assert!(control.cancelled());
        assert!(start.elapsed() < Duration::from_secs(1));
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn escape_lets_a_write_finish_and_prevents_the_next_write() -> Test {
    let control = Control::default();
    let probe = Probe::named("write", RetrySafety::CheckFirst)?;
    let tools: Vec<Arc<dyn Tool>> = vec![probe.clone()];
    let model = FakeModel::new([vec![
        Ok(ModelEvent::Item(named_call(
            "slow",
            "write",
            "file_change",
        )?)),
        Ok(ModelEvent::Item(named_call(
            "later",
            "write",
            "file_change",
        )?)),
        Ok(finished(Stop::Complete, 1)),
    ]]);
    let mut done = vec![];
    let task = run_controlled(
        &model,
        &tools,
        request(&model, &tools)?,
        LIMITS,
        |_| Ok(1),
        |event| {
            if let AgentEvent::ToolFinished { id, ok } = event {
                done.push((id, ok));
            }
            Ok(())
        },
        until(&control),
    );
    let stop = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        control.cancel();
    };
    let (result, ()) = tokio::join!(task, stop);
    assert!(result.is_err_and(|e| e.code == "interrupted"));
    assert_eq!(probe.runs.load(SeqCst), 1);
    assert_eq!(model.requests()?.len(), 1);
    assert_eq!(done, [("slow".into(), true)]);
    Ok(())
}

#[tokio::test]
async fn cancellation_precedes_model_dispatch_and_an_always_ready_stream() -> Test {
    for before in [true, false] {
        let control = Control::default();
        if before {
            control.cancel();
        }
        let model = FakeModel::new([vec![
            Ok(ModelEvent::Text("one".into())),
            Ok(ModelEvent::Text("two".into())),
            Ok(finished(Stop::Complete, 1)),
        ]]);
        let mut count = 0;
        let result = run_controlled(
            &model,
            &[],
            request(&model, &[])?,
            LIMITS,
            |_| Ok(1),
            |_| {
                count += 1;
                control.cancel();
                Ok(())
            },
            until(&control),
        )
        .await;
        assert!(result.is_err_and(|e| e.code == "interrupted"));
        assert_eq!(count, usize::from(!before));
        assert_eq!(model.requests()?.len(), usize::from(!before));
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn timing_stops_in_the_worker_and_results_remain_in_call_order() -> Test {
    use ievolve_kernel::timing::Timeline;
    let timeline = Timeline::new(17, true);
    let control = Control::default().with_timeline(timeline.clone());
    let tools: Vec<Arc<dyn Tool>> = vec![Probe::new()?];
    let ids = ["slow", "fast-80", "fast-40", "fast-60", "sentinel-call-id"];
    let mut turn = vec![];
    for id in ids {
        turn.push(Ok(ModelEvent::Item(call(id, "sentinel-private-path")?)));
    }
    turn.push(Ok(finished(Stop::Complete, 1)));
    let model = FakeModel::new([
        turn,
        vec![
            Ok(ModelEvent::Text("sentinel-result".into())),
            Ok(finished(Stop::Complete, 1)),
        ],
    ]);
    let mut spans = vec![];
    let mut finished_ids = vec![];
    let result = run_controlled(
        &model,
        &tools,
        request(&model, &tools)?,
        LIMITS,
        |_| Ok(1),
        |event| {
            match event {
                AgentEvent::Timing(t) => spans.push(t),
                AgentEvent::ToolFinished { id, .. } => finished_ids.push(id),
                _ => {}
            }
            Ok(())
        },
        until(&control),
    )
    .await;
    let AgentEvent::Timing(wall) = timeline.finish(&result) else {
        return Err("missing wall".into());
    };
    result?;
    assert_eq!(wall.elapsed_ms, 2000);
    assert_eq!(wall.turn, 2);
    assert_eq!(finished_ids, ids);
    let requests = model.requests()?;
    for (output, id) in requests[1].items[1 + ids.len()..].iter().zip(ids) {
        assert_eq!(
            output,
            &model.encode(NewInput::ToolResult {
                call_id: id.into(),
                output: format!("result {id}")
            })?
        );
    }
    assert!(!serde_json::to_string(&spans)?.contains("sentinel"));
    assert!(spans.iter().all(|s| s.version == 1 && s.run == 17));
    assert_eq!(spans.iter().filter(|s| s.work == Work::Model).count(), 2);
    let rows = spans
        .iter()
        .filter_map(|s| match s.work {
            Work::Tool {
                call,
                queued_ms,
                running_ms,
                approval_ms,
                ..
            } => {
                assert_eq!(s.turn, 1);
                assert_eq!(s.elapsed_ms, running_ms + approval_ms);
                Some((call, queued_ms, running_ms, approval_ms))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        rows,
        [
            (1, 0, 2000, 0),
            (2, 0, 55, 25),
            (3, 0, 40, 0),
            (4, 0, 60, 0),
            (5, 2000, 0, 0)
        ]
    );
    assert!(rows.iter().map(|row| row.2).sum::<u64>() > wall.elapsed_ms);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn failed_calls_and_cancelled_runs_keep_their_own_outcome() -> Test {
    use ievolve_kernel::timing::Timeline;
    for (id, status) in [
        ("fail", TimingOutcome::Failed),
        ("slow", TimingOutcome::Cancelled),
    ] {
        let clock = Timeline::new(51, true);
        let control = Control::default().with_timeline(clock.clone());
        let tools: Vec<Arc<dyn Tool>> = vec![Probe::new()?];
        let model = FakeModel::new([vec![
            Ok(ModelEvent::Item(call(id, "private")?)),
            Ok(finished(Stop::Complete, 1)),
        ]]);
        let mut seen = vec![];
        let run = run_controlled(
            &model,
            &tools,
            request(&model, &tools)?,
            LIMITS,
            |_| Ok(1),
            |event| {
                if let AgentEvent::Timing(timing) = event {
                    seen.push(timing);
                }
                Ok(())
            },
            until(&control),
        );
        let stop = async {
            if id == "slow" {
                tokio::time::sleep(Duration::from_millis(25)).await;
                control.cancel();
            }
        };
        let (result, ()) = tokio::join!(run, stop);
        assert!(result.is_err());
        assert!(matches!(clock.finish(&result), AgentEvent::Timing(t) if t.outcome==status));
        assert_eq!(seen.len(), 2);
        // Cancellation lets an in-flight operation finish.
        assert_eq!(
            seen[1].outcome,
            if id == "slow" {
                TimingOutcome::Completed
            } else {
                status
            }
        );
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn pause_skips_the_rest_in_order_and_steers_only_after_explicit_resume() -> Test {
    use ievolve_kernel::PauseState;
    let control = Control::default();
    let probe = Probe::named("write", RetrySafety::CheckFirst)?;
    let read = Probe::new()?;
    let tools: Vec<Arc<dyn Tool>> = vec![probe.clone(), read.clone()];
    let model = FakeModel::new([
        vec![
            Ok(ModelEvent::Item(named_call("a", "write", "file_change")?)),
            Ok(ModelEvent::Item(named_call("b", "write", "file_change")?)),
            Ok(ModelEvent::Item(call("c", "c")?)),
            Ok(ModelEvent::Item(call("d", "d")?)),
            Ok(finished(Stop::Complete, 1)),
        ],
        vec![
            Ok(ModelEvent::Text("done".into())),
            Ok(finished(Stop::Complete, 1)),
        ],
    ]);
    let mut skipped = Vec::new();
    let mut resumed = false;
    let mut token = 0;
    let mut previous = 0;
    let clone = control.clone();
    run_controlled(
        &model,
        &tools,
        request(&model, &tools)?,
        LIMITS,
        |_| Ok(1),
        |event| {
            match event {
                AgentEvent::ToolFinished { id, ok } => {
                    assert!(ok && id == "a");
                    let PauseState::Running(current) = control.pause_state() else {
                        panic!("not running")
                    };
                    previous = current;
                    control.steer("queued before pause".into());
                    assert!(control.request_pause(current));
                    assert!(!control.request_pause(current));
                    assert!(!control.resume_paused(current));
                }
                AgentEvent::ToolSkipped { id, .. } => skipped.push(id),
                AgentEvent::Paused => {
                    let PauseState::Paused(current) = clone.pause_state() else {
                        panic!("not paused")
                    };
                    token = current;
                    assert_ne!(token, previous);
                    assert_eq!(skipped, ["b", "c", "d"]);
                    assert!(!clone.resume_paused(previous));
                    assert!(!Control::default().resume_paused(token));
                    assert!(!control.child().pause_pending());
                    clone.steer("queued while paused".into());
                    assert!(clone.resume_paused(token));
                }
                AgentEvent::Resumed => {
                    resumed = true;
                    assert!(!clone.request_pause(previous));
                    assert!(!clone.resume_paused(token));
                }
                _ => {}
            }
            Ok(())
        },
        until(&control),
    )
    .await?;
    assert!(resumed);
    assert_eq!(control.pause_state(), PauseState::Inactive);
    assert!(!control.resume_paused(token));
    assert_eq!(probe.runs.load(SeqCst), 1);
    assert_eq!(read.runs.load(SeqCst), 0);
    let requests = model.requests()?;
    assert_eq!(requests.len(), 2);
    let mut expected = vec![model.encode(NewInput::ToolResult {
        call_id: "a".into(),
        output: "result a".into(),
    })?];
    for id in ["b", "c", "d"] {
        expected.push(model.encode(NewInput::ToolResult {
            call_id: id.into(),
            output: ToolOutput::skipped_for_pause().output,
        })?);
    }
    expected.push(model.encode(NewInput::User("queued before pause".into()))?);
    expected.push(model.encode(NewInput::User("queued while paused".into()))?);
    assert_eq!(requests[1].items[5..], expected);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn pause_cannot_extend_a_deadline_bypass_cost_or_block_cancellation() -> Test {
    use ievolve_kernel::PauseState;
    for code in ["interrupted", "time_limit", "cost_limit"] {
        let control = Control::default();
        let tools: Vec<Arc<dyn Tool>> = vec![];
        let response = || {
            vec![
                Ok(ModelEvent::Text("done".into())),
                Ok(finished(Stop::Complete, 1)),
            ]
        };
        let model = FakeModel::new([response(), response()]);
        let mut paused = false;
        let result = run_controlled(
            &model,
            &tools,
            request(&model, &tools)?,
            LIMITS,
            |_| Ok(60),
            |event| {
                if !paused && matches!(event, AgentEvent::Text(_)) {
                    let PauseState::Running(id) = control.pause_state() else {
                        panic!("not running")
                    };
                    assert!(control.request_pause(id));
                }
                if event == AgentEvent::Paused {
                    paused = true;
                    let PauseState::Paused(id) = control.pause_state() else {
                        panic!("not paused")
                    };
                    control.steer("next".into());
                    if code == "interrupted" {
                        control.cancel();
                        assert!(!control.resume_paused(id));
                    } else if code == "cost_limit" {
                        assert!(control.resume_paused(id));
                    }
                }
                Ok(())
            },
            until(&control),
        )
        .await;
        assert!(paused);
        assert_eq!(result, Err(RunError { code: code.into() }));
        assert_eq!(
            model.requests()?.len(),
            if code == "cost_limit" { 2 } else { 1 }
        );
        assert_eq!(control.pause_state(), PauseState::Inactive);
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn pause_during_request_preparation_prevents_provider_dispatch() -> Test {
    use ievolve_kernel::PauseState;
    let control = Control::default();
    let owner = control.clone();
    let control = control.with_boundary(move |_, _| {
        let PauseState::Running(id) = owner.pause_state() else {
            panic!("not running")
        };
        assert!(owner.request_pause(id));
        Ok(None)
    });
    let model = FakeModel::new([]);
    let result = run_controlled(
        &model,
        &[],
        request(&model, &[])?,
        LIMITS,
        |_| Ok(1),
        |event| {
            if event == AgentEvent::Paused {
                control.cancel();
            }
            Ok(())
        },
        until(&control),
    )
    .await;
    assert!(result.is_err_and(|err| err.code == "interrupted"));
    assert!(model.requests()?.is_empty());
    Ok(())
}
