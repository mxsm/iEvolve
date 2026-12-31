mod comparison;
mod stage;

use super::*;
use crate::{DEFAULT_LIMITS, PermissionMode, SessionOptions, User, Writes};
use ievolve_core::{AgentEvent, Check, ItemKind, ModelEvent, RunError, Stop, Verdict};
use ievolve_model::{Recording, openai::response_body};
use ievolve_tools::Change;
use sha2::{Digest, Sha256};

const STAGES: [&str; 3] = ["question", "plan", "fix"];
const SOURCE: &str = "src/lib.rs";
const FILES: [&str; 5] = [
    "Cargo.toml",
    "LICENSE",
    SOURCE,
    "tests/lib.rs",
    "tests/regression.rs",
];
const ORIGINAL: &str = "2ef37193d29a68fbaa5e9134b914d96ca401dc95d37f8defeb77a223b8e13ef5";
const FIXED: &str = "18a5a9bd24ea3b2332da611f37d2a60a330c40347649b01dfdf9985bcdd85951";

fn baseline(name: &str) -> Result<String> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/strsim");
    Ok(fs::read_to_string(dir.join(name))?.replace("\r\n", "\n"))
}

fn digest(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

fn recording(stage: &str) -> Result<Recording> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays");
    let data = Recording::load(&dir.join(format!("strsim-{stage}.json")))?;
    assert_eq!(data.model, DEFAULT_MODEL);
    assert_eq!(data.effort, DEFAULT_EFFORT);
    assert_eq!(data.date, "2026-12-26");
    // Authorize only the reviewed inspection before dispatching a command
    // from a recording, even in the isolated copy.
    for event in data.turns.iter().flat_map(|turn| &turn.events) {
        if let ModelEvent::Item(item) = event
            && let ItemKind::ToolCall {
                name, arguments, ..
            } = item.kind()?
        {
            match name.as_str() {
                "read" | "search" | "update_plan" => {}
                "edit" if stage == "fix" => {
                    let change: Change = serde_json::from_str(&arguments)?;
                    assert!(matches!(&change, Change::Edit { path, .. } if path == SOURCE));
                }
                "shell" if stage == "plan" => assert_eq!(
                    serde_json::from_str::<serde_json::Value>(&arguments)?,
                    serde_json::json!({"command":"sed -n '70,145p' src/lib.rs","background":false})
                ),
                _ => return Err("unexpected tool".into()),
            }
        }
    }
    Ok(data)
}

fn goal(data: &Recording) -> Result<String> {
    let item = data.turns[0].request.items.last().ok_or("missing goal")?;
    let msg: serde_json::Value = serde_json::from_str(item.raw.get())?;
    let text = msg["content"].as_str().ok_or("missing text")?.to_owned();
    assert_eq!(*item, ievolve_model::encode(NewInput::User(text.clone()))?);
    Ok(text)
}

fn replayed_source() -> Result<Vec<u8>> {
    let mut source = baseline(SOURCE)?.into_bytes();
    assert_eq!(digest(&source), ORIGINAL);
    let mut prefix = Vec::new();
    for stage in STAGES {
        let data = recording(stage)?;
        assert!(!goal(&data)?.is_empty());
        for turn in &data.turns {
            assert!(turn.request.items.starts_with(&prefix));
            assert!(turn.request.items.len() > prefix.len());
            prefix.clone_from(&turn.request.items);
            let Some(ModelEvent::Finished {
                stop: Stop::Complete,
                usage,
            }) = turn.events.last()
            else {
                return Err("unfinished response".into());
            };
            assert!(PriceTable::default().estimate(&data.model, usage)? > 0);
            for event in &turn.events {
                let ModelEvent::Item(item) = event else {
                    continue;
                };
                prefix.push(item.clone());
                if let ItemKind::ToolCall {
                    name, arguments, ..
                } = item.kind()?
                    && name == "edit"
                {
                    let change: Change = serde_json::from_str(&arguments)?;
                    source = change.replacement(Some(&source))?;
                }
            }
        }
        assert_eq!(
            digest(&source),
            if stage == "fix" { FIXED } else { ORIGINAL }
        );
    }
    Ok(source)
}

#[test]
fn strsim_recordings_preserve_every_turn_and_reproduce_the_source() -> Result {
    replayed_source()?;
    Ok(())
}

struct ApprovePlan(String);

impl User for ApprovePlan {
    fn approve(
        &self,
        event: &AgentEvent,
        _: crate::Offer<'_>,
    ) -> std::result::Result<Option<crate::ApprovalReply>, RunError> {
        let AgentEvent::ApprovalRequested { request, effects } = event else {
            return Err(RunError {
                code: "unexpected_question".into(),
            });
        };
        assert!(effects.is_empty() && !self.0.is_empty());
        assert_eq!(request, &format!("Start work on this plan?\n{}", self.0));
        Ok(Some(crate::ApprovalReply::Once))
    }
}

fn copy_fixture(root: &Path) -> Result<Vec<(String, String)>> {
    fs::create_dir_all(root.join("src"))?;
    fs::create_dir_all(root.join("tests"))?;
    let mut files = vec![];
    for name in FILES {
        let text = baseline(name)?;
        fs::write(root.join(name), &text)?;
        files.push((name.to_owned(), text));
    }
    Ok(files)
}

#[tokio::test]
#[ignore = "requires the live local runner for the independent acceptance check"]
async fn replay_strsim_question_plan_and_fix_across_reopened_sessions() -> Result {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("strsim");
    let files = copy_fixture(&root)?;
    let (requirement, command) = include_str!("../../../../../tests/fixtures/strsim-check.txt")
        .trim_end()
        .split_once('=')
        .ok_or("missing check")?;
    let check = Check {
        shell: ievolve_core::CheckShell::PosixSh,
        requirement: requirement.into(),
        command: command.into(),
    };
    let (red, _) = ievolve_commands::run_writable(files, command, false)?;
    assert_eq!(red.status, Some(1));
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    temporary(tmp.path(), &server, vault.clone()).set(&root, true)?;
    let mut id: Option<String> = None;
    let mut approval = ApprovePlan(String::new());
    let mut expected = vec![];
    for (index, stage) in STAGES.into_iter().enumerate() {
        let plan = stage == "plan";
        let fix = stage == "fix";
        let data = recording(stage)?;
        super::interface::replay_responses(&server, &data).await;
        for turn in &data.turns {
            expected.push(response_body(&turn.request)?);
        }
        let client = temporary(tmp.path(), &server, vault.clone()).for_recording(&data);
        let options = SessionOptions {
            id: id.as_deref(),
            limits: DEFAULT_LIMITS,
            record: None,
            mode: if index == 0 {
                PermissionMode::ReadOnly
            } else {
                PermissionMode::Auto
            },
            writes: if index == 0 {
                Writes::Disabled
            } else {
                Writes::Project {
                    denied: if fix { vec!["tests".into()] } else { vec![] },
                }
            },
            plan,
            approve_plan: fix,
            checks: if fix { vec![check.clone()] } else { vec![] },
            remove_checks: vec![],
            user: Some(&approval),
        };
        let mut events = vec![];
        client
            .run(&root, &goal(&data)?, options, |event| {
                events.push(event);
                Ok(())
            })
            .await?;
        let Some(AgentEvent::Session { id: current }) = events.first() else {
            return Err("missing session id".into());
        };
        assert_eq!(id.get_or_insert(current.clone()), current);
        assert!(events.contains(&AgentEvent::Checkpoint { message: index + 1 }));
        assert!(client.watch(&root, current)? == expected);
        let sent = server.received_requests().await.ok_or("missing requests")?;
        assert_eq!(sent.len(), expected.len());
        for (i, (actual, bytes)) in sent.iter().zip(&expected).enumerate() {
            assert!(actual.body == *bytes, "request {} changed", i + 1);
        }
        if plan {
            let mut proposal = crate::interaction::Proposal::default();
            for event in &events {
                proposal.observe(event);
            }
            approval = ApprovePlan(proposal.content());
        }
        if fix {
            assert!(events.contains(&AgentEvent::Acceptance(vec![check.clone()])));
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, AgentEvent::ApprovalRequested { .. }))
            );
            let Some(AgentEvent::Summary {
                changed,
                checks,
                verdict: Verdict::Passed,
            }) = events.last()
            else {
                return Err("missing passing verdict".into());
            };
            assert_eq!(changed.as_slice(), [SOURCE]);
            assert_eq!(checks.len(), 1);
            assert_eq!(checks[0].check, check);
            assert_eq!(checks[0].verdict, Verdict::Passed);
            assert!(events.contains(&AgentEvent::Checked(checks[0].clone())));
        }
        for name in FILES {
            let bytes = fs::read(root.join(name))?;
            if name == SOURCE {
                assert_eq!(digest(&bytes), if fix { FIXED } else { ORIGINAL });
            } else {
                assert!(
                    bytes == baseline(name)?.as_bytes(),
                    "unexpected change to {name}"
                );
            }
        }
    }
    Ok(())
}

#[cfg(feature = "live")]
fn docker(root: &Path, expected: i32) -> Result<String> {
    #[cfg(unix)]
    {
        // Only the public fixture is mounted. Its parent stays private.
        use std::os::unix::fs::PermissionsExt;
        for dir in [root.to_owned(), root.join("src"), root.join("tests")] {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o755))?;
        }
        for name in FILES {
            fs::set_permissions(root.join(name), fs::Permissions::from_mode(0o644))?;
        }
    }
    let path = root
        .to_str()
        .filter(|s| !s.contains(','))
        .ok_or("invalid mount path")?;
    let mount = format!("type=bind,source={path},target=/source,readonly");
    let output = std::process::Command::new("docker")
        .args([
            "run",
            "--rm",
            "--pull=never",
            "--network",
            "none",
            "--read-only",
        ])
        .args(["--cap-drop", "ALL", "--security-opt", "no-new-privileges"])
        .args([
            "--pids-limit",
            "128",
            "--memory",
            "1g",
            "--user",
            "65534:65534",
        ])
        .args([
            "--tmpfs",
            "/tmp:rw,exec,nosuid,nodev,size=768m",
            "--mount",
            &mount,
        ])
        .args(["-e", "RUST_TEST_THREADS=1", "-e", "CARGO_BUILD_JOBS=1"])
        .args(["-e", "HOME=/tmp", "-e", "CARGO_HOME=/tmp/cargo"])
        .args([
            "-e",
            "CARGO_INCREMENTAL=0",
            "-e",
            "RUSTUP_HOME=/usr/local/rustup",
        ])
        .args([
            "rust:1.95.0-trixie",
            "sh",
            "-ec",
            r#"
            for tool in codex claude pi dsh; do
                if command -v "$tool"; then exit 90; fi
            done
            mkdir /tmp/project
            cp -R /source/. /tmp/project/
            cd /tmp/project
            rustc -V
            timeout 120 cargo test --offline
        "#,
        ])
        .output()?;
    assert_eq!(output.status.code(), Some(expected));
    let text = String::from_utf8(output.stdout)?;
    assert!(text.starts_with("rustc 1.95.0 "));
    for size in [88, 8] {
        assert!(text.contains(&format!(
            "test result: ok. {size} passed; 0 failed; 0 ignored"
        )));
    }
    Ok(text)
}

#[cfg(feature = "live")]
#[test]
#[ignore = "requires Docker with a preloaded rust:1.95.0-trixie image"]
fn strsim_docker_rejects_the_baseline_and_accepts_the_replayed_fix() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("source");
    copy_fixture(&root)?;
    let red = docker(&root, 101)?;
    assert!(red.contains("test result: FAILED. 0 passed; 2 failed; 0 ignored"));
    assert_eq!(red.matches("scored 0.6833333333333332").count(), 2);
    fs::write(root.join(SOURCE), replayed_source()?)?;
    let green = docker(&root, 0)?;
    for name in [
        "jaro_counts_both_transpositions",
        "winkler_counts_both_transpositions",
    ] {
        assert!(red.contains(&format!("test {name} ... FAILED")));
        assert!(green.contains(&format!("test {name} ... ok")));
    }
    for size in [2, 11] {
        assert!(green.contains(&format!(
            "test result: ok. {size} passed; 0 failed; 0 ignored"
        )));
    }
    Ok(())
}
