use super::*;
use crate::{
    changes::{Changes, Files},
    meter::Meter,
    verification::Verification,
};
use ievolve_core::Check;
use ievolve_store::credentials::{CredentialError, Credentials};
use ievolve_supervisor::Session;
use serde_json::{Value, value::to_raw_value};
use std::{
    fs, thread,
    time::{Duration, Instant},
};

type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;

#[derive(Default)]
struct Vault(OnceLock<SecretString>);
impl Credentials for Vault {
    fn save(&self, name: &str, secret: &SecretString) -> Result<(), CredentialError> {
        assert!(name.starts_with("storage-"));
        self.0
            .set(secret.clone())
            .map_err(|_| CredentialError::Unavailable)
    }
    fn get(&self, name: &str) -> Result<SecretString, CredentialError> {
        if name == NAME {
            return Ok("synthetic-only-credential".into());
        }
        if name == "deepseek" {
            return Err(CredentialError::Missing);
        }
        self.0.get().cloned().ok_or(CredentialError::Missing)
    }
}

fn setup(root: &Path) -> Test<Arc<Commands>> {
    let project = root.join("project");
    fs::create_dir(&project)?;
    fs::write(project.join("prior"), "saved")?;
    let vault = Arc::new(Vault::default());
    let session = Session::open(&root.join("a".repeat(64)), &*vault, None)?;
    let log = RunLog {
        session: Arc::new(Mutex::new(session)),
        vault,
        example: None,
    };
    Ok(Arc::new(Commands::controlled(
        &project,
        log,
        Default::default(),
        Default::default(),
    )?))
}

#[test]
fn single_edit_review_does_not_probe_or_claim_a_command_boundary() -> Test {
    let tmp = tempfile::tempdir()?;
    let mut gate = Gate {
        commands: setup(tmp.path())?,
        available: OnceLock::new(),
        mode: PermissionMode::Ask,
        channel: crate::interaction::Channel::new().0,
        plan: false,
    };
    assert!(gate.single_edit_only(true));
    assert!(!gate.single_edit_only(false));
    for mode in [PermissionMode::ReadOnly, PermissionMode::Auto] {
        gate.mode = mode;
        assert!(!gate.single_edit_only(true));
    }
    assert!(gate.available.get().is_none());
    gate.mode = PermissionMode::Ask;
    gate.available = true.into();
    assert!(!gate.single_edit_only(true));

    let file = Action::Edit {
        path: "cart.js".into(),
    };
    gate.commands.control.approvals.allow(file.clone());
    gate.available = false.into();
    assert!(gate.single_edit_only(true));
    assert!(!gate.commands.control.approvals.allows(&file));
    Ok(())
}

#[cfg(windows)]
#[test]
fn overlapping_tool_grants_prevent_automatic_actions() -> Test {
    let temp = crate::toolchains::tool_fixture()?;
    let mut commands = setup(temp.path())?;
    let folder = temp.path().join("project/tools");
    fs::create_dir(&folder)?;
    Arc::get_mut(&mut commands).ok_or("unexpected owner")?.tools =
        crate::SandboxToolGrant::prepare(&[folder.to_string_lossy().into_owned()])?;
    let gate = Gate {
        commands,
        available: OnceLock::new(),
        mode: PermissionMode::Auto,
        channel: crate::interaction::Channel::new().0,
        plan: false,
    };
    assert!(!gate.sandbox());
    assert_eq!(gate.available.get(), Some(&false));
    assert!(!gate.hook_allowed()?);
    Ok(())
}

fn call(id: &str, name: &str, args: Value) -> Test<ToolCall> {
    Ok(ToolCall {
        call_id: id.into(),
        name: name.into(),
        arguments: to_raw_value(&args)?,
    })
}

#[test]
fn job_labels_hide_arguments_assignments_and_terminal_escapes() {
    let key = SecretString::from("synthetic-only");
    assert_eq!(job_label("/usr/bin/sleep 8", &key), "sleep");
    for command in [
        "KEY=private/value sleep 8",
        "synthetic-only arg",
        "\u{1b}[31mred",
        "a\u{202e}b",
    ] {
        assert_eq!(job_label(command, &key), "shell");
    }
}

#[test]
fn a_cancelled_session_does_not_dispatch_or_record_new_commands() -> Test {
    let tmp = tempfile::tempdir()?;
    let commands = setup(tmp.path())?;
    commands.control.cancel();
    let read = call(
        "pending",
        "process",
        json!({"id":"none","action":"read","input":""}),
    )?;
    let result = commands.perform(&read, TerminalAction::Read { id: "none".into() });
    assert!(matches!(result, Err(e) if e.code == "interrupted"));
    let session = commands.log.session.lock().map_err(|_| "lock")?;
    assert!(session.pending_command().is_none() && session.unreported().is_empty());
    Ok(())
}

#[tokio::test]
async fn cancellation_does_not_erase_a_concurrent_explicit_refusal() -> Test {
    let tmp = tempfile::tempdir()?;
    let commands = setup(tmp.path())?;
    let (channel, mut prompts) = crate::interaction::Channel::new();
    let gate = Gate {
        commands: commands.clone(),
        available: true.into(),
        mode: PermissionMode::Ask,
        channel,
        plan: false,
    };
    let request = call(
        "confirm",
        "shell",
        json!({"command":"true","background":false}),
    )?;
    let worker = tokio::task::spawn_blocking(move || {
        gate.authorize(&request, crate::terminal::Confirm::Session)
    });
    let prompt = tokio::time::timeout(Duration::from_secs(3), prompts.recv())
        .await?
        .ok_or("no prompt")?;
    commands.control.cancel();
    prompt
        .reply
        .send(crate::interaction::Reply::Decision(
            crate::ApprovalReply::Refuse(None),
        ))
        .map_err(|_| "no receiver")?;
    assert!(matches!(worker.await?, Err(e) if e.code == "interrupted"));
    assert_eq!(
        commands.log.session.lock().map_err(|_| "lock")?.declined(),
        [Effect::Unknown]
    );
    Ok(())
}

#[test]
#[ignore = "requires Bubblewrap and the local process helper"]
fn job_updates_do_not_consume_output_and_shutdown_survives_cancellation() -> Test {
    let tmp = tempfile::tempdir()?;
    let commands = setup(tmp.path())?;
    let launch = |id, command: &str| -> Test<String> {
        let shell = call(id, "shell", json!({"command":command,"background":true}))?;
        let result = commands.perform(
            &shell,
            TerminalAction::Shell {
                command: command.into(),
                background: true,
            },
        )?;
        let json: Value = serde_json::from_str(&result.output)?;
        Ok(json["id"].as_str().ok_or("id")?.to_owned())
    };
    let id = launch("one", "read value; printf done")?;
    assert_eq!(commands.control.jobs(), [format!("{id} read")]);
    let send = call(
        "input",
        "process",
        json!({"id":id,"action":"send","input":"go\n"}),
    )?;
    commands.perform(
        &send,
        TerminalAction::Send {
            id: id.clone(),
            input: "go\n".into(),
        },
    )?;
    let start = Instant::now();
    while !commands.control.jobs().is_empty() {
        commands.refresh_jobs();
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(10));
    }
    let read = call(
        "output",
        "process",
        json!({"id":id,"action":"read","input":""}),
    )?;
    let out = commands.perform(&read, TerminalAction::Read { id })?;
    assert!(out.ok && out.output.contains("done"));
    let id = launch("two", "sleep 12")?;
    assert_eq!(commands.control.jobs(), [format!("{id} sleep")]);
    commands.control.cancel();
    commands.shutdown()?;
    assert!(commands.control.jobs().is_empty());
    assert!(commands.jobs.lock().map_err(|_| "lock")?.is_empty());
    Ok(())
}

#[tokio::test]
#[ignore = "requires Bubblewrap and the local process helper"]
async fn interrupting_a_shell_or_acceptance_check_settles_its_intent() -> Test {
    for mode in ["shell", "write", "check"] {
        let tmp = tempfile::tempdir()?;
        let commands = setup(tmp.path())?;
        let project = tmp.path().join("project");
        let files = Files::open(&project, &tmp.path().join("a".repeat(64)))?;
        let gate = Gate {
            commands: commands.clone(),
            available: OnceLock::new(),
            mode: PermissionMode::Auto,
            channel: crate::interaction::Channel::new().0,
            plan: false,
        };
        let writes = if mode == "write" {
            crate::Writes::Project { denied: vec![] }
        } else {
            crate::Writes::Disabled
        };
        let changes = Arc::new(Changes::new(
            gate,
            &project,
            files,
            &writes,
            Instant::now() + Duration::from_secs(20),
        )?);
        assert!(changes.gate.sandbox());
        let script = "sleep 8";
        let work = async {
            if mode == "check" {
                let check = Check {
                    shell: ievolve_core::CheckShell::native(),
                    requirement: "test".into(),
                    command: script.into(),
                };
                commands
                    .log
                    .session
                    .lock()
                    .map_err(|_| "lock")?
                    .add_project_checks(std::slice::from_ref(&check))?;
                let verification = Verification {
                    timeline: ievolve_kernel::timing::Timeline::new(1, true),
                    baseline: Some(changes.baseline()),
                    changes,
                    required: vec![check],
                    log: commands.log.clone(),
                    meter: Arc::new(Mutex::new(Meter::limited(crate::DEFAULT_LIMITS))),
                };
                verification
                    .verify(|_| Ok(()), &mut Vec::new(), None)
                    .await?;
            } else {
                let command = if mode == "write" {
                    "echo staged > prior; sleep 8"
                } else {
                    script
                };
                let shell = call(
                    "running",
                    "shell",
                    json!({"command":command,"background":false}),
                )?;
                tokio::task::spawn_blocking(move || {
                    changes.perform(
                        &shell,
                        TerminalAction::Shell {
                            command: command.into(),
                            background: false,
                        },
                    )
                })
                .await??;
            }
            Ok::<_, Box<dyn std::error::Error>>(())
        };
        let interrupt = async {
            let start = Instant::now();
            while commands
                .log
                .session
                .lock()
                .map_err(|_| "lock")?
                .pending_command()
                .is_none()
            {
                if start.elapsed() > Duration::from_secs(5) {
                    return Err("no pending intent".into());
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            commands.control.cancel();
            Ok::<_, Box<dyn std::error::Error>>(Instant::now())
        };
        let (result, cancelled) = tokio::join!(work, interrupt);
        assert!(cancelled?.elapsed() < Duration::from_secs(5));
        let err = result.err().ok_or("unexpected success")?;
        assert!(matches!(err.downcast_ref::<RunError>(), Some(e) if e.code == "interrupted"));
        assert_eq!(fs::read(project.join("prior"))?, b"saved");
        let session = commands.log.session.lock().map_err(|_| "lock")?;
        assert!(session.pending_command().is_none());
        assert!(matches!(session.unreported(), [(_, out)] if !out.ok));
    }
    Ok(())
}
