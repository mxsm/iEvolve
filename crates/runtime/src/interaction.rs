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

/// Exact UTF-8 text attached to one live replacement decision.
/// A missing `before` means creation. An empty string is an existing empty file.
#[derive(Clone, PartialEq, Eq)]
pub struct ReplacementPreview {
    pub path: String,
    pub before: Option<String>,
    pub after: String,
}

/// A file's net change from the active message's checkpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineStats {
    pub path: String,
    pub added: usize,
    pub removed: usize,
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
    /// Opt into a bounded comparison of the two private snapshots.
    fn wants_line_stats(&self) -> bool {
        false
    }
    /// Only for the corresponding summary in this live run.
    fn line_stats(&self, _message: usize, _stats: Vec<LineStats>) {}

    fn answer(&self, event: &AgentEvent) -> Result<Option<String>, RunError>;
    /// The original request and effects remain authoritative.
    fn answer_with_preview(
        &self,
        event: &AgentEvent,
        _preview: &ReplacementPreview,
    ) -> Result<Option<String>, RunError> {
        self.answer(event)
    }
}

pub(crate) struct Prompt {
    pub event: AgentEvent,
    pub preview: Option<ReplacementPreview>,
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
        self.request_with_preview(event, None)
    }

    pub fn request_with_preview(
        &self,
        event: AgentEvent,
        preview: Option<ReplacementPreview>,
    ) -> Result<Option<String>, RunError> {
        let (reply, receiver) = oneshot::channel();
        self.0
            .send(Prompt {
                event,
                preview,
                reply,
            })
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
    present_with_preview(event, None, user, emit)
}

pub(crate) fn present_with_preview(
    event: AgentEvent,
    preview: Option<&ReplacementPreview>,
    user: Option<&dyn User>,
    emit: &mut impl FnMut(AgentEvent) -> Result<(), RunError>,
) -> Result<Option<String>, RunError> {
    // Never expose the preview if masking or committing the request failed.
    emit(event.clone())?;
    match (user, &event, preview) {
        (Some(user), AgentEvent::ApprovalRequested { .. }, Some(preview)) => {
            user.answer_with_preview(&event, preview)
        }
        (Some(user), AgentEvent::Question { .. } | AgentEvent::ApprovalRequested { .. }, _) => {
            user.answer(&event)
        }
        _ => Ok(None),
    }
}

pub(crate) const PLAN_REQUEST: &str = "Start work on this plan?";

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
            request: format!("{PLAN_REQUEST}\n{plan}"),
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

#[test]
fn a_preview_needs_a_committed_request_and_preserves_legacy_answers() -> Result<(), RunError> {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Legacy(AtomicUsize);
    impl User for Legacy {
        fn answer(&self, _: &AgentEvent) -> Result<Option<String>, RunError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(Some("no".into()))
        }
    }

    let user = Legacy(AtomicUsize::new(0));
    let preview = ReplacementPreview {
        path: "code".into(),
        before: None,
        after: "new".into(),
    };
    let event = AgentEvent::ApprovalRequested {
        request: "create code".into(),
        effects: vec![ievolve_core::Effect::Write("code".into())],
    };
    let present = |user: Option<&dyn User>, commit: bool| {
        present_with_preview(event.clone(), Some(&preview), user, &mut |copy| {
            assert_eq!(copy, event);
            if commit {
                Ok(())
            } else {
                Err(error("sensitive_event"))
            }
        })
    };
    assert!(present(Some(&user), false).is_err());
    assert_eq!(present(None, true)?, None);
    assert_eq!(user.0.load(Ordering::Relaxed), 0);
    assert_eq!(present(Some(&user), true)?.as_deref(), Some("no"));
    assert_eq!(user.0.load(Ordering::Relaxed), 1);
    Ok(())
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
