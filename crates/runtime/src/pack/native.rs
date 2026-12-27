//! Task-local approval snapshot and trigger decisions.
use super::{
    catalog,
    inputs::{self, Inputs},
    judge,
};
use crate::{CloudAccess, Selection, capture::Capture, changes::Changes, meter::Meter};
use ievolve_core::{AgentEvent, Effect, RunError, ToolCall};
use ievolve_policy::pack::trigger::State as Approval;
use ievolve_policy::{
    Moment,
    pack::{Budget, Pack, trigger::*},
};
use ievolve_supervisor::{PackPin, Session};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

type Result<T> = std::result::Result<T, RunError>;
fn invalid<T>(_: T) -> RunError {
    RunError {
        code: "pack_unavailable".into(),
    }
}

pub(crate) struct Pinned {
    pub pin: PackPin,
    pub pack: Pack,
    pub benefit: String,
}

pub(crate) fn pin(
    access: &CloudAccess,
    project: &Path,
    session: &mut Session,
) -> Result<Vec<Pinned>> {
    let store = access.project_store(project)?;
    let mut selected = Vec::new();
    let mut disabled = Vec::new();
    if let Some(pins) = session.pack_pins() {
        for pin in pins {
            match store
                .pinned_pack(&pin.id, pin.version, &pin.content_sha)
                .map_err(invalid)?
            {
                Some(version) => selected.push(version),
                None => disabled.push(pin.clone()),
            }
        }
    } else {
        selected = store.active_packs().map_err(invalid)?;
    }
    let mut bundles = Vec::new();
    for version in selected {
        let source = catalog::read(&store, &version).map_err(invalid)?;
        let pack = super::parse(&source).map_err(invalid)?;
        let pin = PackPin {
            id: version.id,
            version: version.version,
            content_sha: version.content_sha,
        };
        bundles.push(Pinned {
            pin,
            pack,
            benefit: version.effect_claim,
        });
    }
    drop(store);
    bundles.sort_by(|a, b| (a.pack.priority(), a.pack.id()).cmp(&(b.pack.priority(), b.pack.id())));
    if session.pack_pins().is_none() {
        session.pin_packs(bundles.iter().map(|p| p.pin.clone()).collect())?;
    }
    for p in disabled {
        session.pack_note(&format!(
            "{} v{} skipped on resume: disabled or approval withdrawn. Benefit unproven.",
            p.id, p.version
        ))?;
    }
    Ok(bundles)
}

#[derive(Default)]
struct State {
    started: BTreeSet<String>,
    written: BTreeSet<String>,
}

pub(crate) struct Native {
    pins: Vec<Pinned>,
    project: PathBuf,
    changes: Arc<Changes>,
    access: CloudAccess,
    selection: Selection,
    meter: Arc<Mutex<Meter>>,
    state: Mutex<State>,
}

impl Native {
    pub(crate) fn new(
        pins: Vec<Pinned>,
        project: &Path,
        changes: Arc<Changes>,
        access: &CloudAccess,
        selection: &Selection,
        meter: Arc<Mutex<Meter>>,
    ) -> Option<Arc<Self>> {
        (!pins.is_empty()).then(|| {
            Arc::new(Self {
                pins,
                project: project.to_owned(),
                changes,
                access: access.clone(),
                selection: selection.clone(),
                meter,
                state: Mutex::default(),
            })
        })
    }

    fn note(&self, text: &str) -> Result<()> {
        self.changes
            .gate
            .commands
            .log
            .session
            .lock()
            .map_err(invalid)?
            .pack_note(text)
    }

    fn answer(
        &self,
        question: &str,
        files: &[FileDiff<'_>],
        model: &str,
    ) -> Result<(Answer, bool)> {
        let key = judge::cache_key(question, files, model);
        let read = || -> Result<Option<Answer>> {
            Ok(self
                .access
                .project_store(&self.project)?
                .pack_answer(&key)
                .map_err(invalid)?
                .map(|text| match text.as_str() {
                    "yes" => Answer::Yes,
                    "no" => Answer::No,
                    _ => Answer::Uncertain,
                }))
        };
        if let Some(answer) = read()? {
            return Ok((answer, true));
        }
        let request = judge::request(&self.selection, question, files).map_err(invalid)?;
        let log = &self.changes.gate.commands.log;
        let example = log.example.clone();
        let local = self
            .selection
            .local()
            .then(|| log.vault.get(crate::access::NAME))
            .transpose()
            .map_err(invalid)?;
        let provider = self.access.metered_transport(
            &self.project,
            local,
            self.meter.clone(),
            move |safe| {
                example
                    .as_ref()
                    .map_or(Ok(()), |capture: &Capture| capture.sent(safe))
            },
            || Ok(()),
        )?;
        let deadline = self.changes.deadline;
        let result = tokio::runtime::Handle::current().block_on(async {
            tokio::time::timeout_at(
                deadline.into(),
                judge::classify(&provider, &request, log.example.as_ref()),
            )
            .await
        });
        let Ok(Ok(answer)) = result else {
            // No reply is not a reusable classification.
            return Ok((Answer::Uncertain, false));
        };
        let value = match answer {
            Answer::Yes => "yes",
            Answer::No => "no",
            Answer::Uncertain => "uncertain",
        };
        self.access
            .project_store(&self.project)?
            .cache_pack_answer(&key, value)
            .map_err(invalid)?;
        Ok((read()?.ok_or_else(|| invalid(()))?, false))
    }

    // Always called on a blocking worker. The controller can service a prompt
    // without holding the project store, session or task budget lock.
    fn evaluate(&self, at: Moment, inputs: Inputs, failure: Option<&str>) -> Result<()> {
        let mut state = self.state.lock().map_err(invalid)?;
        for entry in &self.pins {
            let pack = &entry.pack;
            if at == Moment::BeforeFirstWrite && state.written.contains(pack.id()) {
                continue;
            }
            let mut trials = Trials::default();
            let mut answer = None;
            let files = inputs
                .iter()
                .map(|(path, diff)| FileDiff { path, diff })
                .collect();
            trials
                .evaluate_with_failure(
                    &[(pack, Approval::Approved)],
                    Change {
                        files,
                        model: Some(&self.selection.model),
                    },
                    Budget::default(),
                    failure,
                    |question, files, model| {
                        let result = self.answer(question, files, model);
                        let value = result
                            .as_ref()
                            .map(|(a, _)| *a)
                            .unwrap_or(Answer::Uncertain);
                        answer = Some(result);
                        value
                    },
                )
                .map_err(invalid)?;
            let cached = answer.transpose()?.is_some_and(|(_, hit)| hit);
            let record = trials.records().first().ok_or_else(|| invalid(()))?;
            let apply = match record.outcome {
                Outcome::Apply => true,
                Outcome::Skip => false,
                Outcome::Ask => {
                    let prompt = format!(
                        "Apply pack {} v{}? Benefit {}. {}",
                        pack.id(),
                        pack.version(),
                        entry.benefit,
                        pack.question().unwrap_or_default()
                    );
                    self.changes
                        .gate
                        .channel
                        .request(AgentEvent::Question {
                            question: prompt,
                            options: vec!["yes".into(), "no".into()],
                        })?
                        .as_deref()
                        != Some("no")
                }
            };
            let first = apply && state.started.insert(pack.id().to_owned());
            if apply && at == Moment::BeforeFirstWrite {
                state.written.insert(pack.id().to_owned());
            }
            self.note(&serde_json::json!({"id":pack.id(),"version":pack.version(),"effect_claim":entry.benefit,
                "at":at.as_str(),"reason":record.reason,"apply":apply,"first_match":first,"cached":cached,"diff_hash":record.diff_hash}).to_string())?;
        }
        Ok(())
    }

    pub(crate) fn start(&self, goal: &str) -> Result<()> {
        self.evaluate(Moment::RunStart, inputs::start(&self.project, goal)?, None)
    }

    pub(crate) fn boundary(&self, at: Moment) -> Result<()> {
        let (_, paths) = self.changes.changed()?;
        self.evaluate(at, inputs::finish(&self.project, &paths)?, None)
    }

    pub(crate) fn failed(&self, command: &str) -> Result<()> {
        let (mut files, command) = inputs::failure(command);
        let (_, paths) = self.changes.changed()?;
        files.extend(inputs::finish(&self.project, &paths)?);
        self.evaluate(Moment::OnFailure, files, command.as_deref())
    }

    pub(crate) fn tool(&self, at: Moment, call: &ToolCall, effects: &[Effect]) -> Result<()> {
        let mut files = inputs::tool(call, effects);
        if at == Moment::OnFailure {
            if matches!(call.name.as_str(), "shell" | "run_check")
                && let Ok(args) = serde_json::from_str::<serde_json::Value>(call.arguments.get())
                && let Some(command) = args["command"].as_str()
            {
                return self.failed(command);
            }
            let (_, paths) = self.changes.changed()?;
            files.extend(inputs::finish(&self.project, &paths)?);
        }
        self.evaluate(at, files, None)
    }
}
