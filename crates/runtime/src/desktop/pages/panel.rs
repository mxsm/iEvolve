//! A read-only projection of one authenticated journal prefix.
use super::{SessionPages, count};
use crate::desktop::{
    CheckOutcome, CommandRun, CommandState, Criterion, CriterionState, SessionChecks,
};
use ievolve_core::{AgentEvent, CheckResult, RunError, Verdict};
use ievolve_store::redact::redact;
use ievolve_supervisor::CommandStatus;

pub(in crate::desktop) struct Panel {
    pub caption: Option<String>,
    pub checks: SessionChecks,
    pub criteria: Vec<Criterion>,
    pub verdict: Option<CheckOutcome>,
    pub publication: Option<crate::desktop::PublicationDetails>,
    pub commands: Vec<CommandRun>,
    pub plan: Vec<String>,
}

fn outcome(verdict: Verdict) -> CheckOutcome {
    match verdict {
        Verdict::Passed => CheckOutcome::Passed,
        Verdict::Failed => CheckOutcome::Failed,
        Verdict::NotVerified => CheckOutcome::NotVerified,
    }
}

// A Summary supersedes the per-check updates for its attempt. The task
// verdict can include other evidence, including a failed pack check.
fn attempt(events: &[(u64, AgentEvent)]) -> (Vec<&CheckResult>, Option<CheckOutcome>) {
    let mut results = vec![];
    for (_, event) in events.iter().rev() {
        match event {
            AgentEvent::Acceptance(_) | AgentEvent::Rewound { .. } | AgentEvent::Session { .. } => {
                break;
            }
            AgentEvent::Summary {
                checks, verdict, ..
            } => {
                if results.is_empty() {
                    return (checks.iter().rev().collect(), Some(outcome(*verdict)));
                }
                break;
            }
            AgentEvent::Checked(receipt) => results.push(receipt),
            _ => {}
        }
    }
    (results, None)
}

impl SessionPages {
    pub(in crate::desktop) fn panel(&self, running: bool) -> Result<Panel, RunError> {
        self.read(|key| {
            let t = &self.transcript;
            let (results, mut verdict) = attempt(&t.events);
            let paths = |names: &[String]| names.iter().map(|p| redact(p, key)).collect::<Vec<_>>();
            let mut publication = t
                .events
                .iter()
                .rev()
                .take_while(|(_, event)| {
                    !matches!(
                        event,
                        AgentEvent::Session { .. }
                            | AgentEvent::Acceptance(_)
                            | AgentEvent::Checkpoint { .. }
                            | AgentEvent::Rewound { .. }
                    )
                })
                .find_map(|(_, event)| match event {
                    AgentEvent::Publication(p) => Some(crate::desktop::PublicationDetails {
                        applied: paths(&p.applied),
                        pending: paths(&p.pending),
                        conflicts: paths(&p.conflicts),
                        revised: p.revised,
                    }),
                    _ => None,
                });
            if !running {
                // The process may have stopped after the replacement and before
                // the next journal event. Only consult authenticated host state.
                let observed = if let Some(intent) = &t.pending_publication {
                    Some(crate::changes::publication::inspect(&self.project, intent))
                } else if let Some(id) = &t.receipt
                    && publication.as_ref().is_some_and(|p| !p.pending.is_empty())
                {
                    ievolve_store::Store::observed_publication(
                        &self.root,
                        &*self.vault,
                        &self.id,
                        id,
                    )
                    .map_err(|_| super::error("session_failed"))?
                    .map(|bytes| crate::changes::publication::decode(&self.project, id, &bytes))
                    .transpose()?
                } else {
                    None
                };
                if let Some(status) = observed {
                    // A candidate check predates publication. In the absence
                    // of a final acknowledgement it cannot certify the project.
                    if !matches!(verdict, Some(CheckOutcome::Failed)) {
                        verdict = Some(CheckOutcome::NotVerified);
                    }
                    publication = Some(crate::desktop::PublicationDetails {
                        applied: paths(&status.applied),
                        pending: paths(&status.pending),
                        conflicts: paths(&status.conflicts),
                        revised: status.revised,
                    });
                }
            }
            if t.failure.as_deref() == Some("publish_conflict")
                && publication
                    .as_ref()
                    .is_some_and(|p| !p.applied.is_empty() || !p.conflicts.is_empty())
                && !matches!(verdict, Some(CheckOutcome::Failed))
            {
                verdict = Some(CheckOutcome::NotVerified);
            }
            let checking = t
                .commands
                .last()
                .filter(|c| running && c.verification && c.status == CommandStatus::Running);
            let mut checks = SessionChecks {
                passed: 0,
                running: 0,
                total: count(t.checks.len())?,
            };
            let criteria = t
                .checks
                .iter()
                .map(|check| {
                    let state = if checking.is_some_and(|c| c.text == check.command) {
                        checks.running += 1;
                        CriterionState::Now
                    } else {
                        match results
                            .iter()
                            .find(|r| r.check == *check)
                            .map(|r| r.verdict)
                        {
                            Some(Verdict::Passed) => {
                                checks.passed += 1;
                                CriterionState::Ok
                            }
                            Some(Verdict::Failed) => CriterionState::Bad,
                            _ => CriterionState::Idle,
                        }
                    };
                    let verification = results
                        .iter()
                        .find(|r| r.check == *check && !matches!(state, CriterionState::Now))
                        .and_then(|r| r.evidence.as_deref())
                        .map(|proof| {
                            let files = proof.files.as_deref().cloned().unwrap_or_default();
                            crate::desktop::VerificationDetails {
                                baseline: proof.baseline.clone(),
                                snapshot: proof.snapshot.clone(),
                                inputs_sha256: proof.inputs_sha256.clone(),
                                original: proof.original.as_ref().map(|r| outcome(r.verdict)),
                                candidate: outcome(proof.candidate.verdict),
                                changed: paths(&files.changed),
                                added: paths(&files.added),
                                helpers: paths(&files.helpers),
                                review: paths(&files.review),
                                omitted: u32::try_from(files.omitted).unwrap_or(u32::MAX),
                            }
                        });
                    Criterion {
                        verification,
                        name: redact(&check.requirement, key),
                        from: if t.project_checks.contains(&check.requirement) {
                            crate::verification::CONFIG.into()
                        } else if t
                            .scope
                            .as_ref()
                            .is_some_and(|s| s.hook_checks.contains(check))
                        {
                            "hooks.json".into()
                        } else {
                            "session".into()
                        },
                        how: Some(redact(&check.command, key)),
                        state,
                    }
                })
                .collect();
            let commands = t
                .commands
                .iter()
                .map(|entry| CommandRun {
                    cmd: redact(&entry.text, key),
                    state: match entry.status {
                        CommandStatus::Running if running => CommandState::Now,
                        CommandStatus::Running | CommandStatus::Uncertain => CommandState::Idle,
                        CommandStatus::Failed => CommandState::Bad,
                        CommandStatus::Succeeded => CommandState::Ok,
                    },
                    result: entry.exit.map(|n| n.to_string()).unwrap_or_default(),
                })
                .collect();
            let plan = t.plan.iter().map(|step| redact(step, key)).collect();
            // Only the first nonblank line of public display input can label a session.
            // Mask the complete input before truncating a possibly split credential.
            let caption = t.inputs.first().and_then(|(_, input)| {
                let text = redact(&input.text, key);
                let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
                Some(line.chars().take(96).collect())
            });
            Ok(Panel {
                caption,
                checks,
                criteria,
                verdict,
                publication,
                commands,
                plan,
            })
        })
    }
}

impl SessionPages {
    pub(in crate::desktop) fn receipts(
        &self,
        criteria: Vec<Criterion>,
    ) -> Result<Vec<crate::desktop::CheckEvidence>, RunError> {
        use crate::desktop::{CheckEvidence, Receipt, monitor::finished};
        self.read(|key| {
            let (results, _) = attempt(&self.transcript.events);
            let mut budget = 64 * 1024;
            Ok(self
                .transcript
                .checks
                .iter()
                .zip(criteria)
                .map(|(check, criterion)| {
                    let receipt = results
                        .iter()
                        .find(|r| {
                            r.check == *check && !matches!(criterion.state, CriterionState::Now)
                        })
                        .map(|r| {
                            let masked = redact(&r.output, key);
                            let limit = masked.floor_char_boundary(budget.min(4096));
                            budget -= limit;
                            Receipt {
                                output: masked[..limit].into(),
                                truncated: limit < masked.len(),
                                duration_ms: r.duration_ms.to_string(),
                                finished: finished(r),
                            }
                        });
                    CheckEvidence { criterion, receipt }
                })
                .collect())
        })
    }
}
