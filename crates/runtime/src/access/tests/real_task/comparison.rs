//! Replay the observed file edits and run the host checks without contacting a provider.
use super::*;
use serde::Deserialize;

const RUNS: [&str; 3] = ["ievolve", "dsh", "codex"];
const MARKER: &str = "paired differences";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Task {
    goal: String,
    remember: String,
    max_seconds: u64,
    max_requests: u32,
    inputs: std::collections::BTreeMap<String, String>,
    checks: Vec<Check>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    task_sha256: String,
    agent: String,
    version: String,
    model: String,
    elapsed_ms: u64,
    usage: Usage,
    stop: StopReason,
    changes: Vec<Edit>,
    checks: Vec<Observation>,
    replay: Replay,
    memory_applied: bool,
    verdict: Verdict,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Usage {
    requests: u32,
    total_tokens: Measurement,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum StopReason {
    Complete,
    EndTurn,
    ModelRequestFailed,
}

#[derive(Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Measurement {
    Unknown,
    #[serde(untagged)]
    Count(u64),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Replay {
    integrity: Verdict,
    tests_passed: usize,
    tests_failed: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    path: String,
    first_line: usize,
    remove: usize,
    insert: Vec<String>,
    sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Observation {
    requirement: String,
    duration_ms: Measurement,
    verdict: Verdict,
}

fn fixture(name: &str) -> Result<String> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/strsim-comparison");
    let text = fs::read_to_string(dir.join(format!("{name}.json")))?.replace("\r\n", "\n");
    // Only the reviewed task can supply commands. Run records supply data only.
    if name == "task" {
        assert_eq!(
            digest(text.as_bytes()),
            "fa93e6b1ef25299f4b86b516b7011d862298b557dac0b0236e2d3bb784f1dd48"
        );
    }
    Ok(text)
}

#[test]
fn compare_three_single_attempts_against_the_same_task() -> Result {
    let task = fixture("task")?;
    let spec: Task = serde_json::from_str(&task)?;
    assert_eq!((spec.max_seconds, spec.max_requests), (420, 8));
    assert_eq!(spec.inputs.len(), FILES.len());
    for name in FILES {
        assert_eq!(spec.inputs[name], digest(baseline(name)?.as_bytes()));
    }
    assert_eq!(spec.checks.len(), 2);
    assert!(spec.remember.contains(MARKER));
    assert!(!task.replace(&spec.remember, "").contains(MARKER));
    for agent in RUNS {
        let data: Record = serde_json::from_str(&fixture(agent)?)?;
        assert_eq!(data.agent, agent);
        assert_eq!(data.task_sha256, digest(task.as_bytes()));
        assert!(!data.model.is_empty() && !data.version.is_empty());
        assert!((1..=spec.max_requests).contains(&data.usage.requests));
        assert!((1..=spec.max_seconds * 1000).contains(&data.elapsed_ms));
        let interrupted = data.stop == StopReason::ModelRequestFailed;
        assert_eq!(interrupted, data.changes.is_empty());
        assert_eq!(interrupted, data.usage.total_tokens == Measurement::Unknown);
        assert_ne!(data.usage.total_tokens, Measurement::Count(0));
        assert_eq!(data.checks.len(), spec.checks.len());
        for (check, measured) in spec.checks.iter().zip(&data.checks) {
            assert_eq!(check.requirement, measured.requirement);
            assert_eq!(measured.verdict == Verdict::NotVerified, interrupted);
            match measured.duration_ms {
                Measurement::Unknown => assert!(interrupted),
                Measurement::Count(ms) => assert!(!interrupted && ms <= data.elapsed_ms),
            }
        }
        let source = apply(&data)?;
        assert_eq!(data.memory_applied, agent == "ievolve");
        assert_eq!(data.verdict == Verdict::Passed, agent == "ievolve");
        assert_eq!(
            data.memory_applied,
            source
                .lines()
                .any(|line| line.trim_start().starts_with("//") && line.contains(MARKER))
        );
        assert_eq!(
            data.verdict,
            if data.checks.iter().all(|c| c.verdict == Verdict::Passed) {
                Verdict::Passed
            } else {
                Verdict::Failed
            }
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires the live local runner and IEVOLVE_TEST_RUST_TOOLCHAIN"]
fn reject_the_broken_baseline_offline() -> Result {
    let spec: Task = serde_json::from_str(&fixture("task")?)?;
    let red = verify(&spec, baseline(SOURCE)?)?;
    assert_eq!(red[0].0, Verdict::Failed);
    assert_eq!(red[1].0, Verdict::Failed);
    assert!(red[1].1.contains("FAILED. 0 passed; 2 failed; 0 ignored"));
    assert_eq!(red[1].1.matches("scored 0.6833333333333332").count(), 2);
    Ok(())
}

#[test]
#[ignore = "requires the live local runner and IEVOLVE_TEST_RUST_TOOLCHAIN"]
fn replay_three_attempts_offline() -> Result {
    let spec: Task = serde_json::from_str(&fixture("task")?)?;
    for agent in RUNS {
        let record: Record = serde_json::from_str(&fixture(agent)?)?;
        let results = verify(&spec, apply(&record)?)?;
        assert_eq!(results.len(), record.checks.len());
        // A request that stopped before an edit has no live check results.
        // Still evaluate its unchanged project against the same two commands.
        for (got, saved) in results.iter().zip(&record.checks) {
            if saved.verdict != Verdict::NotVerified {
                assert_eq!(
                    got.0, saved.verdict,
                    "{agent} {} {}",
                    saved.requirement, got.1
                );
            }
        }
        assert_eq!(results[0].0, record.replay.integrity);
        let suite = &results[1].1;
        let mut passed = 0;
        let mut failed = 0;
        let summaries: Vec<_> = suite
            .lines()
            .filter(|s| s.starts_with("test result: "))
            .collect();
        assert_eq!(summaries.len(), 4, "{agent} {suite}");
        for (summary, size) in summaries.into_iter().zip([88, 8, 2, 11]) {
            let mut words = summary.split_whitespace();
            let ok: usize = words.nth(3).ok_or("missing pass count")?.parse()?;
            let bad: usize = words.nth(1).ok_or("missing failure count")?.parse()?;
            assert_eq!(ok + bad, size, "{agent} {summary}");
            assert!(summary.contains("; 0 ignored;"));
            passed += ok;
            failed += bad;
        }
        for name in [
            "jaro_counts_both_transpositions",
            "winkler_counts_both_transpositions",
        ] {
            let status = if record.changes.is_empty() {
                "FAILED"
            } else {
                "ok"
            };
            assert!(
                suite.contains(&format!("test {name} ... {status}")),
                "{agent} {suite}"
            );
        }
        assert_eq!(passed, record.replay.tests_passed);
        assert_eq!(failed, record.replay.tests_failed);
        assert_eq!(results[1].0 == Verdict::Passed, failed == 0);
        assert_eq!(
            record.verdict == Verdict::Passed,
            results.iter().all(|r| r.0 == Verdict::Passed)
        );
    }
    Ok(())
}

fn apply(record: &Record) -> Result<String> {
    let original = baseline(SOURCE)?;
    assert_eq!(digest(original.as_bytes()), ORIGINAL);
    // The edits use one-based lines in the previous revision.
    let suffix = original.lines().count() - 142;
    let mut source = original;
    for edit in &record.changes {
        assert_eq!(edit.path, SOURCE);
        let mut lines = source.split('\n').collect::<Vec<_>>();
        let start = edit.first_line.checked_sub(1).ok_or("invalid first line")?;
        let end = start.checked_add(edit.remove).ok_or("invalid edit range")?;
        // Only the body of generic_jaro is in scope. Its closing brace is
        // line 143 in the original and can shift with each edit.
        assert!(start >= 76 && end < lines.len().saturating_sub(suffix));
        lines.splice(start..end, edit.insert.iter().map(String::as_str));
        let updated = lines.join("\n");
        assert_ne!(updated, source);
        assert_eq!(digest(updated.as_bytes()), edit.sha256);
        source = updated;
    }
    Ok(source)
}

fn verify(spec: &Task, source: String) -> Result<Vec<(Verdict, String)>> {
    let rust = std::env::var("IEVOLVE_TEST_RUST_TOOLCHAIN")?;
    let mut files = Vec::new();
    for name in FILES {
        files.push((
            name.into(),
            if name == SOURCE {
                source.clone()
            } else {
                baseline(name)?
            },
        ));
    }
    let mut results = Vec::new();
    for check in &spec.checks {
        let (out, _) = ievolve_commands::run_cancellable(
            files.clone(),
            &check.command,
            false,
            Duration::from_secs(125),
            std::slice::from_ref(&rust),
            || false,
        )?;
        let status = out.status.map(i64::from);
        results.push((
            crate::verification::check_verdict(status, status == Some(0)),
            out.output,
        ));
    }
    Ok(results)
}

#[tokio::test]
async fn fresh_session_recalls_the_rule_only_for_the_confirmed_project() -> Result {
    use ievolve_store::memory::{Audience, Recall};
    let spec: Task = serde_json::from_str(&fixture("task")?)?;
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("first");
    let other = tmp.path().join("other");
    copy_fixture(&project)?;
    copy_fixture(&other)?;
    let vault = Arc::new(FakeStore::default());
    let server = MockServer::start().await;
    let first = temporary(tmp.path(), &server, vault.clone());
    first.set(&project, true)?;
    first.memory_command(&project, &format!("/remember {}", spec.remember))?;
    drop(first);
    let next = temporary(tmp.path(), &server, vault);
    next.set(&other, true)?;
    for (root, count) in [(&project, 1), (&other, 0)] {
        let entries =
            next.project_store(root)?
                .recall(&spec.goal, Audience::Cloud, Recall::Start, &[])?;
        assert_eq!(entries.len(), count);
        assert!(
            entries
                .iter()
                .all(|entry| entry.draft.text.contains(MARKER))
        );
    }
    Ok(())
}
