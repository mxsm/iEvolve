//! A single recorded task on the pinned strsim snapshot. Only the host may run commands.
use super::*;
use crate::{Action, ReviewTarget};
use std::path::PathBuf;

#[cfg(feature = "learning")]
mod learning;

const SWAPS: &str = "tests/swaps.rs";
const TESTS: &str = "RUST_TEST_THREADS=1 CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0 timeout 120 cargo test --offline --no-fail-fast -q 2>&1";
const FORMATTED: &str = r#"extern crate strsim;
#[test]
fn adjacent_swap() {
    assert!((strsim::jaro("abcdxy", "bacdxy") - 17.0 / 18.0).abs() < 1e-12);
}
"#;
const HOOK: &str = r#"{"sandbox":true,"hooks":[{"name":"format-swap","at":"after_tool","tool":"write","path":"tests/swaps.rs","command":"rustfmt --edition 2021 tests/swaps.rs","timeout_seconds":25,"on_error":"block"}]}"#;

struct Task {
    project: PathBuf,
    access: CloudAccess,
    server: MockServer,
    _tmp: tempfile::TempDir,
}

fn trace(name: &str) -> Result<Recording> {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/strsim-stage");
    Ok(Recording::load(&base.join(format!("{name}.json")))?)
}

#[test]
fn the_three_traces_share_only_the_test_change() -> Result {
    sequence()?;
    let task = trace("task")?;
    let child = trace("task.child-1")?;
    let review = trace("review")?;
    assert_eq!(task.turns.len(), 3);
    assert_eq!(child.turns.len(), 2);
    assert_eq!(review.turns.len(), 1);
    assert!(review.turns[0].request.tools.is_empty());
    let question = goal(&task)?;
    assert!(question.contains("adjacent swap"));
    assert!(!question.contains("cdabxy"));
    let request = String::from_utf8(response_body(&review.turns[0].request)?)?;
    assert!(request.contains("adjacent_swap") && !request.contains("marhta"));
    Ok(())
}

#[tokio::test]
#[ignore = "Requires the command sandbox, process helper and IEVOLVE_TEST_RUST_TOOLCHAIN"]
async fn replay_investigation_format_and_review() -> Result {
    let task = Task::open().await?;
    let id = task.replay().await?;
    assert!(!id.is_empty());
    assert_eq!(fs::read_to_string(task.project.join(SWAPS))?, FORMATTED);
    Ok(())
}

// A local snapshot of the four upstream files. The later regression is
// intentionally absent from this revision.
const UPSTREAM: [&str; 4] = ["Cargo.toml", "LICENSE", SOURCE, "tests/lib.rs"];

fn snapshot(
    repo: &git2::Repository,
    root: &Path,
    source: &[u8],
    include_swap: bool,
) -> Result<git2::Oid> {
    let mut tree = repo.treebuilder(None)?;
    for name in ["Cargo.toml", "LICENSE"] {
        tree.insert(name, repo.blob(&fs::read(root.join(name))?)?, 0o100644)?;
    }
    for folder in ["src", "tests"] {
        let mut sub = repo.treebuilder(None)?;
        let blob = if folder == "src" {
            repo.blob(source)?
        } else {
            repo.blob(&fs::read(root.join("tests/lib.rs"))?)?
        };
        sub.insert("lib.rs", blob, 0o100644)?;
        if include_swap && folder == "tests" {
            sub.insert(
                "swaps.rs",
                repo.blob(&fs::read(root.join(SWAPS))?)?,
                0o100644,
            )?;
        }
        tree.insert(folder, sub.write()?, 0o040000)?;
    }
    let parent = repo.head().ok().map(|r| r.peel_to_commit()).transpose()?;
    let author =
        git2::Signature::new("Fixture", "fixture@example.invalid", &git2::Time::new(1, 0))?;
    Ok(repo.commit(
        Some("HEAD"),
        &author,
        &author,
        "example",
        &repo.find_tree(tree.write()?)?,
        &parent.iter().collect::<Vec<_>>(),
    )?)
}

// Restrict recorded calls before the first request, even inside a disposable sandbox.
fn sequence() -> Result<Recording> {
    let mut run = trace("task")?;
    let child = trace("task.child-1")?;
    assert_eq!(run.turns.len(), 3);
    assert_eq!(child.turns.len(), 2);
    run.turns.splice(1..1, child.turns);
    let mut calls = vec![];
    for (i, turn) in run.turns.iter().enumerate() {
        for event in &turn.events {
            if let ModelEvent::Item(item) = event
                && let ItemKind::ToolCall {
                    name, arguments, ..
                } = item.kind()?
            {
                let args: serde_json::Value = serde_json::from_str(&arguments)?;
                match (i, name.as_str()) {
                    (0, "delegate") => {
                        assert!(args["task"].as_str().is_some_and(|s| s.contains("marhta")))
                    }
                    (1, "search") => assert_eq!(args, serde_json::json!({"query":"marhta"})),
                    (3, "write") => {
                        assert_eq!(args["path"], SWAPS);
                        assert_eq!(
                            args["content"],
                            concat!(
                                r#"extern crate strsim; #[test] fn adjacent_swap(){assert!((strsim::jaro("abcdxy","bacdxy")-17.0/18.0).abs()<1e-12);}"#,
                                "\n"
                            )
                        );
                    }
                    _ => return Err("unexpected tool in stage recording".into()),
                }
                calls.push(name);
            }
        }
    }
    assert_eq!(calls, ["delegate", "search", "write"]);
    Ok(run)
}

impl Task {
    async fn open() -> Result<Self> {
        let tmp = tempfile::tempdir()?;
        let project = tmp.path().join("strsim");
        fs::create_dir_all(project.join("src"))?;
        fs::create_dir(project.join("tests"))?;
        for name in UPSTREAM {
            fs::write(project.join(name), baseline(name)?)?;
        }
        assert_eq!(digest(&fs::read(project.join(SOURCE))?), ORIGINAL);
        let repo = git2::Repository::init_opts(
            &project,
            git2::RepositoryInitOptions::new()
                .external_template(false)
                .initial_head("main")?,
        )?;
        #[cfg(feature = "learning")]
        for old in learning::history()?.iter().rev() {
            snapshot(&repo, &project, old.as_bytes(), false)?;
        }
        snapshot(&repo, &project, &fs::read(project.join(SOURCE))?, false)?;
        let server = MockServer::start().await;
        let vault = Arc::new(FakeStore::default());
        vault.save(NAME, &FAKE.into())?;
        let mut access = temporary(tmp.path(), &server, vault);
        access.bundled_skills = crate::skills::BUNDLED;
        access.set(&project, true)?;
        access.set_sandbox_tools(&project, &[std::env::var("IEVOLVE_TEST_RUST_TOOLCHAIN")?])?;
        fs::write(tmp.path().join("state/hooks.json"), HOOK)?;
        Ok(Self {
            project,
            access,
            server,
            _tmp: tmp,
        })
    }

    async fn sent(&self, trace: &Recording) -> Result {
        let sent = self.server.received_requests().await.ok_or("no requests")?;
        assert_eq!(sent.len(), trace.turns.len());
        for (i, (request, turn)) in sent.iter().zip(&trace.turns).enumerate() {
            assert!(
                request.body == response_body(&turn.request)?,
                "request {i} changed"
            );
        }
        self.server.reset().await;
        Ok(())
    }

    async fn replay(&self) -> Result<String> {
        let run = sequence()?;
        super::super::interface::replay_responses(&self.server, &run).await;
        let check = Check {
            shell: ievolve_core::CheckShell::PosixSh,
            requirement: "Test strsim offline".into(),
            command: TESTS.into(),
        };
        let options = SessionOptions {
            id: None,
            record: None,
            mode: PermissionMode::Auto,
            limits: crate::Limits {
                turns: 10,
                seconds: 240,
                usd_micros: 900_000,
                ..DEFAULT_LIMITS
            },
            writes: Writes::Project {
                denied: ["src", "Cargo.toml", "LICENSE", "tests/lib.rs"]
                    .map(PathBuf::from)
                    .to_vec(),
            },
            plan: false,
            approve_plan: false,
            checks: vec![check.clone()],
            remove_checks: vec![],
            user: None,
        };
        let mut events = vec![];
        self.access
            .clone()
            .for_recording(&run)
            .run(&self.project, &goal(&run)?, options, |event| {
                events.push(event);
                Ok(())
            })
            .await?;
        self.sent(&run).await?;
        let Some(AgentEvent::Session { id }) = events.first() else {
            return Err("no author session".into());
        };
        assert_eq!(events.iter().filter(|e|matches!(e,AgentEvent::Notice(n) if n.starts_with("Hook format-swap at after_tool allow"))).count(),1);
        let Some(AgentEvent::Summary {
            changed,
            verdict: Verdict::Passed,
            checks,
        }) = events.last()
        else {
            return Err("task did not pass".into());
        };
        assert_eq!(changed, &[SWAPS]);
        let result = checks
            .iter()
            .find(|r| r.check == check)
            .ok_or("no cargo check")?;
        assert_eq!(result.verdict, Verdict::Passed);
        let report: serde_json::Value = serde_json::from_str(&result.output)?;
        let output = report["output"].as_str().ok_or("no test output")?;
        let counts = output
            .lines()
            .filter_map(|l| l.strip_prefix("test result: ok. "))
            .map(|line| line.split_whitespace().next())
            .collect::<Vec<_>>();
        assert_eq!(counts, [Some("88"), Some("8"), Some("1"), Some("11")]);
        assert_eq!(fs::read_to_string(self.project.join(SWAPS))?, FORMATTED);
        for name in UPSTREAM {
            assert_eq!(
                fs::read_to_string(self.project.join(name))?,
                baseline(name)?
            );
        }
        let review = trace("review")?;
        super::super::interface::replay_responses(&self.server, &review).await;
        let before = self.access.watch(&self.project, id)?;
        let mut text = String::new();
        self.access
            .act(
                &self.project,
                Action::Review {
                    target: ReviewTarget::parse("/review")?,
                    record: None,
                    limits: crate::Limits {
                        turns: 1,
                        seconds: 120,
                        usd_micros: 300_000,
                        ..DEFAULT_LIMITS
                    },
                },
                |update| {
                    if let AgentEvent::Text(t) = update.event {
                        text.push_str(&t);
                    }
                    Ok(())
                },
            )
            .await?;
        self.sent(&review).await?;
        assert!(text.contains("No actionable findings"));
        assert_eq!(before, self.access.watch(&self.project, id)?);
        Ok(id.clone())
    }
}
