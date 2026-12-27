use crate::{PermissionMode, SessionOptions};
use ievolve_core::{AgentEvent, RunError};
use ievolve_supervisor::Session;
use ievolve_tools::Discussion;
use tokio::sync::{mpsc, oneshot};

/// Transient progress for the active controller. Never part of the journal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Working,
    WaitingForModel,
    Repairing,
    Verifying,
}

/// Return None if a person is not present. Only "yes" approves an action.
pub trait User: Send + Sync {
    fn picture(&self) -> Option<&crate::Picture> {
        None
    }
    /// Only real controllers with a trusted prompt should opt into setup.
    fn interactive(&self) -> bool {
        false
    }
    fn pasted(&self) -> bool {
        false
    }
    /// Report progress without waiting for input or granting permission.
    fn phase(&self, _phase: Phase) {}
    fn answer(&self, event: &AgentEvent) -> Result<Option<String>, RunError>;
}

pub(crate) struct Prompt {
    pub event: AgentEvent,
    pub reply: oneshot::Sender<Option<String>>,
}

#[derive(Clone)]
pub(crate) struct Channel(mpsc::UnboundedSender<Prompt>);

fn error(code: &str) -> RunError {
    RunError { code: code.into() }
}

impl Channel {
    pub fn new() -> (Self, mpsc::UnboundedReceiver<Prompt>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self(tx), rx)
    }

    // Only called by blocking tool workers. Wait for the UI to see the event
    // before returning the tool result or authorizing any side effect.
    pub fn request(&self, event: AgentEvent) -> Result<Option<String>, RunError> {
        let (reply, receiver) = oneshot::channel();
        self.0
            .send(Prompt { event, reply })
            .map_err(|_| error("user_disconnected"))?;
        receiver
            .blocking_recv()
            .map_err(|_| error("user_disconnected"))
    }
}

impl Discussion for Channel {
    fn ask(&self, question: &str, options: &[String]) -> Result<Option<String>, RunError> {
        self.request(AgentEvent::Question {
            question: question.into(),
            options: options.to_vec(),
        })
    }
    fn update(&self, steps: &[String]) -> Result<(), RunError> {
        self.request(AgentEvent::Plan(steps.to_vec())).map(|_| ())
    }
}

pub(crate) fn present(
    event: AgentEvent,
    user: Option<&dyn User>,
    emit: &mut impl FnMut(AgentEvent) -> Result<(), RunError>,
) -> Result<Option<String>, RunError> {
    emit(event.clone())?;
    match (user, &event) {
        (Some(user), AgentEvent::Question { .. } | AgentEvent::ApprovalRequested { .. }) => {
            user.answer(&event)
        }
        _ => Ok(None),
    }
}

pub(crate) fn begin(
    session: &mut Session,
    options: &SessionOptions<'_>,
    emit: &mut impl FnMut(&mut Session, AgentEvent) -> Result<(), RunError>,
) -> Result<bool, RunError> {
    if options.approve_plan {
        if options.plan || options.mode == PermissionMode::ReadOnly {
            return Err(error("invalid_mode"));
        }
        let plan = session
            .pending_plan()
            .ok_or_else(|| error("no_pending_plan"))?
            .to_owned();
        let prompt = AgentEvent::ApprovalRequested {
            request: format!("Start work on this plan?\n{plan}"),
            effects: vec![],
        };
        if present(prompt, options.user, &mut |event| emit(session, event))?.as_deref()
            != Some("yes")
        {
            return Err(error("plan_not_approved"));
        }
        session.approve_plan(&plan)?;
    }
    // An interrupted plan cannot silently become an ordinary execution.
    if options.plan || session.in_plan() {
        session.start_plan()?;
    }
    Ok(session.in_plan())
}

#[derive(Default)]
pub(crate) struct Proposal {
    steps: Vec<String>,
    answer: String,
}
impl Proposal {
    pub fn observe(&mut self, event: &AgentEvent) {
        match event {
            AgentEvent::Plan(steps) => self.steps.clone_from(steps),
            AgentEvent::ToolStarted { .. } | AgentEvent::Discarded => self.answer.clear(),
            AgentEvent::Text(text) => self.answer.push_str(text),
            _ => {}
        }
    }

    pub fn content(self) -> String {
        if self.steps.is_empty() {
            self.answer
        } else {
            format!("{}\n\n{}", self.steps.join("\n"), self.answer)
        }
    }
}
