use crate::{
    CloudAccess,
    capture::{Capture, RecordingProvider},
    meter::Meter,
};
use ievolve_core::{AgentEvent, ModelError, ModelProvider, ModelRequest, NewInput, RunError};
use ievolve_model::openai::{DEFAULT_EFFORT, DEFAULT_MODEL, PriceTable};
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
    /// Each run has its own consent checks, meter and optional example recording.
    pub async fn question(
        &self,
        project: &Path,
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
        let meter = Arc::new(Mutex::new(Meter::new(limits.usd_micros)));
        let reserve = Arc::clone(&meter);
        let settle = Arc::clone(&meter);
        let prices = PriceTable::default();
        let capture = record.map(|_| Capture::default());
        let requests = capture.clone();
        let cloud = self
            .checked_provider(
                project.clone(),
                prices.clone(),
                move |req| {
                    reserve
                        .lock()
                        .map_err(|_| ModelError::InvalidItem)?
                        .reserve(&prices, req)?;
                    if let Some(c) = &requests {
                        c.sent(req)?;
                    }
                    Ok(())
                },
                move |notice| {
                    if let Ok(mut m) = settle.lock() {
                        m.report(notice);
                    }
                },
            )
            .map_err(|_| error("provider_unavailable"))?;
        let recording = capture
            .as_ref()
            .map(|c| RecordingProvider(&cloud, c.clone()));
        let provider = recording
            .as_ref()
            .map_or(&cloud as &dyn ModelProvider, |p| p);
        let receipts = || {
            meter
                .lock()
                .map(|mut m| m.receipts())
                .map_err(|_| error("meter_unavailable"))
        };
        let result = drive(provider, &project, goal, limits, |event| {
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
    goal: &str,
    limits: Limits,
    emit: impl FnMut(AgentEvent) -> Result<(), RunError> + Send,
) -> Result<(), RunError> {
    let tools = ievolve_tools::read_only(project)?;
    let prices = PriceTable::default();
    let encode = |input| provider.encode(input).map_err(|_| error("invalid_input"));
    let request = ModelRequest {
        model: DEFAULT_MODEL.into(),
        effort: DEFAULT_EFFORT.into(),
        tools: ievolve_kernel::definitions(&tools)?,
        items: vec![
            encode(NewInput::Guidance(
                include_str!("read-only.md").replace("\r\n", "\n"),
            ))?,
            encode(NewInput::User(goal.into()))?,
        ],
        max_output_tokens: 2048,
    };
    ievolve_kernel::run(
        provider,
        &tools,
        request,
        limits,
        |tokens| prices.estimate(DEFAULT_MODEL, tokens),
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
        drive(&replay, project.path(),"Use search to find count_lines, then use read to inspect its implementation and tests. Which file defines it, what kind of lines does it count, and what number does the first assertion expect? Answer only as: path | kind | number. Use the single word nonblank or all for kind.",DEFAULT_LIMITS,|e|{events.push(e); Ok(())}).await?;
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
