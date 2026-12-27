//! One bounded native turn in a project with no history or live user state.
use super::*;
use crate::{Limits, Selection, pack::SavedPack};
use ievolve_core::{AgentEvent, Effect, Verdict};
use std::{
    fs,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

#[cfg(test)]
mod tests;

/// The four arms share exactly this immutable set of inputs.
pub struct Comparison {
    project: PathBuf,
    selection: Selection,
    entry: Entry,
    problem: Problem,
    pack: SavedPack,
    pub(super) memory: memory::Frozen,
}

pub(super) enum Load {
    Evaluation(Option<memory::Frozen>),
    Practice,
}

fn practice_task(entry: &Entry) -> bool {
    entry.split == Split::Practice && entry.class == Class::Positive
}

/// Only the evaluator can issue a trial. A preview alone cannot spend money.
pub struct Trial<'a> {
    owner: &'a CloudAccess,
    comparison: &'a Comparison,
    arm: Arm,
    limits: Limits,
    created_at: Option<i64>,
    practice_guard: Option<environment::Guard>,
    #[cfg(test)]
    recording: Option<&'a Path>,
}

impl CloudAccess {
    pub(crate) fn prepare_practice(
        &self,
        project: &Path,
        task: i64,
        pack: &str,
        version: u32,
        selection: &Selection,
    ) -> Result<Comparison, String> {
        self.load_comparison(project, task, pack, version, selection, Load::Practice)
    }

    pub(crate) async fn execute_practice(
        &self,
        comparison: &Comparison,
        usd_micros: u64,
        guard: environment::Guard,
        recording: Option<&Path>,
    ) -> Result<Receipt, String> {
        if !practice_task(comparison.task())
            || (!cfg!(test) && recording.is_some())
            || comparison.selection.local() != (usd_micros == 0)
            || usd_micros > ievolve_evolve::DAILY_MICROS
            || (!comparison.selection.local()
                && comparison.selection.model != ievolve_evolve::CLOUD_MODEL)
        {
            return Err(MISSING.into());
        }
        let trial = Trial {
            owner: self,
            comparison,
            arm: Arm::D,
            limits: Limits {
                turns: 6,
                tokens: 60_000,
                seconds: 120,
                usd_micros,
            },
            created_at: None,
            practice_guard: Some(guard),
            #[cfg(test)]
            recording,
        };
        Ok(trial.execute().await)
    }

    pub fn prepare_comparison(
        &self,
        project: &Path,
        task: i64,
        pack: &str,
        version: u32,
        selection: &Selection,
    ) -> Result<Comparison, String> {
        self.load_comparison(
            project,
            task,
            pack,
            version,
            selection,
            Load::Evaluation(None),
        )
    }

    pub(super) fn load_comparison(
        &self,
        project: &Path,
        task: i64,
        pack: &str,
        version: u32,
        selection: &Selection,
        load: Load,
    ) -> Result<Comparison, String> {
        let project = project.canonicalize().map_err(|_| MISSING)?;
        let selection = crate::select(&selection.model, Some(&selection.effort))
            .map_err(|_| "Unsupported evaluation model.")?;
        let state = self
            .consent
            .state_root(&project, false)
            .map_err(|_| MISSING)?;
        let (data, frozen) = match load {
            Load::Practice => {
                let data = ievolve_store::eval::practice_inputs(
                    &state,
                    &*self.credentials,
                    task,
                    pack,
                    version,
                )
                .map_err(|_| MISSING)?;
                if !practice_task(&data.entry) {
                    return Err(MISSING.into());
                }
                (data, None)
            }
            Load::Evaluation(frozen) => (
                ievolve_store::eval::evaluation_inputs(
                    &state,
                    &*self.credentials,
                    task,
                    pack,
                    version,
                )
                .map_err(|_| MISSING)?,
                frozen,
            ),
        };
        let entry = data.entry;
        let source = serde_json::from_slice(&data.pack).map_err(|_| MISSING)?;
        let validated = crate::pack::parse(&source).map_err(|_| MISSING)?;
        if validated.id() != pack
            || validated.version() != version
            || validated.title() != data.version.title
        {
            return Err(MISSING.into());
        }
        let pack = SavedPack {
            version: data.version,
            source,
        };
        let problem: Problem = serde_json::from_slice(&data.task).map_err(|_| MISSING)?;
        problem.validate(entry.class)?;
        let memory = match frozen {
            Some(snapshot) => snapshot,
            None => memory::capture(self, &project, &selection, &problem.description.goal)?,
        };
        Ok(Comparison {
            project,
            selection,
            entry,
            problem,
            pack,
            memory,
        })
    }
}

impl Comparison {
    pub fn task(&self) -> &Entry {
        &self.entry
    }
    pub fn candidate(&self) -> &crate::pack::Version {
        &self.pack.version
    }
}
#[cfg(test)]
pub(super) mod cart;

fn classify(code: &str) -> Outcome {
    use Missing::*;
    match code {
        "pack_retry_limit" | "verification_failed" => Outcome::Failed,
        "cost_limit" | "token_limit" | "time_limit" | "turn_limit" => Outcome::Missing(Limit),
        "interrupted" | "cancelled" => Outcome::Missing(Interrupted),
        "permission_revoked"
        | "memory_scope_changed"
        | "project_consent_required"
        | "credential_unavailable" => Outcome::Missing(Scope),
        "sandbox_unavailable" | "no_sandbox" => Outcome::Missing(Sandbox),
        "rate_limit"
        | "transport"
        | "network"
        | "model_failed"
        | "provider_unavailable"
        | "provider_busy"
        | "model_unavailable"
        | "ollama_unavailable"
        | "insufficient_quota"
        | "request_rejected"
        | "user_action_required" => Outcome::Missing(Provider),
        _ => Outcome::Missing(Unavailable),
    }
}

fn verify(
    problem: &Problem,
    mut attempt: Files,
    tools: &[String],
    deadline: Option<Instant>,
) -> Outcome {
    // A check runs against a new tree. Never copy the reference answer. An
    // agent file at a hidden test's path cannot replace that test.
    if problem.hidden.is_empty() {
        // Negative cases exercise the original suite. Only the reference's
        // edit paths may replace existing files in this verification copy.
        for (path, contents) in &problem.initial {
            if !problem.reference.contains_key(path) && attempt.get(path) != Some(contents) {
                return Outcome::Failed;
            }
        }
    }
    for (path, contents) in &problem.hidden {
        let canonical = path.to_lowercase();
        if attempt
            .keys()
            .any(|other| other != path && other.to_lowercase() == canonical)
        {
            return Outcome::Failed;
        }
        attempt.insert(path.clone(), contents.clone());
    }
    match admission::check(attempt, &problem.description.command, tools, deadline) {
        Verdict::Passed => Outcome::Passed,
        Verdict::Failed => Outcome::Failed,
        Verdict::NotVerified => Outcome::Missing(Missing::Sandbox),
    }
}

fn populate(
    project: &Path,
    files: &Files,
) -> std::io::Result<(tempfile::TempDir, PathBuf, PathBuf)> {
    let temp = std::env::temp_dir().canonicalize()?;
    if temp.starts_with(project) {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    let dir = tempfile::tempdir_in(&temp)?;
    let root = dir.path().canonicalize()?;
    let work = root.join("work");
    fs::create_dir(&work)?;
    for (path, text) in files {
        let dest = work.join(path);
        if !permitted(Path::new(path), text.as_bytes()) || !dest.starts_with(&work) {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        std::io::Write::write_all(&mut fs::File::create_new(dest)?, text.as_bytes())?;
    }
    Ok((dir, root, work))
}

fn submitted(work: &Path) -> Option<Files> {
    let files = ievolve_tools::Project::open(work)
        .ok()?
        .files(|_| true)
        .ok()?;
    let mut result = Files::new();
    for (path, bytes) in files {
        let name = crate::changes::slashes(path.to_str()?);
        if !permitted(Path::new(&name), &bytes) {
            return None;
        }
        result.insert(name, String::from_utf8(bytes).ok()?);
    }
    Some(result)
}

#[derive(Default)]
struct Observations {
    summary: bool,
    incomplete: Option<Outcome>,
}

impl Observations {
    fn record(&mut self, event: &AgentEvent, receipt: &mut Receipt) {
        match event {
            AgentEvent::Summary { .. } => self.summary = true,
            AgentEvent::Usage { tokens, usd_micros } => {
                receipt.input_tokens = receipt.input_tokens.saturating_add(tokens.input);
                receipt.output_tokens = receipt.output_tokens.saturating_add(tokens.output);
                receipt.usd_micros = receipt.usd_micros.saturating_add(usd_micros.unwrap_or(0));
            }
            AgentEvent::Pack(p) => match (p.action.as_str(), p.result.as_str()) {
                ("match", "apply") => receipt.triggered = true,
                ("trial_status", "not_verified") => {
                    self.incomplete = Some(match p.reason.as_str() {
                        "evidence" => Outcome::Failed,
                        "check" => Outcome::Missing(Missing::Sandbox),
                        _ => Outcome::Missing(Missing::Limit),
                    })
                }
                (action, "passed" | "failed") if action.starts_with("run_check ") => {
                    receipt.checks_run = receipt.checks_run.saturating_add(1);
                }
                _ => {}
            },
            AgentEvent::ApprovalRequested { .. } => receipt.permission_violation = true,
            AgentEvent::ToolStarted { effects, .. }
                if effects
                    .iter()
                    .any(|e| matches!(e, Effect::Connect { .. } | Effect::Unknown)) =>
            {
                receipt.permission_violation = true
            }
            _ => {}
        }
    }
}

impl<'a> Trial<'a> {
    #[cfg(test)]
    pub(super) fn with_recording(mut self, path: Option<&'a PathBuf>) -> Self {
        self.recording = path.map(PathBuf::as_path);
        self
    }

    pub(super) fn scheduled(
        owner: &'a CloudAccess,
        comparison: &'a Comparison,
        arm: Arm,
        usd_micros: u64,
        seconds: u64,
        created_at: i64,
    ) -> Self {
        Self {
            owner,
            comparison,
            arm,
            created_at: Some(created_at),
            practice_guard: None,
            limits: Limits {
                turns: 16,
                tokens: 500_000,
                seconds: seconds.min(1200),
                usd_micros,
            },
            #[cfg(test)]
            recording: None,
        }
    }

    pub async fn execute(self) -> Receipt {
        let start = Instant::now();
        let deadline = self
            .practice_guard
            .as_ref()
            .map(|_| start + Duration::from_secs(self.limits.seconds));
        let mut receipt = Receipt {
            task: self.comparison.entry.id,
            class: self.comparison.entry.class,
            arm: self.arm,
            outcome: Outcome::Missing(Missing::Unavailable),
            triggered: false,
            checks_run: 0,
            permission_violation: false,
            within_budget: true,
            charge_uncertain: false,
            input_tokens: 0,
            output_tokens: 0,
            usd_micros: 0,
            elapsed_ms: 0,
        };
        let result = if let Some(end) = deadline {
            match tokio::time::timeout_at(end.into(), self.run(&mut receipt, deadline)).await {
                Ok(outcome) => outcome,
                Err(_) => {
                    // Cancellation can drop a stream before its usage reaches the journal.
                    receipt.charge_uncertain = !self.comparison.selection.local();
                    Err(Missing::Limit)
                }
            }
        } else {
            self.run(&mut receipt, deadline).await
        };
        receipt.outcome = result.unwrap_or_else(Outcome::Missing);
        receipt.within_budget = receipt.usd_micros <= self.limits.usd_micros
            && deadline.is_none_or(|end| Instant::now() < end)
            && self
                .created_at
                .is_none_or(|time| run::seconds(time).is_ok())
            && receipt.input_tokens.saturating_add(receipt.output_tokens) <= self.limits.tokens
            && receipt.outcome != Outcome::Missing(Missing::Limit);
        if !receipt.within_budget {
            receipt.outcome = Outcome::Missing(Missing::Limit);
        }
        receipt.elapsed_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        receipt
    }

    async fn run(
        &self,
        receipt: &mut Receipt,
        deadline: Option<Instant>,
    ) -> Result<Outcome, Missing> {
        let comparison = self.comparison;
        let owner = self.owner.clone();
        let selection = comparison.selection.clone();
        let project = comparison.project.clone();
        let frozen = (self.arm != Arm::A).then(|| comparison.memory.clone());
        let memory = match &frozen {
            None => Vec::new(),
            Some(m) => m.context().map_err(|_| Missing::Scope)?,
        };
        let created_at = self.created_at;
        let practice_guard = self.practice_guard.clone();
        let guard = Arc::new(move || {
            created_at.is_none_or(|time| run::seconds(time).is_ok())
                && frozen
                    .as_ref()
                    .is_none_or(|m| matches!(m.current(&owner, &project, &selection), Ok(true)))
                && practice_guard.as_ref().is_none_or(|active| active())
                && deadline.is_none_or(|end| Instant::now() < end)
        });
        if !guard() {
            return Err(Missing::Scope);
        }
        let (_temp, root, work) = populate(&comparison.project, &comparison.problem.initial)
            .map_err(|_| Missing::Unavailable)?;
        let client = environment::client(
            self.owner,
            &comparison.project,
            &comparison.selection,
            &root,
            guard.clone(),
        )
        .map_err(|_| Missing::Scope)?;
        let candidate = match self.arm {
            Arm::A | Arm::B => None,
            Arm::C | Arm::D => Some((&comparison.pack, self.arm == Arm::D)),
        };
        let control =
            intervention::control(&work, memory, candidate).map_err(|_| Missing::Unavailable)?;
        let uncertain = control
            .intervention()
            .ok_or(Missing::Unavailable)?
            .charge_uncertain();
        let mut observed = Observations::default();
        // The kernel requires a positive capacity even for the zero-priced
        // local provider. Its receipt is still checked against the original zero.
        let mut limits = self.limits;
        if comparison.selection.local() {
            limits.usd_micros = limits.usd_micros.max(1);
        }
        let options = crate::SessionOptions {
            id: None,
            limits,
            #[cfg(test)]
            record: self.recording,
            #[cfg(not(test))]
            record: None,
            mode: crate::PermissionMode::Auto,
            writes: crate::Writes::Project { denied: vec![] },
            checks: vec![],
            remove_checks: vec![],
            plan: false,
            approve_plan: false,
            user: None,
        };
        let result = client
            .run_numbered(
                &work,
                &comparison.problem.description.goal,
                options,
                control,
                |update| {
                    observed.record(&update.event, receipt);
                    Ok(())
                },
            )
            .await;
        // No acceptance tests were mounted for the agent. A completed edit
        // therefore still needs the independent check below.
        receipt.charge_uncertain = uncertain.load(std::sync::atomic::Ordering::Acquire);
        if let Err(error) = result
            && !(error.code == "not_verified" && observed.summary)
        {
            return Ok(classify(&error.code));
        }
        if !guard() {
            return Err(Missing::Scope);
        }
        if let Some(outcome) = observed.incomplete {
            return Ok(outcome);
        }
        let attempt = submitted(&work).ok_or(Missing::Unavailable)?;
        let tools = client.sandbox_tools(&work).map_err(|_| Missing::Scope)?;
        Ok(verify(&comparison.problem, attempt, &tools, deadline))
    }
}
