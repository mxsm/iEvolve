use super::*;
use crate::{changes, terminal, verification};
use ievolve_store::redact::redact;
use ievolve_tools::{Change, Project};
use secrecy::SecretString;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    time::{SystemTime, UNIX_EPOCH},
};

fn refused() -> io::Error {
    io::Error::other("Unsafe, unsupported or stale proposal. Review the project again.")
}

pub(super) fn clean(text: &str) -> String {
    redact(text, &SecretString::from(""))
}
pub(super) fn snapshot(project: &Path) -> io::Result<Files> {
    let root = Project::open(project).map_err(io::Error::other)?;
    let policy = terminal::policy(project).map_err(io::Error::other)?;
    let mut files =
        terminal::stage(&root, &policy, &SecretString::from("")).map_err(io::Error::other)?;
    files.sort();
    Ok(files)
}

pub(super) fn overlay(
    original: &[(String, String)],
    changes: &[(String, String)],
) -> io::Result<Files> {
    let mut files: BTreeMap<_, _> = original.iter().cloned().collect();
    for (path, after) in changes {
        if path.eq_ignore_ascii_case(verification::CONFIG)
            || clean(path) != *path
            || clean(after) != *after
            || Change::validate_write(path, after).is_err()
            || files.get(path).is_some_and(|s| s.contains("[REDACTED]"))
        {
            return Err(refused());
        }
        files.insert(path.clone(), after.clone());
    }
    Ok(files.into_iter().collect())
}

pub(super) fn checks(project: &Path, extra: &[Check]) -> io::Result<Vec<Check>> {
    let invalid = || io::Error::other("Invalid project checks");
    let root = Project::open(project).map_err(|_| invalid())?;
    let configured: Vec<Check> = match root.current(verification::CONFIG).map_err(|_| invalid())? {
        None => vec![],
        Some(bytes) if bytes.len() <= 128 * 1024 => {
            serde_json::from_slice(&bytes).map_err(|_| invalid())?
        }
        _ => return Err(invalid()),
    };
    let checks = ievolve_supervisor::fresh_checks(&configured, extra).map_err(|_| invalid())?;
    if checks
        .iter()
        .any(|c| clean(&c.command) != c.command || clean(&c.requirement) != c.requirement)
    {
        return Err(invalid());
    }
    Ok(checks)
}

#[cfg(test)]
thread_local! {
    // Count actual dispatches on one blocking controller, including pack checks.
    pub(super) static DISPATCHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Use the sandbox's interruptible wait and process-tree cleanup for every
/// independent check. A late result cannot race cancellation into a pass.
pub(super) fn check_copy(
    files: Files,
    command: &str,
    tools: &[String],
    deadline: Instant,
    cancelled: &dyn Fn() -> bool,
) -> io::Result<ievolve_sandbox::Update> {
    let stopped = || cancelled() || Instant::now() >= deadline;
    if stopped() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    #[cfg(test)]
    DISPATCHES.set(DISPATCHES.get() + 1);
    let (out, discarded) = ievolve_sandbox::run_cancellable(
        files,
        command,
        false,
        deadline.saturating_duration_since(Instant::now()),
        tools,
        stopped,
    )?;
    if stopped() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    if out.unsupported || !discarded.is_empty() || out.status == Some(124) {
        return Err(io::Error::other("Incomplete independent check"));
    }
    Ok(out)
}

fn run_check(
    files: &Files,
    check: &Check,
    checks: &Checks<'_>,
    cancelled: &dyn Fn() -> bool,
) -> io::Result<CheckResult> {
    let started_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_millis() as u64;
    let start = Instant::now();
    let result = check_copy(
        files.clone(),
        &check.command,
        checks.tools,
        checks.deadline,
        cancelled,
    )?;
    let verdict =
        verification::check_verdict(result.status.map(i64::from), result.status == Some(0));
    Ok(CheckResult {
        evidence: None,
        check: check.clone(),
        started_ms,
        duration_ms: start.elapsed().as_millis() as u64,
        verdict,
        output: clean(&result.output),
    })
}

/// Private frozen inputs for showing a combined report and rerunning an
/// explicitly revised specification. Presentation fields grant no authority.
pub(super) struct Verification {
    receipt: String,
    required: Vec<Check>,
    tools: Vec<String>,
    pub(super) deadline: Instant,
    baseline: String,
    snapshot: String,
    inputs_sha256: String,
}

pub(super) struct Checks<'a> {
    pub required: &'a [Check],
    pub tools: &'a [String],
    pub deadline: Instant,
}

impl CloudAccess {
    #[cfg(test)]
    pub(super) fn verify_agent(
        &self,
        project: &Path,
        original: Files,
        attempt: Attempt,
        usage: Usage,
        checks: Checks<'_>,
    ) -> io::Result<Proposal> {
        self.evaluate_agent(project, original, attempt, usage, checks)?
            .receipt(self, "dsh")
    }

    #[cfg(test)]
    pub(super) fn evaluate_agent(
        &self,
        project: &Path,
        original: Files,
        attempt: Attempt,
        usage: Usage,
        checks: Checks<'_>,
    ) -> io::Result<Proposal> {
        self.evaluate_cancellable(project, original, attempt, usage, checks, &|| false)
    }

    pub(super) fn evaluate_cancellable(
        &self,
        project: &Path,
        original: Files,
        attempt: Attempt,
        usage: Usage,
        checks: Checks<'_>,
        cancelled: &dyn Fn() -> bool,
    ) -> io::Result<Proposal> {
        let mut results = Vec::new();
        let mut changed_results = None;
        let proposed = overlay(&original, &attempt.changes)?;
        let tests = TestChanges::find(&original, &attempt.changes, checks.required);
        let mut verdict = Verdict::NotVerified;
        let collected = attempt.stop == "end_turn"
            && !attempt.status.unsupported
            && attempt.status.status == Some(0);
        if collected && !cancelled() && Instant::now() < checks.deadline {
            if let Some(judged) = tests.original_view(&original, &proposed) {
                results = self.run_checks(project, &judged, &checks, cancelled)?;
                let changed = if results.len() == checks.required.len()
                    && !cancelled()
                    && Instant::now() < checks.deadline
                {
                    self.run_checks(project, &proposed, &checks, cancelled)?
                } else {
                    Vec::new()
                };
                verdict = ievolve_supervisor::verdict(checks.required, &results);
                // Applying the proposal applies its tests too, so both must pass.
                verdict = verdict.and(ievolve_supervisor::verdict(checks.required, &changed));
                changed_results = Some(changed);
            } else {
                results = self.run_checks(project, &proposed, &checks, cancelled)?;
                verdict = ievolve_supervisor::verdict(checks.required, &results);
            }
        }
        if !tests.review.is_empty() {
            verdict = verdict.and(Verdict::NotVerified);
        }
        // Only a failure of the original tests is a decision about the tests.
        let depends_on_tests = tests.review.is_empty()
            && results.len() == checks.required.len()
            && results.iter().all(|r| r.verdict != Verdict::NotVerified)
            && ievolve_supervisor::verdict(checks.required, &results) == Verdict::Failed
            && changed_results.as_ref().is_some_and(|changed| {
                ievolve_supervisor::verdict(checks.required, changed) == Verdict::Passed
            });
        let mut proposal = Proposal {
            #[cfg(feature = "learning")]
            collected,
            verification: Verification {
                receipt: String::new(),
                required: checks.required.to_vec(),
                tools: checks.tools.to_vec(),
                deadline: checks.deadline,
                baseline: changes::acceptance::tree(&original),
                snapshot: changes::acceptance::tree(&proposed),
                inputs_sha256: changes::acceptance::identity(
                    &original,
                    &proposed,
                    checks.required,
                    checks.tools,
                )
                .map_err(io::Error::other)?,
            },
            pack_events: vec![],
            id: String::new(),
            project: project.into(),
            original,
            attempt,
            usage,
            results,
            changed_results,
            tests,
            verdict,
            depends_on_tests,
        };
        proposal.stop_if_needed(cancelled());
        Ok(proposal)
    }

    fn run_checks(
        &self,
        project: &Path,
        files: &Files,
        checks: &Checks<'_>,
        cancelled: &dyn Fn() -> bool,
    ) -> io::Result<Vec<CheckResult>> {
        let mut results = Vec::new();
        for check in checks.required {
            if cancelled() || Instant::now() >= checks.deadline {
                break;
            }
            if self.sandbox_tools(project).map_err(io::Error::other)? != checks.tools {
                return Err(io::Error::other("Check tool folders changed"));
            }
            let Ok(result) = run_check(files, check, checks, cancelled) else {
                break;
            };
            results.push(result);
        }
        Ok(results)
    }

    // The session directory is an anonymous mount, already gone at this
    // point. Persist only a receipt. No prompts, filenames or session text.
    #[cfg(test)]
    pub(super) fn save_agent_receipt(
        &self,
        project: &Path,
        usage: &Usage,
        verdict: Verdict,
    ) -> io::Result<String> {
        self.receipt_for("dsh", project, usage, verdict, &[])
    }
    fn receipt_for(
        &self,
        agent: &str,
        project: &Path,
        usage: &Usage,
        verdict: Verdict,
        events: &[ievolve_core::PackEvent],
    ) -> io::Result<String> {
        let root = self
            .consent
            .state_root(project, true)
            .map_err(io::Error::other)?;
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(io::Error::other)?;
        let id = hex::encode(bytes);
        let mut file = fs::File::create_new(root.join(format!("agent-{id}.json")))?;
        let mut data = serde_json::json!({"agent":agent,"requests":usage.requests,"tokens":usage.total_tokens,"verdict":verdict});
        if !events.is_empty() {
            data["pack_events"] = serde_json::to_value(events)?;
        }
        file.write_all(&serde_json::to_vec(&data)?)?;
        file.sync_all()?;
        Ok(id)
    }

    /// Inspect current bytes under the approved names without reserving a
    /// handoff, rerunning the worker or resuming publication.
    pub fn agent_publication(
        &self,
        project: &Path,
        id: &str,
    ) -> io::Result<Option<ievolve_core::Publication>> {
        recovery::catalog(self, project, id)?
            .read_publication(id)
            .map_err(io::Error::other)?
            .map(|bytes| {
                changes::publication::decode(project, id, &bytes).map_err(io::Error::other)
            })
            .transpose()
    }

    pub fn delete_agent_run(&self, project: &Path, id: &str) -> io::Result<()> {
        if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(refused());
        }
        let root = self
            .consent
            .state_root(project, false)
            .map_err(io::Error::other)?;
        let path = root.join(format!("agent-{id}.json"));
        let meta = fs::symlink_metadata(&path)?;
        if !meta.is_file() || meta.is_symlink() {
            return Err(refused());
        }
        let store = recovery::catalog(self, project, id)?;
        if root.join(format!("agent-{id}.sealed")).try_exists()? {
            store.remove_handoff(id).map_err(io::Error::other)?;
        }
        store.remove_publication(id).map_err(io::Error::other)?;
        fs::remove_file(path)
    }
}

impl Proposal {
    /// The attempt's frozen deadline also covers accepting its preview.
    pub fn expired(&self) -> bool {
        Instant::now() >= self.verification.deadline
    }

    /// Keep completed check receipts and metering even on a late interruption.
    pub(crate) fn stop_if_needed(&mut self, cancelled: bool) {
        if cancelled || self.expired() {
            if self.attempt.stop == "end_turn" {
                self.attempt.stop = if cancelled { "cancelled" } else { "time_limit" }.into();
            }
            self.verdict = Verdict::NotVerified;
            self.depends_on_tests = false;
        }
    }

    pub(super) fn receipt(mut self, access: &CloudAccess, agent: &str) -> io::Result<Self> {
        self.id = access.receipt_for(
            agent,
            &self.project,
            &self.usage,
            self.verdict,
            &self.pack_events,
        )?;
        self.verification.receipt = self.id.clone();
        Ok(self)
    }

    pub(crate) fn project_path(&self) -> &Path {
        &self.project
    }

    /// One requirement per journal row, even when its two observations differ.
    pub fn verification_results(&self) -> Vec<CheckResult> {
        use ievolve_core::{CheckEvidence, CheckObservation};
        let observed = |r: &CheckResult| CheckObservation {
            verdict: r.verdict,
            started_ms: r.started_ms,
            duration_ms: r.duration_ms,
        };
        let proof = &self.verification;
        proof
            .required
            .iter()
            .filter_map(|check| {
                let first = self.results.iter().find(|r| r.check == *check);
                let second = match &self.changed_results {
                    Some(results) => results.iter().find(|r| r.check == *check),
                    None => first,
                };
                let start = first.or(second)?.started_ms;
                let missing = || CheckObservation {
                    verdict: Verdict::NotVerified,
                    started_ms: start,
                    duration_ms: 0,
                };
                let original = self
                    .changed_results
                    .is_some()
                    .then(|| first.map_or_else(missing, observed));
                let evidence = CheckEvidence {
                    baseline: proof.baseline.clone(),
                    snapshot: proof.snapshot.clone(),
                    inputs_sha256: proof.inputs_sha256.clone(),
                    original,
                    candidate: second.map_or_else(missing, observed),
                    files: self.tests.evidence(),
                };
                Some(verification::receipt(
                    check.clone(),
                    evidence,
                    second.map(|r| r.output.clone()).unwrap_or_default(),
                    first.map(|r| r.output.clone()),
                ))
            })
            .collect()
    }

    pub fn verdict(&self) -> Verdict {
        self.verdict
    }
    /// Host decisions only. The agent's transcript cannot create these entries.
    pub fn pack_events(&self) -> &[ievolve_core::PackEvent] {
        &self.pack_events
    }
    pub fn attempt(&self) -> &Attempt {
        &self.attempt
    }
    pub fn preview(&self) -> impl Iterator<Item = (&str, Option<&str>, &str)> {
        self.attempt.changes.iter().map(|(path, after)| {
            let before = self
                .original
                .iter()
                .find(|(p, _)| p == path)
                .map(|(_, text)| text.as_str());
            (path.as_str(), before, after.as_str())
        })
    }

    /// The checks fail with the original tests and pass only with the tests
    /// that the agent changed. Only the user can say whether that is right.
    pub fn depends_on_changed_tests(&self) -> bool {
        self.depends_on_tests
    }

    /// Call only on explicit acceptance of this exact, immutable preview.
    pub fn accept(self, access: &CloudAccess) -> io::Result<()> {
        self.accept_cancellable(access, || false)
    }

    pub fn accept_cancellable(
        self,
        access: &CloudAccess,
        cancelled: impl Fn() -> bool,
    ) -> io::Result<()> {
        if self.verdict != Verdict::Passed {
            return Err(refused());
        }
        self.publish(access, false, cancelled)
    }

    /// Call only after the user saw both results and the changed tests, and
    /// explicitly agreed to the new tests.
    pub fn accept_with_changed_tests(self, access: &CloudAccess) -> io::Result<()> {
        self.accept_changed_cancellable(access, || false)
    }

    pub fn accept_changed_cancellable(
        self,
        access: &CloudAccess,
        cancelled: impl Fn() -> bool,
    ) -> io::Result<()> {
        if !self.depends_on_tests {
            return Err(refused());
        }
        self.publish(access, true, cancelled)
    }

    fn publish(
        self,
        access: &CloudAccess,
        revised: bool,
        cancelled: impl Fn() -> bool,
    ) -> io::Result<()> {
        #[cfg(feature = "learning")]
        let _foreground = access.foreground(&self.project)?;
        let stopped = || cancelled() || self.expired();
        if self.attempt.changes.is_empty() || self.id != self.verification.receipt || stopped() {
            return Err(refused());
        }
        let state = access
            .consent
            .state_root(&self.project, false)
            .map_err(io::Error::other)?;
        let lock = changes::Files::open(&self.project, &state).map_err(io::Error::other)?;
        let proof = &self.verification;
        let fresh = || -> io::Result<bool> {
            Ok(snapshot(&self.project)? == self.original
                && access
                    .sandbox_tools(&self.project)
                    .map_err(io::Error::other)?
                    == proof.tools)
        };
        if stopped() || !fresh()? {
            return Err(refused());
        }
        if revised {
            let candidate = overlay(&self.original, &self.attempt.changes)?;
            let checks = Checks {
                required: &proof.required,
                tools: &proof.tools,
                deadline: proof.deadline,
            };
            if stopped() || changes::acceptance::tree(&candidate) != proof.snapshot {
                return Err(refused());
            }
            let results = access.run_checks(&self.project, &candidate, &checks, &cancelled)?;
            if ievolve_supervisor::verdict(checks.required, &results) != Verdict::Passed
                || stopped()
                || !fresh()?
            {
                return Err(refused());
            }
        }
        let root = Project::open(&self.project).map_err(io::Error::other)?;
        for (path, before, _) in self.preview() {
            let current = root.current(path).map_err(|_| refused())?;
            if current.as_deref() != before.map(str::as_bytes) {
                return Err(refused());
            }
        }
        let workspace = lock.workspace().map_err(io::Error::other)?;
        let replacements = self
            .preview()
            .map(|(name, before, after)| (name, before.map(str::as_bytes), after.as_bytes()))
            .collect::<Vec<_>>();
        let mut intent =
            ievolve_supervisor::PublicationIntent::new(&self.id, &replacements, revised)
                .map_err(io::Error::other)?;
        let store = recovery::catalog(access, &self.project, &self.id)?;
        if store
            .read_publication(&self.id)
            .map_err(io::Error::other)?
            .is_some()
        {
            return Err(refused());
        }
        let save = |plan: &ievolve_supervisor::PublicationIntent| -> io::Result<()> {
            store
                .write_publication(&self.id, &serde_json::to_vec(plan)?)
                .map_err(io::Error::other)
        };
        if stopped() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        save(&intent)?;
        let result = changes::publication::apply_files(
            &workspace,
            &replacements,
            |index| {
                if stopped() {
                    return Ok(false);
                }
                // An interrupted worker write must never count as a human edit.
                store
                    .hold_agent_files(&[changes::slashes(replacements[index].0)])
                    .map_err(io::Error::other)?;
                Ok(true)
            },
            |index| {
                intent.advance(index).map_err(io::Error::other)?;
                save(&intent)?;
                store
                    .forget_agent_files(&[changes::slashes(replacements[index].0)])
                    .map_err(io::Error::other)
            },
        );
        // The last atomic replacement is not the end of the check. A user
        // could have changed a different file while this batch was running.
        if result.is_ok_and(|count| count == replacements.len())
            && snapshot(&self.project)
                .is_ok_and(|files| changes::acceptance::tree(&files) == proof.snapshot)
            && access
                .sandbox_tools(&self.project)
                .is_ok_and(|tools| tools == proof.tools)
        {
            return Ok(());
        }
        let status = changes::publication::inspect(&self.project, &intent);
        Err(io::Error::other(format!(
            "Publication interrupted. Verification of the project is pending. Applied {:?}, pending {:?}, conflicts {:?}. Inspect with ievolve agent status {}.",
            status.applied, status.pending, status.conflicts, self.id
        )))
    }
}
