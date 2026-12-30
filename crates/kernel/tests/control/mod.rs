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
