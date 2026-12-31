//! Terminate only the spawned terminal controller, at an acknowledged boundary.
use super::*;
use crate::desktop::{Action, ActionResult, Desktop, GrantMode, Prompts, SessionItem};
use std::io::{BufRead, Write};

const TERMINAL: &str = "IEVOLVE_TEST_TERMINAL_TAKEOVER";
const COMMAND: &str = "printf 'running\\n'; sleep 6";

fn client(root: &Path) -> CloudAccess {
    CloudAccess {
        bundled_skills: &[],
        selection: None,
        folder: None,
        lease: None,
        consent: Arc::new(ConsentStore::new(root.join("state"))),
        credentials: Arc::new(Vault(root.join("vault"))),
        web_download: |_, _| panic!("unexpected download"),
        endpoint: String::new(),
        toolset: Default::default(),
    }
}

fn signal(root: &Path, value: &str) -> Result {
    fs::write(root.join("part"), value)?;
    fs::rename(root.join("part"), root.join("ready"))?;
    Ok(())
}

struct Waiting(PathBuf);
impl User for Waiting {
    fn approve(
        &self,
        event: &AgentEvent,
        _: crate::Offer<'_>,
    ) -> std::result::Result<Option<crate::ApprovalReply>, RunError> {
        assert!(matches!(event, AgentEvent::ApprovalRequested { .. }));
        signal(&self.0, "approval").map_err(|_| RunError {
            code: "fixture".into(),
        })?;
        let mut input = String::new();
        let _ = std::io::stdin().read_line(&mut input);
        Ok(None)
    }
}

fn terminal(mode: &str) -> Result {
    let root = std::env::current_dir()?;
    if !root
        .file_name()
        .is_some_and(|s| s.to_string_lossy().starts_with("iev-handoff-"))
        || fs::read_to_string(root.join("fixture"))? != mode
    {
        return Err("unrecognized fixture".into());
    }
    let project = root.join("project");
    let access = client(&root);
    let (owner, session) = access.claim(&project, None)?;
    let state = access.consent.state_root(&project, false)?;
    let mut journal = Session::open(&state, &*owner.credentials, Some(&session))?;
    journal.record_event(&AgentEvent::Text("Observed".into()))?;
    fs::write(root.join("id.tmp"), &session)?;
    fs::rename(root.join("id.tmp"), root.join("id"))?;
    let mut input = String::new();
    std::io::stdin().lock().read_line(&mut input)?;
    if input.trim() != "advance" {
        return Err("lost controller".into());
    }
    journal.record_event(&AgentEvent::Text(" progress".into()))?;
    let files = Files::open(&project, &state)?;
    let mut ws = files.workspace()?;
    journal.checkpoint(&ws.snapshot()?.to_string())?;
    let mut job = None;
    match mode {
        "approval" => {
            let event = AgentEvent::ApprovalRequested {
                request: "write note.txt".into(),
                effects: vec![],
            };
            crate::interaction::approve(event, Some(&Waiting(root.clone())), &mut |event| {
                journal.record_event(&event).map(|_| ())
            })?;
            return Err("unexpected approval".into());
        }
        "command" => {
            let mut request = call("shell")?;
            request.arguments = to_raw_value(&json!({"command":COMMAND,"background":false}))?;
            journal.command_started(&request)?;
            let process = ievolve_commands::spawn_files(vec![], COMMAND, false)?;
            assert!(!process.is_finished());
            job = Some(process);
        }
        "write" => {
            journal.file_started(&call("write")?, None, AFTER.as_bytes())?;
            ws.replace(Path::new(TARGET), None, AFTER.as_bytes())?;
            // The rename landed. The final result has not been committed yet.
        }
        _ => return Err("unexpected case".into()),
    }
    signal(&root, mode)?;
    thread::sleep(Duration::from_secs(35));
    drop(job);
    Err("controller was not killed".into())
}

struct Owned(std::process::Child);
impl Drop for Owned {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

impl Owned {
    fn until(&mut self, path: &Path) -> Result<String> {
        let deadline = Instant::now() + Duration::from_secs(25);
        while !path.try_exists()? {
            assert!(
                Instant::now() < deadline,
                "terminal did not reach the requested boundary"
            );
            assert!(
                self.0.try_wait()?.is_none(),
                "terminal exited before the test interrupted it"
            );
            thread::sleep(Duration::from_millis(10));
        }
        Ok(fs::read_to_string(path)?)
    }
}

#[test]
#[ignore = "terminates three disposable terminal controllers and starts a local command runner"]
fn desktop_recovers_after_terminal_death() -> Result {
    if let Ok(mode) = std::env::var(TERMINAL) {
        return terminal(&mode);
    }
    for mode in ["approval", "write", "command"] {
        let dir = tempfile::Builder::new().prefix("iev-handoff-").tempdir()?;
        let root = dir.path().canonicalize()?;
        let project = root.join("project");
        fs::create_dir(&project)?;
        fs::write(root.join("fixture"), mode)?;
        let access = client(&root);
        access.set(&project, true)?;
        let key = access.remember_project(&project)?;
        let prompts = Prompts::default();
        let desktop = Desktop::new(access.clone()).with_prompts(prompts.clone());
        let mut child = Owned(
            Command::new(std::env::current_exe()?)
                .args([
                    "--exact",
                    "--ignored",
                    "access::tests::kills::takeover::desktop_recovers_after_terminal_death",
                    "--nocapture",
                ])
                .current_dir(&root)
                .env(TERMINAL, mode)
                .env("IEVOLVE_HOME", root.join("state"))
                .env("HOME", &root)
                .env("TEMP", &root)
                .env("TMP", &root)
                .env("TMPDIR", &root)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()?,
        );
        let session = child.until(&root.join("id"))?;
        let id = format!("{key}-{session}");
        let claim = |after| Action::TakeOver {
            id: id.clone(),
            after,
            mode: GrantMode::Read,
        };
        let first = desktop
            .session(&id)
            .map_err(|e| format!("{mode} first read {e:?}"))?;
        assert_eq!(first.data.data.problem.ok_or("no owner")?.code, "terminal");
        assert_eq!(first.data.data.can_control, Some(false));
        assert!(matches!(
            desktop.act(claim(first.seq)),
            ActionResult::Refused { .. } | ActionResult::Stale
        ));
        writeln!(child.0.stdin.as_mut().ok_or("terminal pipe")?, "advance")?;
        assert_eq!(child.until(&root.join("ready"))?, mode);
        assert!(desktop.follow(&id, first.seq)?.is_some());
        let watched = desktop
            .session(&id)
            .map_err(|e| format!("{mode} live read {e:?}"))?;
        assert!(
            watched
                .data
                .data
                .items
                .iter()
                .any(|row| matches!(row,SessionItem::Text{text} if text.contains("progress")))
        );
        assert!(
            !watched
                .data
                .data
                .items
                .iter()
                .any(|row| matches!(row, SessionItem::Approval { .. }))
        );
        assert!(prompts.approval().is_none());
        assert!(!matches!(
            desktop.act(claim(watched.seq)),
            ActionResult::Done { .. }
        ));
        child.0.kill()?;
        assert!(!child.0.wait()?.success());
        let target = project.join(TARGET);
        let modified = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        if mode == "write" {
            fs::File::options()
                .write(true)
                .open(&target)?
                .set_modified(modified)?;
        }
        let released = desktop
            .session(&id)
            .map_err(|e| format!("{mode} after termination {e:?}"))?;
        assert_eq!(released.data.data.can_take_over, Some(true));
        assert!(matches!(desktop.act(claim(first.seq)), ActionResult::Stale));
        assert!(matches!(
            desktop.act(claim(released.seq)),
            ActionResult::Done { .. }
        ));
        let deadline = Instant::now() + Duration::from_secs(25);
        let mut decisions = 0;
        loop {
            assert!(
                Instant::now() < deadline,
                "recovery did not complete for {mode}"
            );
            if let Some(request) = prompts.approval() {
                assert_eq!(mode, "command");
                assert!(request.facts.iter().any(|f| f.value.contains("sleep 6")));
                assert!(access.claim(&project, Some(&session)).is_err());
                let approved = decisions == 1;
                assert!(matches!(
                    prompts.approve(&id, &request.id, &request.digest, approved),
                    ActionResult::Done { .. }
                ));
                decisions += 1;
            }
            let view = desktop
                .session(&id)
                .map_err(|e| format!("{mode} recovery {e:?}"))?;
            if !view.data.data.running {
                if mode == "command" && decisions == 1 {
                    assert_eq!(view.data.data.can_take_over, Some(true));
                    assert!(matches!(
                        desktop.act(claim(view.seq)),
                        ActionResult::Done { .. }
                    ));
                } else {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(decisions, if mode == "command" { 2 } else { 0 });
        assert!(!matches!(
            desktop.act(claim(released.seq)),
            ActionResult::Done { .. }
        ));
        let data = Desktop::new(access.clone())
            .session(&id)
            .map_err(|e| format!("{mode} reopening {e:?}"))?
            .data
            .data;
        assert_eq!(data.can_control, Some(true));
        assert_eq!(data.can_take_over, Some(false));
        assert!(data.problem.is_none());
        assert!(matches!(data.mode, GrantMode::Read));
        let state = access.consent.state_root(&project, false)?;
        let observed = Session::open(&state, &*access.credentials, Some(&session))?;
        assert!(observed.pending_command().is_none());
        match mode {
            "write" => {
                assert_eq!(fs::read_to_string(&target)?, AFTER);
                assert_eq!(fs::metadata(&target)?.modified()?, modified);
                assert!(matches!(observed.unreported(),[(_,r)] if r.ok));
            }
            "command" => assert!(
                matches!(observed.unreported(),[(_,r)] if !r.ok && r.output.contains("unknown"))
            ),
            _ => assert!(observed.unreported().is_empty()),
        }
        if mode != "write" {
            assert!(!target.exists());
        }
    }
    Ok(())
}
