use crate::{
    CloudAccess,
    capture::{Capture, RecordingProvider, RunLog},
    meter::Meter,
};
use ievolve_core::{AgentEvent, ModelError, ModelProvider, ModelRequest, NewInput, RunError};
use ievolve_model::openai::{DEFAULT_EFFORT, DEFAULT_MODEL, PriceTable};
use ievolve_supervisor::Session;
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

pub use ievolve_kernel::Limits;
pub const DEFAULT_LIMITS: Limits = Limits {
    turns: 16,
    usd_micros: 3_000_000,
};

fn error(code: &str) -> RunError {
    RunError { code: code.into() }
}

impl CloudAccess {
    /// Read an authenticated snapshot without taking ownership or contacting the provider.
    pub fn watch(&self, project: &Path, id: &str) -> Result<Vec<Vec<u8>>, RunError> {
        let root = self
            .consent
            .state_root(project, false)
            .map_err(|_| error("session_missing"))?;
        Session::observe(&root, &*self.credentials, id)
    }

    pub async fn run_session(
        &self,
        project: &Path,
        id: Option<&str>,
        goal: &str,
        limits: Limits,
        record: Option<&Path>,
        mut emit: impl FnMut(AgentEvent) -> Result<(), RunError> + Send,
    ) -> Result<(), RunError> {
        let project = project
            .canonicalize()
            .map_err(|_| error("invalid_project"))?;
        if !self.check_consent(&project) {
            return Err(error("project_consent_required"));
        }
        let root = self
            .consent
            .state_root(&project, id.is_none())
            .map_err(|_| error("session_missing"))?;
        let vault = self.credentials.clone();
        let id = id.map(str::to_owned);
        let session =
            tokio::task::spawn_blocking(move || Session::open(&root, &*vault, id.as_deref()))
                .await
                .map_err(|_| error("session_failed"))??;
        let history = session.history()?;
        emit(AgentEvent::Session {
            id: session.id().into(),
        })?;
        let meter = Arc::new(Mutex::new(Meter::new(limits.usd_micros)));
        let reserve = Arc::clone(&meter);
        let settle = Arc::clone(&meter);
        let prices = PriceTable::default();
        let capture = record.map(|_| Capture::default());
        let log = RunLog {
            session: Arc::new(Mutex::new(session)),
            vault: self.credentials.clone(),
            example: capture.clone(),
        };
        let requests = log.clone();
        let cloud = self
            .checked_provider(
                project.clone(),
                prices.clone(),
                move |req| {
                    reserve
                        .lock()
                        .map_err(|_| ModelError::InvalidItem)?
                        .reserve(&prices, req)?;
                    requests.sent(req)
                },
                move |notice| {
                    if let Ok(mut m) = settle.lock() {
                        m.report(notice);
                    }
                },
            )
            .map_err(|_| error("provider_unavailable"))?;
        let recording = RecordingProvider(&cloud, log);
        let receipts = || {
            meter
                .lock()
                .map(|mut m| m.receipts())
                .map_err(|_| error("meter_unavailable"))
        };
        let result = drive(&recording, &project, history, goal, limits, |event| {
            if matches!(event, AgentEvent::Usage { .. }) {
                // Include charged output-limit retries in the public usage stream.
                for receipt in receipts()? {
                    emit(receipt)?;
                }
                Ok(())
            } else {
                emit(event)
            }
        })
        .await;
        for receipt in receipts()? {
            emit(receipt)?;
        }
        result?;
        if let (Some(c), Some(path)) = (capture, record) {
            c.save(path)?;
        }
        Ok(())
    }
}

pub(crate) async fn drive(
    provider: &dyn ModelProvider,
    project: &Path,
    history: Option<ModelRequest>,
    goal: &str,
    limits: Limits,
    emit: impl FnMut(AgentEvent) -> Result<(), RunError> + Send,
) -> Result<(), RunError> {
    let tools = ievolve_tools::read_only(project)?;
    let prices = PriceTable::default();
    let encode = |input| provider.encode(input).map_err(|_| error("invalid_input"));
    let mut request = match history {
        Some(previous) => previous,
        None => ModelRequest {
            model: DEFAULT_MODEL.into(),
            effort: DEFAULT_EFFORT.into(),
            tools: ievolve_kernel::definitions(&tools)?,
            items: vec![encode(NewInput::Guidance(
                include_str!("read-only.md").replace("\r\n", "\n"),
            ))?],
            max_output_tokens: 2048,
        },
    };
    let model = request.model.clone();
    request.items.push(encode(NewInput::User(goal.into()))?);
    ievolve_kernel::run(
        provider,
        &tools,
        request,
        limits,
        |tokens| prices.estimate(&model, tokens),
        emit,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use ievolve_model::{Recording, Replay};

    #[tokio::test]
    async fn recorded_question_reads_the_example_and_accounts_for_cached_input()
    -> Result<(), Box<dyn std::error::Error>> {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests");
        let project = tempfile::tempdir()?;
        std::fs::create_dir(project.path().join("src"))?;
        for path in [".gitignore", "Cargo.toml", "src/lib.rs"] {
            let data = std::fs::read_to_string(base.join("fixtures/rust-count").join(path))?;
            std::fs::write(project.path().join(path), data.replace("\r\n", "\n"))?;
        }
        let recording = Recording::load(&base.join("replays/question.json"))?;
        let replay = Replay::new(recording)?;
        let mut events = Vec::new();
        drive(&replay, project.path(),None,"Use search to find count_lines, then use read to inspect its implementation and tests. Which file defines it, what kind of lines does it count, and what number does the first assertion expect? Answer only as: path | kind | number. Use the single word nonblank or all for kind.",DEFAULT_LIMITS,|e|{events.push(e); Ok(())}).await?;
        assert_eq!(replay.remaining()?, 0);
        let mut calls = Vec::new();
        let mut answer = String::new();
        let mut usage = Vec::new();
        for e in events {
            match e {
                AgentEvent::Text(s) => answer.push_str(&s),
                AgentEvent::ToolStarted { name, .. } => calls.push(name),
                AgentEvent::ToolFinished { ok, .. } => assert!(ok),
                AgentEvent::Usage { tokens, usd_micros } => usage.push((tokens.cached, usd_micros)),
                _ => {}
            }
        }
        assert_eq!(calls, ["search", "read"]);
        assert_eq!(answer, "src/lib.rs | nonblank | 2");
        assert_eq!(
            usage,
            [(0, Some(1486)), (1114, Some(283)), (1217, Some(318))]
        );
        Ok(())
    }
}
