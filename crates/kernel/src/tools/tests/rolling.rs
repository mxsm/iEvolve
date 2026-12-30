//! Compare both admission policies with the same tools, encoder and runtime.
use super::*;
use ievolve_testkit::FakeModel;
use std::{
    sync::atomic::{AtomicUsize, Ordering::SeqCst},
    time::Duration,
};

const MIXED: [u64; 8] = [80, 10, 10, 10, 30, 10, 10, 10];
const UNIFORM: [u64; 8] = [10; 8];

#[derive(Default)]
struct Activity {
    active: AtomicUsize,
    peak: AtomicUsize,
    completed: AtomicUsize,
    fifth_us: AtomicUsize,
    start: std::sync::OnceLock<Instant>,
}

struct Reader {
    spec: ToolSpec,
    activity: Arc<Activity>,
    delays: [u64; 8],
    fault: Option<&'static str>,
}

impl Tool for Reader {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn independent_read(&self, effects: &[Effect]) -> bool {
        matches!(effects, [Effect::Read(path)] if path.to_str() == Some("text"))
    }

    fn effects(&self, call: &ToolCall) -> Result<Vec<Effect>, RunError> {
        Ok(match self.spec.name.as_str() {
            "write" => vec![Effect::Write("text".into())],
            "shell" => vec![Effect::Unknown],
            "ask_user" => vec![],
            _ if call.call_id == "approval" => vec![Effect::Read("image".into())],
            _ => vec![Effect::Read("text".into())],
        })
    }

    fn run<'a>(&'a self, call: &'a ToolCall) -> BoxFut<'a, Result<ToolOutput, RunError>> {
        Box::pin(async move {
            let state = &self.activity;
            let n = call.call_id.parse::<usize>().ok();
            if n == Some(4) {
                state.fifth_us.store(
                    state
                        .start
                        .get()
                        .ok_or_else(|| error("clock"))?
                        .elapsed()
                        .as_micros()
                        .try_into()
                        .map_err(|_| error("clock"))?,
                    SeqCst,
                );
            }
            state
                .peak
                .fetch_max(state.active.fetch_add(1, SeqCst) + 1, SeqCst);
            if let Some(ms) = n.map(|i| self.delays[i]).filter(|ms| *ms > 0) {
                tokio::time::sleep(Duration::from_millis(ms)).await;
            }
            state.active.fetch_sub(1, SeqCst);
            state.completed.fetch_add(1, SeqCst);
            if n == Some(1)
                && let Some(code) = self.fault
            {
                if code == "panic" {
                    panic!("worker failure");
                }
                return Err(error(code));
            }
            Ok(ToolOutput {
                ok: true,
                image: None,
                output: format!("data {}", call.call_id),
            })
        })
    }
}

fn item(name: &str, id: &str) -> Test<Item> {
    Ok(Item {
        raw: to_raw_value(&json!({
            "type":"function_call", "name":name, "call_id":id, "arguments":"{\"path\":\"text\"}"
        }))?,
    })
}

fn reads() -> Test<Vec<Item>> {
    (0..8).map(|i| item("read", &i.to_string())).collect()
}

fn setup(
    delays: [u64; 8],
    fault: Option<&'static str>,
    calls: &[Item],
) -> Test<(Vec<PreparedCall>, Arc<Activity>)> {
    let activity = Arc::new(Activity::default());
    let mut tools: Vec<Arc<dyn Tool>> = vec![];
    for name in [
        "read",
        "write",
        "ask_user",
        "shell",
        "unlisted",
        "delegate",
        "delegate_start",
    ] {
        let retry = match name {
            "write" | "shell" | "delegate_start" => RetrySafety::CheckFirst,
            _ => RetrySafety::Repeatable,
        };
        tools.push(Arc::new(Reader {
            spec: ToolSpec {
                name: name.into(),
                description: String::new(),
                parameters: to_raw_value(&json!({}))?,
                retry,
            },
            activity: activity.clone(),
            delays,
            fault,
        }));
    }
    Ok((prepare(&tools, calls, &mut HashSet::new())?, activity))
}

struct Sample {
    fifth_us: usize,
    elapsed: Duration,
    peak: usize,
    bytes: Vec<String>,
}

async fn sample(delays: [u64; 8], rolling: bool) -> Test<Sample> {
    let (batch, state) = setup(delays, None, &reads()?)?;
    let model = FakeModel::new([]);
    let control = Control::default().with_timeline(crate::timing::Timeline::new(1, true));
    let mut results = vec![];
    let mut finished = vec![];
    let start = Instant::now();
    state.start.set(start).map_err(|_| "clock")?;
    let width = if rolling {
        batch.len()
    } else {
        MAX_PARALLEL_READS
    };
    for chunk in batch.chunks(width) {
        execute(
            &model,
            chunk,
            &mut results,
            start + Duration::from_secs(10),
            &control,
            &mut |event| {
                if let AgentEvent::ToolFinished { id, ok } = event {
                    assert!(ok);
                    finished.push(id);
                }
                Ok(())
            },
        )
        .await?;
    }
    let elapsed = start.elapsed();
    assert_eq!(finished, ["0", "1", "2", "3", "4", "5", "6", "7"]);
    assert_eq!(state.active.load(SeqCst), 0);
    assert_eq!(state.completed.load(SeqCst), 8);
    assert_eq!(results.len(), 8);
    assert!(state.peak.load(SeqCst) <= MAX_PARALLEL_READS);
    Ok(Sample {
        fifth_us: state.fifth_us.load(SeqCst),
        elapsed,
        peak: state.peak.load(SeqCst),
        bytes: results
            .into_iter()
            .map(|i| i.raw.get().to_owned())
            .collect(),
    })
}

#[tokio::test(start_paused = true)]
async fn a_free_slot_admits_the_fifth_read_while_the_first_is_still_running() -> Test {
    for delays in [MIXED, UNIFORM] {
        let fixed = sample(delays, false).await?;
        let rolling = sample(delays, true).await?;
        assert_eq!(fixed.bytes, rolling.bytes);
        assert_eq!((fixed.peak, rolling.peak), (4, 4));
        if delays == MIXED {
            assert!(rolling.fifth_us < fixed.fifth_us);
            assert!(rolling.fifth_us < (delays[0] as usize) * 1000);
            assert!(rolling.elapsed < fixed.elapsed);
        } else {
            assert_eq!(fixed.fifth_us, rolling.fifth_us);
            assert_eq!(fixed.elapsed, rolling.elapsed);
        }
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn an_approval_or_non_project_operation_is_a_barrier_in_both_directions() -> Test {
    for name in [
        "write",
        "ask_user",
        "shell",
        "read",
        "unlisted",
        "delegate",
        "delegate_start",
    ] {
        let mut calls = reads()?;
        calls.insert(6, item(name, "approval")?);
        let (batch, state) = setup(MIXED, None, &calls)?;
        let start = Instant::now();
        state.start.set(start).map_err(|_| "clock")?;
        let mut transitions = vec![];
        let mut results = vec![];
        execute(
            &FakeModel::new([]),
            &batch,
            &mut results,
            start + Duration::from_secs(10),
            &Control::default(),
            &mut |event| {
                match event {
                    AgentEvent::ToolStarted { id, .. } => transitions.push(format!("+{id}")),
                    AgentEvent::ToolFinished { id, .. } => transitions.push(format!("-{id}")),
                    _ => {}
                }
                Ok(())
            },
        )
        .await?;
        assert_eq!(
            transitions,
            [
                "+0",
                "+1",
                "+2",
                "+3",
                "+4",
                "+5",
                "-0",
                "-1",
                "-2",
                "-3",
                "-4",
                "-5",
                "+approval",
                "-approval",
                "+6",
                "+7",
                "-6",
                "-7",
            ],
            "{name}"
        );
        assert_eq!(state.completed.load(SeqCst), 9);
        assert_eq!(results.len(), 9);
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn an_error_or_stop_drains_admitted_calls_and_blocks_the_write() -> Test {
    for cause in ["io", "panic", "interrupted", "time_limit", "observer"] {
        let mut calls = reads()?;
        calls.push(item("write", "effect")?);
        let mut delays = MIXED;
        delays[1] = 5;
        let fault = matches!(cause, "io" | "panic").then_some(cause);
        let (batch, state) = setup(delays, fault, &calls)?;
        let control = Control::default();
        let start = Instant::now();
        state.start.set(start).map_err(|_| "clock")?;
        let deadline = start + Duration::from_millis(if cause == "time_limit" { 4 } else { 1000 });
        let mut items = vec![];
        let mut started = vec![];
        let mut finished = vec![];
        let mut observe = |event| {
            if let AgentEvent::ToolFinished { id, ok } = &event {
                finished.push((id.clone(), *ok));
            }
            if let AgentEvent::ToolStarted { id, .. } = event {
                if id == "4" && cause == "observer" {
                    return Err(error("observer"));
                }
                started.push(id);
            }
            Ok(())
        };
        let model = FakeModel::new([]);
        let work = execute(&model, &batch, &mut items, deadline, &control, &mut observe);
        let stop = async {
            if cause == "interrupted" {
                tokio::time::sleep(Duration::from_millis(3)).await;
                control.cancel();
            }
        };
        let (outcome, ()) = tokio::join!(work, stop);
        let expected = if cause == "panic" {
            "tool_failed"
        } else {
            cause
        };
        assert_eq!(outcome, Err(error(expected)));
        assert_eq!(started, ["0", "1", "2", "3"]);
        if cause != "observer" {
            let expected: Vec<_> = started
                .into_iter()
                .enumerate()
                .map(|(n, id)| (id, n != 1 || fault.is_none()))
                .collect();
            assert_eq!(finished, expected);
        }
        assert_eq!(state.active.load(SeqCst), 0);
        assert_eq!(state.completed.load(SeqCst), 4);
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn pause_between_completions_skips_the_pending_tail_once() -> Test {
    let (batch, state) = setup(MIXED, None, &reads()?)?;
    let control = Control::default();
    let _active = control.enter_run()?;
    let crate::PauseState::Running(token) = control.pause_state() else {
        return Err("missing control".into());
    };
    let start = Instant::now();
    state.start.set(start).map_err(|_| "clock")?;
    let mut results = vec![];
    let mut skipped = vec![];
    let mut observe = |event| {
        if let AgentEvent::ToolSkipped { id, .. } = event {
            skipped.push(id);
        }
        Ok(())
    };
    let model = FakeModel::new([]);
    let work = execute(
        &model,
        &batch,
        &mut results,
        start + Duration::from_secs(10),
        &control,
        &mut observe,
    );
    let pause = async {
        tokio::time::sleep(Duration::from_millis(5)).await;
        assert!(control.request_pause(token));
    };
    let (outcome, ()) = tokio::join!(work, pause);
    outcome?;
    assert_eq!(skipped, ["4", "5", "6", "7"]);
    assert_eq!(state.completed.load(SeqCst), 4);
    assert_eq!(results.len(), 8);
    assert!(
        results[4..]
            .iter()
            .all(|item| item.raw.get().contains("skipped_paused"))
    );
    Ok(())
}

#[tokio::test]
#[ignore = "opt-in wall time measurement"]
async fn measure_read_scheduling() -> Test {
    for (name, delays) in [
        ("immediate", [0; 8]),
        ("uniform", UNIFORM),
        ("mixed", MIXED),
    ] {
        let mut groups = [(vec![], vec![]), (vec![], vec![])];
        for round in 0..46 {
            let mut expected = None;
            for rolling in [round % 2 == 0, round % 2 != 0] {
                let s = sample(delays, rolling).await?;
                if let Some(bytes) = &expected {
                    assert_eq!(&s.bytes, bytes);
                } else {
                    expected = Some(s.bytes);
                }
                if round >= 5 {
                    let (starts, times) = &mut groups[usize::from(rolling)];
                    starts.push(s.fifth_us);
                    times.push(s.elapsed.as_micros());
                }
            }
        }
        for (policy, (mut fifth, mut time)) in ["fixed", "rolling"].into_iter().zip(groups) {
            fifth.sort_unstable();
            time.sort_unstable();
            println!(
                "{name} {policy} fifth_us={}/{} wall_us={}/{}",
                fifth[20], fifth[38], time[20], time[38]
            );
        }
    }
    Ok(())
}
