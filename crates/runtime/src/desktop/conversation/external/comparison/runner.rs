use super::*;

pub(super) trait Runner:
    FnMut(ExecutorId, &CloudAccess, &Path, Task<'_>, &mut Owner) -> io::Result<Proposal>
    + Send
    + 'static
{
}
impl<F> Runner for F where
    F: FnMut(ExecutorId, &CloudAccess, &Path, Task<'_>, &mut Owner) -> io::Result<Proposal>
        + Send
        + 'static
{
}

struct Batch {
    project: String,
    path: PathBuf,
    id: String,
    goal: String,
    checks: Vec<Check>,
    base: ComparisonBase,
    control: Control,
}

impl Desktop {
    pub(super) fn launch_comparison(
        &self,
        plan: Plan,
        mut runner: impl FnMut(
            ExecutorId,
            &CloudAccess,
            &Path,
            Task<'_>,
            &mut Owner,
        ) -> io::Result<Proposal>
        + Send
        + 'static,
    ) -> Result<ActionResult> {
        let Plan {
            project,
            path,
            goal,
            checks,
            criteria,
            workers,
            base,
        } = plan;
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).map_err(|_| refused("runtime_unavailable"))?;
        let id = format!("{project}-comparison-{}", hex::encode(nonce));
        let control = Control::default();
        let mut entries = self.tasks.comparisons.lock()?;
        if entries.contains_key(&project) {
            return Ok(ActionResult::Stale);
        }
        let view = ComparisonRun {
            id: id.clone(),
            goal: goal.clone(),
            phase: ComparisonPhase::Running,
            executors: workers.iter().map(|w| w.who).collect(),
            criteria,
            results: vec![],
            prompt: None,
            selected: None,
        };
        entries.insert(
            project.clone(),
            Entry {
                publication: Arc::default(),
                control: control.clone(),
                prompt: id.clone(),
                view,
                choices: vec![],
            },
        );
        let desktop = self.clone();
        let batch = Batch {
            project: project.clone(),
            path,
            id,
            goal,
            checks,
            base,
            control,
        };
        let spawned = std::thread::Builder::new()
            .name("desktop-comparison".into())
            .spawn(move || {
                let outcome = batch.run(&desktop, workers, &mut runner);
                let ready = matches!(&outcome, Ok(ComparisonPhase::Ready));
                let _ = desktop
                    .tasks
                    .comparisons
                    .update(&batch.project, &batch.id, |entry| {
                        entry.prompt = batch.id.clone();
                        entry.view.phase = if batch.control.cancelled() {
                            ComparisonPhase::Stopped
                        } else {
                            outcome.unwrap_or(ComparisonPhase::Insufficient)
                        };
                        if entry.view.phase != ComparisonPhase::Ready {
                            entry.choices.clear();
                        }
                    });
                desktop.outcome(&batch.id, ready, &batch.control);
            });
        if spawned.is_err() {
            entries.remove(&project);
            return Err(refused("runtime_unavailable"));
        }
        Ok(ActionResult::Done { session: None })
    }
}

impl Batch {
    fn current(&self, client: &CloudAccess) -> bool {
        client
            .recent_project(&self.project)
            .is_ok_and(|p| p == self.path)
            && self.base.current(client, &self.path)
    }

    fn run(
        &self,
        desktop: &Desktop,
        workers: Vec<Worker>,
        runner: &mut impl Runner,
    ) -> Result<ComparisonPhase> {
        let client = &desktop.access;
        let dialog =
            desktop
                .tasks
                .prompts
                .dialog(&self.id, "Comparison", self.control.clone(), false);
        let costs=workers.iter().map(|w|match w.who{
            ExecutorId::Codex=>json!({"executor":"Codex","model":"gpt-5.4-mini","max_requests":4,"cost":"Paid OpenAI requests. Total price unknown."}),
            _=>json!({"executor":w.who,"model":crate::LOCAL_MODEL,"cost":"Local inference"})
        }).collect::<Vec<_>>();
        let disclosure = json!({
            "action":"Compare workers in separate disposable copies. Review each launch. Applying one result needs a separate approval.",
            "goal":self.goal,"seconds_per_worker":180,"workers":costs,"checks":self.checks,
        });
        if !confirm(&dialog, &credential(client)?, disclosure) {
            return Ok(ComparisonPhase::Stopped);
        }
        let mut complete = true;
        for worker in workers {
            if self.control.cancelled() {
                return Ok(ComparisonPhase::Stopped);
            }
            if !self.current(client) {
                return Ok(ComparisonPhase::Conflict);
            }
            desktop.tasks.space(client, &self.path)?;
            let who = worker.who;
            let (session, proposal) = self.run_one(desktop, worker, runner)?;
            if self.control.cancelled() {
                return Ok(ComparisonPhase::Stopped);
            }
            if !self.base.matches(&proposal, &self.checks) {
                complete = false;
            }
            if !self.current(client) {
                return Ok(ComparisonPhase::Conflict);
            }
            let review = serde_json::to_string(&publication(&proposal))
                .map_err(|_| refused("invalid_preview"))?;
            if review.len() > 1024 * 1024 || redact(&review, &credential(client)?) != review {
                return Err(refused("invalid_preview"));
            }
            let result = describe(who, session, &proposal);
            desktop
                .tasks
                .comparisons
                .update(&self.project, &self.id, |entry| {
                    if result.eligible {
                        entry.choices.push((who, proposal));
                    }
                    entry.view.results.push(result);
                })?;
        }
        Ok(if complete {
            ComparisonPhase::Ready
        } else {
            ComparisonPhase::Insufficient
        })
    }

    fn run_one(
        &self,
        desktop: &Desktop,
        worker: Worker,
        runner: &mut impl Runner,
    ) -> Result<(String, Proposal)> {
        let client = &desktop.access;
        let root = client
            .consent
            .state_root(&self.path, true)
            .map_err(|_| refused("session_failed"))?;
        let mut journal = Session::open(&root, &*client.credentials, None).map_err(reason)?;
        let _lease = client.control_for(&root, journal.id()).map_err(reason)?;
        let id = format!("{}-{}", self.project, journal.id());
        journal
            .desktop_agent(worker.who.key(), None)
            .map_err(reason)?;
        journal.display_input(self.goal.clone()).map_err(reason)?;
        journal
            .configure_checks(&self.checks, &[], &[])
            .map_err(reason)?;
        if journal.checks() != self.checks {
            return Err(refused("invalid_preview"));
        }
        journal
            .record_event(&AgentEvent::Acceptance(self.checks.clone()))
            .map_err(reason)?;
        let mut owner = Owner {
            journal,
            progress: Default::default(),
            feed: Feed::new(credential(client)?),
            context: worker.context,
            agent: worker.who,
            control: self.control.clone(),
            dialog: desktop.tasks.prompts.dialog(
                &id,
                worker.who.key(),
                self.control.clone(),
                false,
            ),
        };
        desktop
            .tasks
            .comparisons
            .update(&self.project, &self.id, |entry| entry.prompt = id.clone())?;
        desktop
            .tasks
            .live
            .lock()
            .map_err(|_| refused("session_failed"))?
            .insert(
                id.clone(),
                Live {
                    exclusive: true,
                    client: client.clone(),
                    control: self.control.clone(),
                },
            );
        let _running = Running {
            finished: false,
            id: id.clone(),
            tasks: desktop.tasks.clone(),
        };
        let task = Task {
            installation: &worker.installation,
            goal: &self.goal,
            limit: Duration::from_secs(180),
            checks: self.checks.clone(),
        };
        let mut result = runner(worker.who, client, &self.path, task, &mut owner);
        if let Ok(proposal) = &mut result {
            proposal.stop_if_needed(self.control.cancelled());
        }
        match result {
            Ok(proposal)
                if (proposal.results.len() == self.checks.len()
                    || self.control.cancelled()
                    || proposal.expired())
                    && proposal
                        .results
                        .iter()
                        .map(|r| &r.check)
                        .eq(self.checks.iter().take(proposal.results.len())) =>
            {
                if proposal.verdict() == Verdict::Passed {
                    owner
                        .journal
                        .desktop_agent(worker.who.key(), Some(proposal.id.clone()))
                        .map_err(reason)?;
                }
                owner
                    .record_result(&proposal)
                    .map_err(|_| refused("session_failed"))?;
                Ok((id, proposal))
            }
            _ => {
                owner
                    .journal
                    .desktop_failure("worker_unavailable")
                    .map_err(reason)?;
                Err(refused("worker_unavailable"))
            }
        }
    }
}

fn describe(who: ExecutorId, session: String, proposal: &Proposal) -> ComparisonResult {
    let changes = proposal
        .preview()
        .map(|(path, before, after)| ComparisonChange {
            path: path.into(),
            before: before.map(str::to_owned),
            after: after.into(),
        })
        .collect::<Vec<_>>();
    ComparisonResult {
        who,
        session,
        passed: proposal
            .verification_results()
            .iter()
            .filter(|r| r.verdict == Verdict::Passed)
            .count() as u32,
        verdict: match proposal.verdict() {
            Verdict::Passed => CheckOutcome::Passed,
            Verdict::Failed => CheckOutcome::Failed,
            Verdict::NotVerified => CheckOutcome::NotVerified,
        },
        eligible: proposal.verdict() == Verdict::Passed && !changes.is_empty(),
        changes,
        requests: proposal.usage.requests,
        tokens: proposal.usage.total_tokens.map(|v| v.to_string()),
    }
}
