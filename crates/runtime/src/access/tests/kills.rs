//! Real process death with an encrypted journal and a disposable project.
use super::*;
use crate::{User, changes::Files, recovery::recover};
use ievolve_core::{AgentEvent, RunError, ToolCall, ToolOutput};
use ievolve_supervisor::Session;
use serde_json::{json, value::to_raw_value};
use std::{
    process::{Command, Stdio},
    thread,
    time::{Instant, UNIX_EPOCH},
};

const CHILD: &str = "IEVOLVE_TEST_KILL_CASE";
const TARGET: &str = "note.txt";
const AFTER: &str = "x!\r\n";
const BEFORE: &str = "x\r\n";

// The only shared credential is the disposable store's own encryption key.
// Never fall back to the operating system's credentials.
struct Vault(PathBuf);

impl Credentials for Vault {
    fn save(&self, name: &str, secret: &SecretString) -> std::result::Result<(), CredentialError> {
        assert!(name.starts_with("storage-"));
        fs::write(&self.0, secret.expose_secret()).map_err(|_| CredentialError::Unavailable)
    }

    fn get(&self, name: &str) -> std::result::Result<SecretString, CredentialError> {
        if name == NAME {
            return Ok(FAKE.into());
        }
        if name == "deepseek" {
            return Err(CredentialError::Missing);
        }
        assert!(name.starts_with("storage-"));
        fs::read_to_string(&self.0)
            .map(SecretString::from)
            .map_err(|_| CredentialError::Missing)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Point {
    Intent,
    Applied,
    Conflict,
    Snapshot,
    RacingResult,
    Finished,
}

use Point::*;
mod takeover;

// Stratify each ten trials so random sampling cannot miss an entire class.
const CASES: [(&str, Point); 10] = [
    ("edit", Intent),
    ("edit", Applied),
    ("edit", Conflict),
    ("write", Intent),
    ("write", Snapshot),
    ("write", RacingResult),
    ("shell", Intent),
    ("shell", Applied),
    ("shell", Snapshot),
    ("shell", Finished),
];

fn call(tool: &str) -> Result<ToolCall> {
    let args = match tool {
        "edit" => json!({"path":TARGET, "old_string":"x", "new_string":"x!"}),
        "write" => json!({"path":TARGET, "content":AFTER}),
        "shell" => json!({"command":"printf 'x!\\r\\n' >> note.txt", "background":false}),
        _ => return Err("unknown fixture".into()),
    };
    Ok(ToolCall {
        call_id: "only-once".into(),
        name: tool.into(),
        arguments: to_raw_value(&args)?,
    })
}

fn child(index: usize) -> Result {
    let root = std::env::current_dir()?;
    if !root
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with("iev-kill-"))
        || fs::read(root.join("fixture"))? != index.to_string().as_bytes()
    {
        return Err("not a fresh kill fixture".into());
    }
    let (tool, point) = CASES[index];
    let project = root.join("project");
    let state = root.join("a".repeat(64));
    let vault = Vault(root.join("vault"));
    fs::create_dir(&project)?;
    let before = (tool == "edit").then_some(BEFORE.as_bytes());
    if let Some(bytes) = before {
        fs::write(project.join(TARGET), bytes)?;
    }
    let mut session = Session::open(&state, &vault, None)?;
    let files = Files::open(&project, &state)?;
    let mut workspace = files.workspace()?;
    session.checkpoint(&workspace.snapshot()?.to_string())?;
    let call = call(tool)?;
    if tool == "shell" {
        session.command_started(&call)?;
    } else {
        session.file_started(&call, before, AFTER.as_bytes())?;
    }
    if point != Intent {
        // Publish exactly the bytes a staged command or file tool would write.
        workspace.replace(Path::new(TARGET), before, AFTER.as_bytes())?;
    }
    if matches!(point, Snapshot | RacingResult | Finished) {
        session.snapshot_taken(&workspace.snapshot()?.to_string())?;
    }
    let result = ToolOutput {
        image: None,
        ok: true,
        output: "published".into(),
    };
    if point == Finished {
        session.command_finished(&call.call_id, &result)?;
    }
    fs::write(root.join("partial"), session.id())?;
    fs::rename(root.join("partial"), root.join("ready"))?;
    if point == RacingResult {
        // The parent can interrupt the real journal append on either side of sync.
        thread::sleep(Duration::from_millis(2));
        session.command_finished(&call.call_id, &result)?;
    }
    thread::sleep(Duration::from_secs(15));
    Err("owner was never killed".into())
}

fn interrupt(root: &Path, index: usize, delay: u8) -> Result<String> {
    fs::write(root.join("fixture"), index.to_string())?;
    let mut owner = Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "access::tests::kills::ten_random_process_kills",
            "--nocapture",
        ])
        .current_dir(root)
        .env_clear()
        .env(CHILD, index.to_string())
        .env("HOME", root)
        .env("TEMP", root)
        .env("TMP", root)
        .env("TMPDIR", root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()?;
    let ready = root.join("ready");
    let start = Instant::now();
    while !ready.exists() && start.elapsed() < Duration::from_secs(10) {
        if let Some(status) = owner.try_wait()? {
            return Err(format!("fixture exited before kill: {status}").into());
        }
        thread::sleep(Duration::from_millis(1));
    }
    thread::sleep(Duration::from_micros(u64::from(delay) * 16));
    let killed = owner.kill();
    let status = owner.wait()?;
    killed?;
    assert!(!status.success());
    Ok(fs::read_to_string(ready)?)
}

struct Answer(&'static str);
impl User for Answer {
    fn approve(
        &self,
        event: &AgentEvent,
        _: crate::Offer<'_>,
    ) -> std::result::Result<Option<crate::ApprovalReply>, RunError> {
        assert!(matches!(event, AgentEvent::ApprovalRequested { .. }));
        Ok(Some(crate::ApprovalReply::typed(self.0)))
    }
}

async fn trial(index: usize, delay: u8) -> Result {
    let root = tempfile::Builder::new().prefix("iev-kill-").tempdir()?;
    let id = interrupt(root.path(), index, delay)?;
    let (tool, point) = CASES[index];
    let project = root.path().join("project");
    let state = root.path().join("a".repeat(64));
    let vault = Vault(root.path().join("vault"));
    let path = project.join(TARGET);
    if point == Conflict {
        fs::write(&path, "user edit")?;
    }
    let expected = match (point, tool) {
        (Intent, "edit") => Some(BEFORE),
        (Intent, _) => None,
        (Conflict, _) => Some("user edit"),
        _ => Some(AFTER),
    };
    // Rewriting even identical bytes must be observable.
    if expected.is_some() {
        fs::File::options()
            .write(true)
            .open(&path)?
            .set_modified(UNIX_EPOCH + Duration::from_secs(1_000_000_000))?;
    }
    let unchanged = || -> Result {
        if let Some(expected) = expected {
            assert_eq!(fs::read(&path)?, expected.as_bytes());
            assert_eq!(
                fs::metadata(&path)?.modified()?,
                UNIX_EPOCH + Duration::from_secs(1_000_000_000)
            );
        } else {
            assert!(!path.try_exists()?);
        }
        Ok(())
    };
    let files = Files::open(&project, &state)?;
    let open = || Session::open(&state, &vault, Some(&id));
    let mut session = open()?;
    if point != RacingResult {
        assert_eq!(session.pending_command().is_some(), point != Finished);
    }
    let ambiguous = point == Conflict || (tool == "shell" && point != Finished);
    let mut prompts = vec![];
    let first = recover(
        &project,
        &files,
        &mut session,
        &vault,
        None,
        &mut |_, event| {
            if let AgentEvent::ApprovalRequested { request, .. } = event {
                prompts.push(request);
            }
            Ok(())
        },
    )
    .await;
    unchanged()?;
    if ambiguous {
        assert!(matches!(first, Err(e) if e.code == "recovery_required"));
        assert_eq!(prompts.len(), 1);
        if point != Intent {
            let kind = if point == Conflict {
                "Modified"
            } else {
                "Added"
            };
            assert!(
                prompts[0].contains(TARGET) && prompts[0].contains(kind),
                "{prompts:?}"
            );
        }
        assert!(session.pending_command().is_some());
        assert!(
            recover(
                &project,
                &files,
                &mut session,
                &vault,
                Some(&Answer("no")),
                &mut |_, _| Ok(())
            )
            .await
            .is_err()
        );
        unchanged()?;
        drop(session);
        session = open()?;
        assert!(session.pending_command().is_some());
        recover(
            &project,
            &files,
            &mut session,
            &vault,
            Some(&Answer("yes")),
            &mut |_, _| Ok(()),
        )
        .await?;
    } else {
        first?;
        assert!(prompts.is_empty());
    }
    assert!(session.pending_command().is_none());
    drop(session);
    let mut reopened = open()?;
    assert!(reopened.pending_command().is_none());
    recover(
        &project,
        &files,
        &mut reopened,
        &vault,
        None,
        &mut |_, _| Ok(()),
    )
    .await?;
    let [(recorded, result)] = reopened.unreported() else {
        return Err("expected exactly one durable outcome".into());
    };
    assert_eq!(recorded.call_id, "only-once");
    assert_eq!(result.ok, !ambiguous && point != Intent);
    assert!(reopened.command_started(&call(tool)?).is_err());
    unchanged()
}

async fn exercise(rounds: usize) -> Result {
    for _ in 0..rounds {
        let mut order: Vec<_> = (0..CASES.len()).collect();
        while !order.is_empty() {
            let mut random = [0; 2];
            getrandom::fill(&mut random).map_err(|_| "random source unavailable")?;
            let index = order.swap_remove(usize::from(random[0]) % order.len());
            trial(index, random[1]).await.map_err(|error| {
                format!("kill {:?}, jitter {}: {error}", CASES[index], random[1])
            })?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn ten_random_process_kills() -> Result {
    if let Some(case) = std::env::var_os(CHILD) {
        return child(case.to_string_lossy().parse()?);
    }
    exercise(1).await
}

#[tokio::test]
#[ignore = "extended local run: 100 real process kills"]
async fn hundred_random_process_kills() -> Result {
    exercise(10).await
}
