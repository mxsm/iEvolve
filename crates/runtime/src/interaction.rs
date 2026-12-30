use crate::{ApprovalReply, Offer, PermissionMode, SessionOptions};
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

/// What a tool did, for the active controller only. It is masked and never
/// enters the journal, `AgentEvent` or an observer's view.
#[derive(Clone, PartialEq, Eq)]
pub enum ToolUpdate {
    Started {
        /// The same ID as in the tool events.
        id: String,
        command: String,
    },
    Finished {
        id: String,
        /// The end of the output.
        output: String,
        /// How many earlier lines are missing from `output`.
        hidden: usize,
        exit: Option<i64>,
        ok: bool,
        elapsed: std::time::Duration,
    },
    /// Files that an edit or a command has written.
    Edited {
        id: String,
        files: Vec<ReplacementPreview>,
    },
}

impl ToolUpdate {
    const LINES: usize = 400;
    const BYTES: usize = 32 * 1024;

    /// Describe a masked tool result.
    pub(crate) fn finished(
        id: &str,
        result: &ievolve_core::ToolOutput,
        elapsed: std::time::Duration,
        key: &secrecy::SecretString,
    ) -> Self {
        // Some results start with a note for the model.
        let body = result.output.find('{').map(|at| &result.output[at..]);
        let parsed = body.and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok());
        let exit = parsed.as_ref().and_then(|v| v["exit"].as_i64());
        let text = parsed
            .as_ref()
            .and_then(|v| v["output"].as_str())
            .unwrap_or(&result.output);
        let text = ievolve_store::redact::redact(&crate::desktop::displayed(text), key);
        let text = text.trim_end();
        let mut start = text.ceil_char_boundary(text.len().saturating_sub(Self::BYTES));
        if start > 0 {
            start += text[start..].find('\n').map_or(0, |n| n + 1);
        }
        let kept: Vec<_> = text[start..].lines().collect();
        let first = kept.len().saturating_sub(Self::LINES);
        Self::Finished {
            id: id.into(),
            output: kept[first..].join("\n"),
            hidden: text[..start].lines().count() + first,
            exit,
            ok: result.ok,
            elapsed,
        }
    }
}

/// The person at a trusted client. Return None from either method if nobody is
/// present. An answer to a question can never approve an action.
pub trait User: Send + Sync {
    /// Images to send with this message.
    fn pictures(&self) -> &[crate::Picture] {
        &[]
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
    /// Report what a tool did without waiting for input or granting permission.
    fn tool(&self, _update: ToolUpdate) {}
    /// Opt into a bounded comparison of the two private snapshots.
    fn wants_line_stats(&self) -> bool {
        false
    }
    /// Only for the corresponding summary in this live run.
    fn line_stats(&self, _message: usize, _stats: Vec<LineStats>) {}

    /// Answer a question from the model.
    fn answer(&self, _event: &AgentEvent) -> Result<Option<String>, RunError> {
        Ok(None)
    }
    /// Decide about one displayed action. The original request and effects
    /// remain authoritative over the preview.
    fn approve(
        &self,
        _event: &AgentEvent,
        _offer: Offer<'_>,
    ) -> Result<Option<ApprovalReply>, RunError> {
        Ok(None)
    }
}

/// What came back for a prompt. Nothing means that nobody was present.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) enum Reply {
    #[default]
    Nothing,
    Text(String),
    Decision(ApprovalReply),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ApprovalScope {
    Once,
    Session,
    FileOnly,
}

impl ApprovalScope {
    pub(crate) fn standard(session: bool) -> Self {
        if session { Self::Session } else { Self::Once }
    }
}

pub(crate) struct Prompt {
    pub event: AgentEvent,
    pub preview: Option<ReplacementPreview>,
    pub scope: ApprovalScope,
    pub reply: oneshot::Sender<Reply>,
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
        match self.send(event, None, ApprovalScope::Once)? {
            Reply::Text(text) => Ok(Some(text)),
            _ => Ok(None),
        }
    }

    pub fn approve(&self, event: AgentEvent) -> Result<Option<ApprovalReply>, RunError> {
        self.approve_with(event, None, ApprovalScope::Once)
    }

    pub fn approve_with(
        &self,
        event: AgentEvent,
        preview: Option<ReplacementPreview>,
        scope: ApprovalScope,
    ) -> Result<Option<ApprovalReply>, RunError> {
        let start = std::time::Instant::now();
        let reply = self.send(event, preview, scope);
        ievolve_core::CallMetrics::waited(start.elapsed());
        match reply? {
            Reply::Decision(ApprovalReply::Session) if scope != ApprovalScope::Session => {
                Ok(Some(ApprovalReply::Once))
            }
            Reply::Decision(reply) => Ok(Some(reply)),
            _ => Ok(None),
        }
    }

    fn send(
        &self,
        event: AgentEvent,
        preview: Option<ReplacementPreview>,
        scope: ApprovalScope,
    ) -> Result<Reply, RunError> {
        let (reply, receiver) = oneshot::channel();
        self.0
            .send(Prompt {
                event,
                preview,
                scope,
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

pub(crate) struct Plans {
    pub channel: Channel,
    pub log: crate::capture::RunLog,
}

impl Plans {
    fn session(&self) -> Result<std::sync::MutexGuard<'_, Session>, RunError> {
        self.log.session.lock().map_err(|_| error("session_failed"))
    }
}

impl Discussion for Plans {
    fn ask(&self, question: &str, options: &[String]) -> Result<Option<String>, RunError> {
        self.channel.ask(question, options)
    }

    fn update(&self, steps: &[String]) -> Result<(), RunError> {
        self.channel.update(steps)
    }

    fn legacy_allowed(&self) -> Result<bool, RunError> {
        Ok(!self.session()?.structured_plan())
    }

    fn plan(
        &self,
        change: Option<ievolve_core::PlanRevision>,
    ) -> Result<ievolve_core::ToolOutput, RunError> {
        let key = self
            .log
            .vault
            .redaction_key()
            .map_err(|_| error("credential_unavailable"))?;
        if let Some(change) = change {
            let prepared = self.session()?.prepare_plan(change);
            let plan = match prepared {
                Ok(plan) => plan,
                Err(err) if matches!(err.code.as_str(), "invalid_plan" | "plan_changed") => {
                    return Ok(ievolve_core::ToolOutput {
                        ok: false,
                        image: None,
                        output: format!(
                            "{}. Read plan_status and retry with current IDs and revision.",
                            err.code
                        ),
                    });
                }
                Err(err) => return Err(err),
            };
            // The event pump locks the journal before acknowledging this request.
            self.channel.request(AgentEvent::PlanUpdated(plan))?;
        }
        let status = self.session()?.plan_status()?;
        let text = serde_json::to_string(&status).map_err(|_| error("session_failed"))?;
        Ok(ievolve_core::ToolOutput {
            ok: true,
            image: None,
            output: ievolve_store::redact::redact(&text, &key),
        })
    }
}

/// Ask about one action before a run can start. Stopping ends the run.
pub(crate) fn approve(
    event: AgentEvent,
    user: Option<&dyn User>,
    emit: &mut impl FnMut(AgentEvent) -> Result<(), RunError>,
) -> Result<Option<ApprovalReply>, RunError> {
    match present(event, Offer::default(), user, emit)? {
        Reply::Decision(ApprovalReply::Stop) => Err(error("interrupted")),
        Reply::Decision(reply) => Ok(Some(reply)),
        _ => Ok(None),
    }
}

pub(crate) fn present(
    event: AgentEvent,
    offer: Offer<'_>,
    user: Option<&dyn User>,
    emit: &mut impl FnMut(AgentEvent) -> Result<(), RunError>,
) -> Result<Reply, RunError> {
    // Never expose the preview if masking or committing the request failed.
    emit(event.clone())?;
    let Some(user) = user else {
        return Ok(Reply::Nothing);
    };
    Ok(match &event {
        AgentEvent::ApprovalRequested { .. } => user
            .approve(&event, offer)?
            .map_or(Reply::Nothing, Reply::Decision),
        AgentEvent::Question { .. } => user.answer(&event)?.map_or(Reply::Nothing, Reply::Text),
        _ => Reply::Nothing,
    })
}

pub(crate) const PLAN_REQUEST: &str = "Start work on this plan?";

/// The request that a user confirms before work on a plan starts. A client that
/// has already shown the plan can recognize it.
pub fn plan_request(plan: &str) -> String {
    format!("{PLAN_REQUEST}\n{plan}")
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
        let revision = session.proposal_revision();
        let plan = session
            .pending_plan()
            .ok_or_else(|| error("no_pending_plan"))?
            .to_owned();
        let prompt = AgentEvent::ApprovalRequested {
            request: plan_request(
                &session
                    .proposal_display()
                    .ok_or_else(|| error("no_pending_plan"))?,
            ),
            effects: vec![],
        };
        let reply = approve(prompt, options.user, &mut |event| emit(session, event))?;
        if !reply.is_some_and(|reply| reply.allows()) {
            return Err(error("plan_not_approved"));
        }
        session.approve_plan_at(&plan, revision)?;
    }
    // An interrupted plan cannot silently become an ordinary execution.
    if options.plan || session.in_plan() {
        session.start_plan()?;
    }
    Ok(session.in_plan())
}

#[test]
fn a_preview_needs_a_committed_request_and_answers_never_approve() -> Result<(), RunError> {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Person(AtomicUsize);
    impl User for Person {
        fn answer(&self, _: &AgentEvent) -> Result<Option<String>, RunError> {
            Ok(Some("yes".into()))
        }
        fn approve(
            &self,
            _: &AgentEvent,
            offer: Offer<'_>,
        ) -> Result<Option<ApprovalReply>, RunError> {
            assert!(offer.preview.is_some_and(|p| p.after == "new"));
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(Some(ApprovalReply::Refuse(None)))
        }
    }

    let user = Person(AtomicUsize::new(0));
    let preview = ReplacementPreview {
        path: "code".into(),
        before: None,
        after: "new".into(),
    };
    let offer = Offer {
        preview: Some(&preview),
        session: false,
        file_only: false,
    };
    let event = AgentEvent::ApprovalRequested {
        request: "create code".into(),
        effects: vec![],
    };
    let ask = |user, ok: bool| {
        present(event.clone(), offer, user, &mut |copy| {
            assert_eq!(copy, event);
            ok.then_some(()).ok_or_else(|| error("output_failed"))
        })
    };
    assert!(ask(Some(&user), false).is_err());
    assert_eq!(ask(None, true)?, Reply::Nothing);
    assert_eq!(user.0.load(Ordering::Relaxed), 0);
    assert_eq!(
        ask(Some(&user), true)?,
        Reply::Decision(ApprovalReply::Refuse(None))
    );
    let question = AgentEvent::Question {
        question: "Which?".into(),
        options: vec![],
    };
    let reply = present(question, Offer::default(), Some(&user), &mut |_| Ok(()))?;
    assert_eq!(reply, Reply::Text("yes".into()));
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
            AgentEvent::PlanUpdated(plan) => self.steps = plan.lines(),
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

#[tokio::test]
async fn blocking_approval_belongs_to_one_worker_even_if_the_answer_is_no()
-> Result<(), Box<dyn std::error::Error>> {
    use ievolve_core::CallMetrics;
    let (channel, mut inbox) = Channel::new();
    let scope = CallMetrics::default();
    let other = CallMetrics::default();
    let worker = scope.enter(|| {
        tokio::task::spawn_blocking(CallMetrics::carry(move || {
            channel.approve(AgentEvent::ApprovalRequested {
                request: "private request".into(),
                effects: vec![],
            })
        }))
    });
    let prompt = inbox.recv().await.ok_or("missing approval")?;
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    prompt
        .reply
        .send(Reply::Decision(ApprovalReply::Refuse(None)))
        .map_err(|_| "gone")?;
    assert_eq!(worker.await??, Some(ApprovalReply::Refuse(None)));
    assert!(scope.measured().0 >= std::time::Duration::from_millis(10));
    assert!(other.measured().0.is_zero());
    Ok(())
}
