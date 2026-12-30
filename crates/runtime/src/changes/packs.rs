//! Supplementary checks run offline and never publish edits.
use super::*;
use ievolve_core::{Check, CheckResult, Verdict};
use std::time::{SystemTime, UNIX_EPOCH};

impl Changes {
    /// Run only a named check from a pinned pack. Its private command never
    /// becomes a user requirement, a model tool argument or a recovery prompt.
    pub(crate) fn pack_check(
        &self,
        pack: &str,
        name: &str,
        command: &str,
        deadline: Instant,
    ) -> Result<(CheckResult, Option<Snapshot>)> {
        let start = Instant::now();
        let started_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| error("clock_failed"))?
            .as_millis() as u64;
        let deadline = deadline.min(self.deadline);
        let commands = &self.gate.commands;
        let in_budget = || -> Result<bool> {
            commands.ensure_running()?;
            let now = Instant::now();
            if now >= self.deadline {
                return Err(error("time_limit"));
            }
            Ok(now < deadline)
        };
        let receipt = |verdict, output| CheckResult {
            evidence: None,
            check: Check {
                shell: ievolve_core::CheckShell::PosixSh,
                requirement: format!("Pack {pack}: {name}"),
                command: name.to_owned(),
            },
            started_ms,
            duration_ms: start.elapsed().as_millis() as u64,
            verdict,
            output,
        };
        let missing = |reason: &str| Ok((receipt(Verdict::NotVerified, reason.to_owned()), None));
        let timeout = || missing("The pack check reached its time limit.");
        if !in_budget()? {
            return timeout();
        }

        // The current checks.toml schema predates native Windows commands.
        if !ievolve_core::CheckShell::native().is_posix() {
            return missing("shell_mismatch. This pack check requires POSIX sh.");
        }

        // A pack cannot grant a fresh approval, lift a session refusal or
        // repeat an uncertain operation. Only a disposable copy is writable.
        let policy = self.policy()?;
        let evaluation = policy.evaluate(&[Effect::Unknown]);
        if self.gate.command_mode()? != crate::PermissionMode::Auto
            || crate::terminal::needs_git_confirmation(command)
            || evaluation.decision != Decision::Allow
        {
            return missing("The current permissions prevent this pack check.");
        }
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).map_err(|_| error("no_check_id"))?;
        let call = ToolCall {
            call_id: format!("pack-{}", hex::encode(nonce)),
            name: "run_check".into(),
            arguments: serde_json::value::to_raw_value(
                &serde_json::json!({"pack":pack, "check":name}),
            )
            .map_err(|_| error("invalid_check"))?,
        };
        let key = commands.checked_key(&call)?;
        if command.contains("[REDACTED]")
            || redact(command, &key) != command
            || ievolve_tools::sensitive_snapshot_file(Path::new(""), command.as_bytes())
        {
            return missing("Sensitive pack check withheld.");
        }
        let available = self.gate.sandbox();
        if !in_budget()? {
            return timeout();
        }
        let rules = commands.policy.evaluate(&[Effect::Unknown]);
        if decide(self.gate.mode, self.gate.plan, available, &rules) != Decision::Allow {
            return missing("The sandbox is unavailable or its policy blocks this pack check.");
        }

        let before = self.snapshot(&[])?;
        let staged = stage(&commands.root, &commands.policy, &key);
        if !in_budget()? {
            return timeout();
        }
        let Ok(mut files) = staged else {
            return missing("The sandbox copy could not be prepared.");
        };
        // Staging applies the command policy. Intersect it with any narrower
        // read scope recorded by the session, including across resume.
        let limits = evaluation.sandbox.ok_or_else(|| error("sandbox_denied"))?;
        if limits
            .refusals()
            .iter()
            .any(|e| matches!(e, Effect::Read(_)))
        {
            files.retain(|(path, _)| limits.permits(&Effect::Read(path.into())));
        }
        if self.version()? != before {
            return Err(error("workspace_changed"));
        }
        if !in_budget()? {
            return timeout();
        }

        if commands.control.pause_pending() {
            return missing("Paused before the pack check started.");
        }
        self.session()?.command_started(&call)?;
        // Even a project with approved downloads gets no broker here.
        let run = ievolve_sandbox::ProjectSandbox::new(&self.project, &commands.tools).run(
            files,
            command,
            false,
            deadline.saturating_duration_since(Instant::now()),
            || commands.control.cancelled() || Instant::now() >= deadline,
        );
        let complete = || {
            if self.snapshot(&[])? != before {
                return Err(error("workspace_changed"));
            }
            if !in_budget()? {
                return timeout();
            }
            let Ok((update, discarded)) = run else {
                return missing("The sandbox could not run the pack check.");
            };
            let Some(code) = update
                .status
                .filter(|_| !update.unsupported && discarded.is_empty())
            else {
                return missing("No usable pack check result.");
            };
            if code == 124 {
                return timeout();
            }
            let verdict = crate::verification::check_verdict(Some(i64::from(code)), code == 0);
            if verdict == Verdict::NotVerified {
                return missing("The pack check could not start a program it needs.");
            }
            let output = diagnostics(&update.output, command, &key);
            Ok((
                receipt(verdict, format!("Exit code {code}.\n{output}")),
                Some(before),
            ))
        };
        let outcome = complete();

        // Settle the intent even on cancellation, timeout or a stale copy.
        // Recovery only needs the outcome. Never store pack diagnostics as
        // an unreported model tool result or as an acceptance receipt.
        let passed = matches!(&outcome, Ok((r, _)) if r.verdict == Verdict::Passed);
        let result = ToolOutput {
            ok: passed,
            image: None,
            output: if passed {
                "Pack check passed.".into()
            } else {
                "Pack check did not pass.".into()
            },
        };
        self.session()?.command_finished(&call.call_id, &result)?;
        commands.ensure_running()?;
        outcome
    }
}

// Programs can echo the full shell invocation in diagnostics.
fn diagnostics(output: &str, command: &str, key: &SecretString) -> String {
    let safe = redact(&redact(output, &command.into()), key);
    if ievolve_tools::sensitive_snapshot_file(Path::new(""), safe.as_bytes()) {
        "[REDACTED]".into()
    } else {
        safe
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        PermissionMode::{Ask, Auto, ReadOnly},
        access::{NAME, test_credentials},
        capture::RunLog,
        interaction::Channel,
        terminal::Commands,
    };
    use ievolve_store::consent::{ConsentStore, Level, Settings};
    use std::{fs, time::Duration};

    type Test<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

    fn setup(root: &Path) -> Test<Changes> {
        let project = root.join("project");
        fs::create_dir(&project)?;
        fs::write(project.join("source"), "original")?;
        fs::write(project.join("ievolve-checks.json"), "[]")?;
        let store = Arc::new(ConsentStore::new(root.join("state")));
        store.configure(
            &project,
            &Settings {
                level: Level::Unrestricted,
                ..Settings::default()
            },
        )?;
        let state = store.state_root(&project, true)?;
        let vault = test_credentials();
        vault.save(NAME, &"synthetic-only-credential".into())?;
        let mut session = Session::open(&state, &*vault, None)?;
        let mut files = Files::open(&project, &state)?;
        let writes = Writes::Project { denied: vec![] };
        files.start(&mut session, &writes)?;
        let log = RunLog {
            session: Arc::new(Mutex::new(session)),
            vault,
            example: None,
        };
        let mut commands = Commands::new(&project, log)?;
        commands.policy.refuse(Effect::Read("blocked".into()))?;
        let gate = Gate {
            commands: Arc::new(commands),
            channel: Channel::new().0,
            mode: Auto,
            available: true.into(),
            plan: false,
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        Ok(Changes::new(gate, &project, files, &writes, deadline)?.with_egress(store))
    }

    #[test]
    fn unavailable_or_restricted_checks_cannot_acquire_permission() -> Test {
        let dir = tempfile::tempdir()?;
        let mut changes = setup(dir.path())?;
        for (mode, available, command) in [
            (ReadOnly, true, "true"),
            (Ask, true, "true"),
            (Auto, false, "true"),
            (Auto, true, "git push origin main"),
            (Auto, true, "echo synthetic-only-credential"),
            (Auto, true, "echo [REDACTED]"),
        ] {
            changes.gate.mode = mode;
            changes.gate.available = available.into();
            let (result, _) = changes.pack_check("compat", "reader", command, changes.deadline)?;
            assert_eq!(result.verdict, Verdict::NotVerified);
            assert!(!serde_json::to_string(&result)?.contains(command));
            assert!(changes.session()?.refusals().is_empty());
            assert!(changes.session()?.unreported().is_empty());
        }
        changes.session()?.decline(&[Effect::Unknown])?;
        let (result, _) = changes.pack_check("compat", "reader", "true", changes.deadline)?;
        assert_eq!(result.verdict, Verdict::NotVerified);
        changes.session()?.refuse(&[Effect::Unknown])?;
        let (result, _) = changes.pack_check("compat", "reader", "true", changes.deadline)?;
        assert_eq!(result.verdict, Verdict::NotVerified);
        let session = changes.session()?;
        assert_eq!(session.refusals(), [Effect::Unknown]);
        assert!(session.unreported().is_empty());
        assert!(session.pending_command().is_none());
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn untagged_pack_commands_do_not_reach_the_windows_sandbox() -> Test {
        let dir = tempfile::tempdir()?;
        let mut changes = setup(dir.path())?;
        changes.gate.available = Default::default();
        let (result, snapshot) =
            changes.pack_check("compat", "reader", "exit 0", changes.deadline)?;
        assert_eq!(result.verdict, Verdict::NotVerified);
        assert!(result.check.shell.is_posix());
        assert!(result.output.contains("shell_mismatch"));
        assert!(result.evidence.is_none() && snapshot.is_none());
        assert!(changes.gate.available.get().is_none());
        assert!(changes.session()?.pending_command().is_none());
        Ok(())
    }

    #[test]
    fn exhausted_pack_time_cannot_start_a_check_or_extend_the_task() -> Test {
        let dir = tempfile::tempdir()?;
        let mut changes = setup(dir.path())?;
        let (result, snapshot) = changes.pack_check("compat", "reader", "true", Instant::now())?;
        assert!(snapshot.is_none());
        assert_eq!(result.verdict, Verdict::NotVerified);
        let later = changes.deadline;
        changes.deadline = Instant::now();
        let expired = changes.pack_check("compat", "reader", "true", later);
        assert!(matches!(expired, Err(e) if e.code == "time_limit"));
        changes.deadline = later;
        changes.gate.commands.control.cancel();
        let cancelled = changes.pack_check("compat", "reader", "true", later);
        assert!(matches!(cancelled, Err(e) if e.code == "interrupted"));
        assert!(changes.session()?.pending_command().is_none());
        assert!(changes.session()?.unreported().is_empty());
        Ok(())
    }

    #[test]
    #[ignore = "requires Bubblewrap and the local process helper"]
    fn pack_checks_are_offline_and_discard_every_write() -> Test {
        let dir = tempfile::tempdir()?;
        let changes = setup(dir.path())?;
        let project = &changes.project;
        fs::write(project.join(".gitignore"), "ignored\n")?;
        for name in ["ignored", ".env", "blocked", "refused"] {
            fs::write(project.join(name), "hidden")?;
        }
        let refused = Effect::Read("refused".into());
        changes.session()?.refuse(std::slice::from_ref(&refused))?;
        let required = Check {
            shell: ievolve_core::CheckShell::native(),
            requirement: "reader".into(),
            command: "exit 9".into(),
        };
        changes
            .session()?
            .add_project_checks(std::slice::from_ref(&required))?;
        let original = changes.version()?;
        let command = concat!(
            "set -e; test \"$(cat source)\" = original; test ! -e scratch; ",
            "test ! -e ignored; test ! -e .env; test ! -e blocked; test ! -e refused; ",
            "test -z \"$HTTP_PROXY$http_proxy$HTTPS_PROXY$https_proxy$OPENAI_API_KEY\"; ",
            "python3 -I -c 'import socket; assert all(n == \"lo\" for _,n in socket.if_nameindex())'; ",
            "echo edited > source; echo forged > ievolve-checks.json; touch scratch"
        );
        for _ in 0..2 {
            let (result, snapshot) =
                changes.pack_check("compat", "reader", command, changes.deadline)?;
            assert_eq!(snapshot, Some(original));
            assert_eq!(result.verdict, Verdict::Passed, "{}", result.output);
            assert_eq!(result.check.command, "reader");
            assert_ne!(result.check, required);
            assert_eq!(changes.version()?, original);
        }
        assert_eq!(changes.changed()?, (0, vec![]));
        assert_eq!(fs::read(project.join("source"))?, b"original");
        assert_eq!(fs::read(project.join("ievolve-checks.json"))?, b"[]");
        assert!(!project.join("scratch").try_exists()?);
        let store = changes.egress.as_ref().ok_or("missing egress")?;
        assert!(store.connections(project)?.is_empty());
        assert_eq!(store.settings(project)?.level, Level::Unrestricted);
        let session = changes.session()?;
        assert_eq!(session.checks(), [required]);
        assert_eq!(session.refusals(), [refused]);
        assert_eq!(session.last_sequence(), 0);
        assert!(session.pending_command().is_none());
        assert_eq!(session.unreported().len(), 2);
        for (call, result) in session.unreported() {
            assert!(!call.arguments.get().contains("forged"));
            assert!(!result.output.contains("forged"));
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires Bubblewrap and the local process helper"]
    fn a_concurrent_edit_invalidates_the_result_and_settles_the_intent() -> Test {
        let dir = tempfile::tempdir()?;
        let changes = setup(dir.path())?;
        std::thread::scope(|scope| -> Test {
            let worker =
                scope.spawn(|| changes.pack_check("compat", "reader", "sleep 1", changes.deadline));
            while changes.session()?.pending_command().is_none() {
                if worker.is_finished() {
                    return Err("check did not start".into());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            fs::write(changes.project.join("source"), "external")?;
            let result = worker.join().map_err(|_| "check worker failed")?;
            assert!(matches!(result, Err(e) if e.code == "workspace_changed"));
            Ok(())
        })?;
        assert_eq!(fs::read(changes.project.join("source"))?, b"external");
        let session = changes.session()?;
        assert!(session.pending_command().is_none());
        assert!(matches!(session.unreported(), [(_, out)] if !out.ok));
        Ok(())
    }

    #[test]
    #[ignore = "requires Bubblewrap and the local process helper"]
    fn only_an_actual_pack_check_failure_requests_a_repair() -> Test {
        let dir = tempfile::tempdir()?;
        let changes = setup(dir.path())?;
        for command in ["exit 126", "ievolve-missing-program"] {
            let (result, snapshot) =
                changes.pack_check("compat", "reader", command, changes.deadline)?;
            assert!(snapshot.is_none());
            assert_eq!(result.verdict, Verdict::NotVerified);
            assert!(!result.output.contains(command));
        }
        let command = concat!(
            "printf mismatch >&2; printf 'synthetic-only-%s' credential; ",
            "printf passed; cat /proc/$$/cmdline; exit 7"
        );
        let (result, snapshot) =
            changes.pack_check("compat", "reader", command, changes.deadline)?;
        assert_eq!(snapshot, Some(changes.version()?));
        assert_eq!(result.verdict, Verdict::Failed);
        assert!(result.output.contains("mismatch"));
        assert!(!result.output.contains("synthetic-only-credential"));
        assert!(!serde_json::to_string(&result)?.contains(command));
        assert!(changes.session()?.checks().is_empty());
        assert!(changes.session()?.pending_command().is_none());
        Ok(())
    }
}
