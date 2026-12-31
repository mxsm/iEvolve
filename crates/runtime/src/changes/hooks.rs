//! Hook stdout is a policy decision. Never put the input or output in the journal.
use super::*;
use ievolve_commands::Update;
use ievolve_policy::Decision as HookDecision;
use std::time::Duration;

/// Judge the answer of a hook that ran outside the native tool loop.
pub(crate) fn hook_decision(
    update: Update,
    changed: bool,
    key: &SecretString,
) -> Result<HookDecision> {
    Invocation::Policy {
        input: "",
        timeout: Duration::ZERO,
        publish: false,
    }
    .decide(update, changed, key)
}

enum Invocation<'a> {
    Policy {
        input: &'a str,
        timeout: Duration,
        publish: bool,
    },
    Check,
}

impl Invocation<'_> {
    fn decide(&self, update: Update, changed: bool, key: &SecretString) -> Result<HookDecision> {
        match update.status {
            None => return Err(error("hook_unavailable")),
            Some(124) => return Err(error("hook_timeout")),
            Some(0) if !update.unsupported => {}
            _ => return Err(error("hook_failed")),
        }
        if matches!(self, Self::Check) {
            return Ok(HookDecision::Allow);
        }
        if redact(&update.output, key) != update.output {
            return Err(error("hook_failed"));
        }
        let decision = crate::hooks::parse(&update.output)?;
        if let HookDecision::Block(text) | HookDecision::AddCheck(text) = &decision
            && (redact(text, key) != *text
                || ievolve_tools::sensitive_snapshot_file(Path::new(""), text.as_bytes()))
        {
            return Err(error("hook_failed"));
        }
        if changed && matches!(decision, HookDecision::AddCheck(_)) {
            return Err(error("hook_failed"));
        }
        Ok(decision)
    }
}

impl Changes {
    pub(crate) fn hook(
        &self,
        name: &str,
        command: &str,
        input: &str,
        timeout: Duration,
        deadline: Instant,
        publish: bool,
    ) -> Result<HookDecision> {
        self.invoke_hook(
            name,
            command,
            deadline.min(self.deadline),
            Invocation::Policy {
                input,
                timeout,
                publish,
            },
        )
    }

    pub(crate) fn hook_check(&self, name: &str, command: &str) -> Result<bool> {
        match self.invoke_hook(name, command, self.deadline, Invocation::Check) {
            Ok(decision) => Ok(matches!(decision, HookDecision::Allow)),
            Err(e) if e.code == "hook_failed" => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Most hooks run several times without a change in between. The version
    /// hashes every project file, so an equal one permits the same copy.
    fn hook_files(&self, version: Snapshot, key: &SecretString) -> Result<Vec<(String, String)>> {
        let mut last = self.hook_copy.lock().map_err(unavailable)?;
        if let Some((known, files)) = &*last
            && *known == version
        {
            return Ok(files.clone());
        }
        let commands = &self.gate.commands;
        let files = stage(&commands.root, &commands.policy, key)?;
        // A file may have changed while it was copied.
        *last = (self.version()? == version).then(|| (version, files.clone()));
        Ok(files)
    }

    fn invoke_hook(
        &self,
        name: &str,
        command: &str,
        deadline: Instant,
        invocation: Invocation<'_>,
    ) -> Result<HookDecision> {
        if !ievolve_commands::HAS_LINUX_BRIDGE {
            return Err(error("hook_unavailable"));
        }
        // Collect even a read-only hook's proposals to detect edits bundled with add_check.
        // A named check only supplies an exit status and always discards its scratch files.
        let (tool, input, timeout, publish) = match invocation {
            Invocation::Policy {
                input,
                timeout,
                publish,
            } => ("shell", input, timeout, publish && self.publish),
            Invocation::Check => ("run_check", "{}", Duration::from_secs(600), false),
        };
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).map_err(|_| error("hook_unavailable"))?;
        let call = ToolCall {
            name: tool.into(),
            call_id: format!("hook-{}", hex::encode(nonce)),
            arguments: serde_json::value::to_raw_value(
                &serde_json::json!({"hook":name,"command":command}),
            )
            .map_err(|_| error("hook_unavailable"))?,
        };
        let commands = &self.gate.commands;
        if !self.gate.hook_allowed()? {
            return Err(error("hook_refused"));
        }
        let key = commands.checked_key(&call)?;
        if redact(input, &key) != input {
            return Err(error("hook_refused"));
        }
        let version = self.snapshot(&[])?;
        let staged = self.hook_files(version, &key)?;
        let original = BTreeMap::from_iter(staged.iter().cloned());
        if commands.control.pause_pending() {
            return Ok(HookDecision::Block("Hook paused.".into()));
        }
        self.session()?.command_started(&call)?;
        let mut replacements = Vec::new();
        let mut applied = 0;
        let execute = || {
            let start = Instant::now();
            let limit = deadline.saturating_duration_since(start).min(timeout);
            if limit.is_zero() {
                return Err(error("time_limit"));
            }
            let result = ievolve_commands::run_hook(
                staged,
                command,
                input,
                matches!(invocation, Invocation::Policy { .. }),
                limit,
                &commands.tools,
                || commands.control.cancelled() || Instant::now() >= deadline,
            );
            commands.ensure_running()?;
            if Instant::now() >= deadline {
                return Err(error("time_limit"));
            }
            if start.elapsed() >= limit {
                return Err(error("hook_timeout"));
            }
            let (update, changes) = result.map_err(|e| match e.kind() {
                std::io::ErrorKind::TimedOut => error("hook_timeout"),
                _ => error("hook_unavailable"),
            })?;
            let decision = invocation.decide(update, !changes.is_empty(), &key)?;
            if !changes.is_empty() && matches!(decision, HookDecision::Allow) {
                replacements = self
                    .replacements(changes, &original, publish, &key)?
                    .ok_or_else(|| error("hook_refused"))?;
                if !self.approve_batch(&replacements, &key)? {
                    if commands.control.pause_pending() {
                        return Ok(HookDecision::Block("Hook edits paused.".into()));
                    }
                    return Err(error("hook_refused"));
                }
                applied = self.apply_approved(&call, &replacements)?;
                if applied != replacements.len() {
                    return Err(error("hook_refused"));
                }
            }
            Ok(decision)
        };
        let outcome = execute();
        let output = match &outcome {
            Ok(HookDecision::Block(_)) => failure("Hook blocked."),
            Err(_) => failure("Hook failed."),
            _ => ToolOutput {
                ok: true,
                image: None,
                output: "Hook completed.".into(),
            },
        };
        self.finish(&call, output, &replacements[..applied])?;
        commands.ensure_running()?;
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOOK: Invocation<'static> = Invocation::Policy {
        input: "{}",
        timeout: Duration::from_secs(1),
        publish: true,
    };

    fn reply(output: &str) -> Update {
        Update {
            output: output.into(),
            status: Some(0),
            unsupported: false,
        }
    }

    #[test]
    fn only_a_successful_allow_can_publish() {
        let key = "sample-credential".into();
        let allow = r#"{"decision":"allow"}"#;
        let block = r#"{"decision":"block","reason":"stop"}"#;
        let add = r#"{"decision":"add_check","name":"lint"}"#;
        assert!(matches!(
            HOOK.decide(reply(allow), true, &key),
            Ok(HookDecision::Allow)
        ));
        assert!(matches!(
            HOOK.decide(reply(""), true, &key),
            Ok(HookDecision::Allow)
        ));
        assert!(matches!(
            HOOK.decide(reply(block), true, &key),
            Ok(HookDecision::Block(_))
        ));
        assert!(matches!(
            HOOK.decide(reply(add), false, &key),
            Ok(HookDecision::AddCheck(_))
        ));
        for invalid in [
            add,
            "bad input",
            r#"{"decision":"block","reason":"sample-credential"}"#,
            r#"{"decision":"block","reason":"sample\u002dcredential"}"#,
        ] {
            assert!(HOOK.decide(reply(invalid), true, &key).is_err());
        }
        for status in [None, Some(1), Some(124)] {
            assert!(
                HOOK.decide(
                    Update {
                        status,
                        ..reply(allow)
                    },
                    true,
                    &key
                )
                .is_err()
            );
        }
        assert!(
            HOOK.decide(
                Update {
                    unsupported: true,
                    ..reply(allow)
                },
                false,
                &key
            )
            .is_err()
        );
    }

    #[test]
    fn an_extra_check_cannot_report_success_through_stdout() {
        let key = "sample-credential".into();
        let fake = Update {
            status: Some(1),
            ..reply(r#"{"decision":"allow"}"#)
        };
        assert!(!matches!(
            Invocation::Check.decide(fake, false, &key),
            Ok(HookDecision::Allow)
        ));
        assert!(matches!(
            Invocation::Check.decide(reply("ordinary program output"), false, &key),
            Ok(HookDecision::Allow)
        ));
    }
}
