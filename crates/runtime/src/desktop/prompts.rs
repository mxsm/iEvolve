//! One live response channel per trusted prompt. Nothing is restored from a log.
mod turn;

use super::{ActionResult, ApprovalFact, ApprovalRequest, SessionItem};
use crate::{ApprovalReply, Control, Offer, ReplacementPreview, User, interaction::Reply};
use ievolve_core::{AgentEvent, Effect, RunError};
use sha2::{Digest, Sha256};
use std::{
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

#[derive(Clone, Default)]
pub struct Prompts {
    pending: Arc<Mutex<Vec<Pending>>>,
    notify: Option<Arc<dyn Fn() + Send + Sync>>,
    pub(super) task_approval: Option<Arc<TaskApproval>>,
}

type TaskApproval = dyn Fn(&str) + Send + Sync;

struct Pending {
    session: String,
    prompt: SessionItem,
    response: mpsc::Sender<Result<Reply, RunError>>,
    grant: Option<Arc<turn::Grant>>,
    control: Control,
}

pub(super) enum ReviewScope {
    Connection(super::NativeReview),
    Sandbox(super::SandboxReview),
}

pub struct Dialog {
    inbox: Prompts,
    grant: Option<Arc<turn::Grant>>,
    turn: Option<super::TurnReview>,
    session: String,
    task: String,
    pasted: bool,
    control: Control,
}

fn invalid() -> RunError {
    RunError {
        code: "invalid_prompt".into(),
    }
}

fn digest(session: &str, item: &SessionItem) -> Result<String, RunError> {
    let mut data = item.clone();
    match &mut data {
        SessionItem::Approval { request } => request.digest.clear(),
        SessionItem::Question { digest, .. } => digest.clear(),
        _ => return Err(invalid()),
    }
    let bytes = serde_json::to_vec(&("desktop-prompt-v1", session, data)).map_err(|_| invalid())?;
    Ok(hex::encode(Sha256::digest(bytes)))
}

enum Response {
    Decision(bool),
    Text(Option<String>),
}

impl Prompts {
    pub fn dialog(&self, session: &str, task: &str, control: Control, pasted: bool) -> Dialog {
        Dialog {
            inbox: self.clone(),
            grant: None,
            turn: None,
            session: session.into(),
            task: task.into(),
            pasted,
            control,
        }
    }

    /// The shell can bring its own trusted dialog forward, without passing
    /// the operation through a webview event or a notification.
    pub fn on_approval(mut self, notify: impl Fn() + Send + Sync + 'static) -> Self {
        self.notify = Some(Arc::new(notify));
        self
    }

    pub fn approval(&self) -> Option<ApprovalRequest> {
        self.pending
            .lock()
            .ok()?
            .iter()
            .find_map(|p| match &p.prompt {
                SessionItem::Approval { request }
                    if !p.control.cancelled() && !p.control.pause_pending() =>
                {
                    Some(request.clone())
                }
                _ => None,
            })
    }

    pub(super) fn current(&self, session: &str) -> Option<SessionItem> {
        self.pending
            .lock()
            .ok()?
            .iter()
            .find(|p| p.session == session && !p.control.cancelled() && !p.control.pause_pending())
            .map(|p| p.prompt.clone())
    }

    pub(super) fn waiting(&self, session: &str) -> bool {
        self.pending.lock().is_ok_and(|list| {
            list.iter().any(|p| {
                p.session == session && !p.control.cancelled() && !p.control.pause_pending()
            })
        })
    }

    pub(super) fn answer(
        &self,
        id: &str,
        request: &str,
        digest: &str,
        text: Option<String>,
    ) -> ActionResult {
        if text.as_deref().is_some_and(|s| {
            s.trim().is_empty() || s.len() > 4096 || s.chars().any(char::is_control)
        }) {
            return ActionResult::Refused {
                reason: super::client::refused("invalid_answer"),
            };
        }
        self.respond(id, request, digest, Response::Text(text))
    }

    pub fn approve(&self, id: &str, request: &str, digest: &str, allow: bool) -> ActionResult {
        self.respond(id, request, digest, Response::Decision(allow))
    }

    fn respond(&self, session: &str, id: &str, seen: &str, reply: Response) -> ActionResult {
        let Ok(mut list) = self.pending.lock() else {
            return ActionResult::Stale;
        };
        let Some(index) = list
            .iter()
            .position(|p| p.session == session && p.id() == id)
        else {
            return ActionResult::Stale;
        };
        let pending = &list[index];
        if pending.control.cancelled()
            || pending.control.pause_pending()
            || digest(session, &pending.prompt).ok().as_deref() != Some(seen)
        {
            return ActionResult::Stale;
        }
        let answer = match (&pending.prompt, reply) {
            (SessionItem::Approval { request }, Response::Decision(allow))
                if request.digest == seen =>
            {
                Reply::Decision(if allow {
                    ApprovalReply::Once
                } else {
                    ApprovalReply::Refuse(None)
                })
            }
            (SessionItem::Question { digest, .. }, Response::Text(value)) if digest == seen => {
                value.map_or(Reply::Nothing, Reply::Text)
            }
            _ => return ActionResult::Stale,
        };
        // Remove under the same lock as the comparison. A simultaneous reply
        // from a second window cannot reach the waiting controller.
        let prompt = list.remove(index);
        drop(list);
        // The policy lock and credential store may block. Never hold the
        // shared inbox lock during either operation.
        if let Some(grant) = &prompt.grant
            && let Err(error) = grant.check()
        {
            let _ = prompt.response.send(Err(error));
            return ActionResult::Stale;
        }
        if prompt.control.cancelled()
            || prompt.control.pause_pending()
            || prompt.response.send(Ok(answer)).is_err()
        {
            return ActionResult::Stale;
        }
        ActionResult::Done { session: None }
    }
}

impl Pending {
    fn id(&self) -> &str {
        match &self.prompt {
            SessionItem::Approval { request } => &request.id,
            SessionItem::Question { request, .. } => request,
            _ => "",
        }
    }
}

// Make control characters and invisible directional overrides explicit.
fn visible(value: &str) -> String {
    value.chars().flat_map(|c| c.escape_debug()).collect()
}

impl Dialog {
    fn describe(
        &self,
        id: String,
        event: &AgentEvent,
        preview: Option<&ReplacementPreview>,
    ) -> Result<SessionItem, RunError> {
        let mut item = match event {
            AgentEvent::Question { question, options } if preview.is_none() => {
                SessionItem::Question {
                    request: id,
                    digest: String::new(),
                    question: question.clone(),
                    options: options.clone(),
                }
            }
            AgentEvent::ApprovalRequested { request, effects } => {
                let mut facts = vec![];
                let mut fact = |label: &str, value: String| {
                    facts.push(ApprovalFact {
                        label: label.into(),
                        value,
                        code: Some(true),
                    })
                };
                let proposal = request
                    .strip_prefix(crate::interaction::PLAN_REQUEST)
                    .and_then(|tail| tail.strip_prefix('\n'))
                    .filter(|_| effects.is_empty());
                fact(
                    "request",
                    visible(if proposal.is_some() {
                        crate::interaction::PLAN_REQUEST
                    } else {
                        request
                    }),
                );
                let mut write = false;
                for effect in effects {
                    match effect {
                        Effect::Execute { program, args } => {
                            let argv = std::iter::once(program)
                                .chain(args)
                                .map(|s| visible(s))
                                .collect::<Vec<_>>();
                            fact(
                                "command",
                                serde_json::to_string(&argv).map_err(|_| invalid())?,
                            );
                        }
                        Effect::Connect { host, port } => {
                            fact("connection", format!("{}:{}", visible(host), port))
                        }
                        Effect::Read(path) => {
                            fact("read", visible(path.to_str().ok_or_else(invalid)?))
                        }
                        Effect::Write(path) => {
                            let preview = preview.ok_or_else(invalid)?;
                            if write || path.to_str() != Some(preview.path.as_str()) {
                                return Err(invalid());
                            }
                            write = true;
                            fact("write", visible(&preview.path));
                            if let Some(before) = &preview.before {
                                fact("before", format!("{before:?}"));
                            }
                            fact("after", format!("{:?}", preview.after));
                        }
                        Effect::Unknown => fact("unknown", String::new()),
                    }
                }
                if preview.is_some() != write {
                    return Err(invalid());
                }
                SessionItem::Approval {
                    request: ApprovalRequest {
                        turn: self.turn.clone().map(|mut turn| {
                            turn.plan = proposal.is_some();
                            Box::new(turn)
                        }),
                        native: None,
                        sandbox: None,
                        id,
                        digest: String::new(),
                        session: self.session.clone(),
                        live: Some(true),
                        who: "iEvolve".into(),
                        task: self.task.clone(),
                        title: String::new(),
                        short: String::new(),
                        facts,
                        claim: proposal.unwrap_or_default().to_owned(),
                    },
                }
            }
            _ => return Err(invalid()),
        };
        let hash = digest(&self.session, &item)?;
        match &mut item {
            SessionItem::Approval { request } => request.digest = hash,
            SessionItem::Question { digest, .. } => *digest = hash,
            _ => return Err(invalid()),
        }
        Ok(item)
    }

    fn ask(
        &self,
        event: &AgentEvent,
        preview: Option<&ReplacementPreview>,
    ) -> Result<Reply, RunError> {
        if self.control.cancelled() {
            return Ok(Reply::Nothing);
        }
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(|_| invalid())?;
        let id = hex::encode(nonce);
        let prompt = self.describe(id.clone(), event, preview)?;
        self.wait(id, prompt)
    }

    /// Only controller-generated reviews use this channel. Keep line breaks
    /// from the terminal renderer and bind every line to the live answer.
    pub(crate) fn review(&self, question: &str, details: &str) -> Result<bool, RunError> {
        self.review_with(question, details, None)
    }

    pub(super) fn review_with(
        &self,
        question: &str,
        details: &str,
        scope: Option<ReviewScope>,
    ) -> Result<bool, RunError> {
        if self.control.cancelled() || details.len() > 1024 * 1024 || question.is_empty() {
            return Err(invalid());
        }
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(|_| invalid())?;
        let id = hex::encode(nonce);
        let (native, sandbox) = match scope {
            Some(ReviewScope::Connection(review)) => (Some(review), None),
            Some(ReviewScope::Sandbox(review)) => (None, Some(review)),
            None => (None, None),
        };
        let mut request = ApprovalRequest {
            turn: self.turn.clone().map(Box::new),
            native,
            sandbox,
            id: id.clone(),
            digest: String::new(),
            session: self.session.clone(),
            who: "iEvolve".into(),
            task: self.task.clone(),
            live: Some(true),
            title: String::new(),
            short: String::new(),
            claim: String::new(),
            facts: vec![
                ApprovalFact {
                    label: "request".into(),
                    value: question.into(),
                    code: Some(true),
                },
                ApprovalFact {
                    label: "review".into(),
                    value: details.into(),
                    code: Some(true),
                },
            ],
        };
        request.digest = digest(
            &self.session,
            &SessionItem::Approval {
                request: request.clone(),
            },
        )?;
        let reply = self.wait(id, SessionItem::Approval { request })?;
        Ok(matches!(reply, Reply::Decision(reply) if reply.allows()))
    }

    fn wait(&self, id: String, prompt: SessionItem) -> Result<Reply, RunError> {
        if let Some(grant) = &self.grant {
            grant.check()?;
        }
        let approval = matches!(&prompt, SessionItem::Approval { .. });
        let (response, rx) = mpsc::channel();
        self.inbox
            .pending
            .lock()
            .map_err(|_| invalid())?
            .push(Pending {
                session: self.session.clone(),
                prompt,
                response,
                grant: self.grant.clone(),
                control: self.control.clone(),
            });
        if approval && let Some(notify) = &self.inbox.notify {
            notify();
        }
        if approval && let Some(report) = &self.inbox.task_approval {
            report(&self.session);
        }
        let mut checked = Instant::now();
        let mut result = Ok(Reply::Nothing);
        while !self.control.cancelled() && !self.control.pause_pending() {
            match rx.recv_timeout(Duration::from_millis(25)) {
                Ok(answer) if !self.control.cancelled() && !self.control.pause_pending() => {
                    if let Some(grant) = &self.grant {
                        grant.check()?;
                    }
                    return answer;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    // Withdraw stale cards even when nobody presses a button.
                    // Do not poll the OS credential store.
                    if let Some(grant) = &self.grant
                        && checked.elapsed() >= Duration::from_millis(500)
                    {
                        if let Err(error) = grant.check_policy() {
                            result = Err(error);
                            break;
                        }
                        checked = Instant::now();
                    }
                }
                _ => break,
            }
        }
        self.inbox
            .pending
            .lock()
            .map_err(|_| invalid())?
            .retain(|p| p.id() != id);
        result
    }
}

impl User for Dialog {
    fn pasted(&self) -> bool {
        self.pasted
    }
    fn answer(&self, event: &AgentEvent) -> Result<Option<String>, RunError> {
        if !matches!(event, AgentEvent::Question { .. }) {
            return Ok(None);
        }
        Ok(match self.ask(event, None)? {
            Reply::Text(text) => Some(text),
            _ => None,
        })
    }

    // The desktop shows one action at a time and never offers more than that.
    fn approve(
        &self,
        event: &AgentEvent,
        offer: Offer<'_>,
    ) -> Result<Option<ApprovalReply>, RunError> {
        if !matches!(event, AgentEvent::ApprovalRequested { .. }) {
            return Ok(None);
        }
        Ok(match self.ask(event, offer.preview)? {
            Reply::Decision(reply) => Some(reply),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    type Test = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn a_digest_covers_the_whole_command_endpoint_and_exact_replacement() -> Test {
        let prompts = Prompts::default();
        let dialog = prompts.dialog("test", "cart", Control::default(), false);
        let facts = |command: &str, url: &str, path: &str, content: &str| {
            dialog.describe(
                "fixed".into(),
                &AgentEvent::ApprovalRequested {
                    request: format!("fetch {url}"),
                    effects: vec![
                        Effect::Execute {
                            program: "sh".into(),
                            args: vec![command.into()],
                        },
                        Effect::Connect {
                            host: "example.org".into(),
                            port: 443,
                        },
                        Effect::Write(path.into()),
                    ],
                },
                Some(&ReplacementPreview {
                    path: path.into(),
                    before: Some(String::new()),
                    after: content.into(),
                }),
            )
        };
        let url = "https://example.org/page?item=a";
        let original = facts("check", url, "code", "test\n")?;
        let SessionItem::Approval { request } = &original else {
            return Err("no approval".into());
        };
        assert!(request.facts.iter().any(|f| f.value.contains("check")));
        assert!(request.facts.iter().any(|f| f.value.contains(url)));
        assert!(request.facts.iter().any(|f| f.value.contains("code")));
        assert_eq!(request.digest.len(), 64);
        for changed in [
            facts("checkx", url, "code", "test\n")?,
            facts("check", "https://example.org/page?item=b", "code", "test\n")?,
            facts("check", url, "Code", "test\n")?,
            facts("check", url, "code", "test\r\n")?,
        ] {
            let SessionItem::Approval { request: revised } = changed else {
                return Err("no revised approval".into());
            };
            assert_ne!(request.digest, revised.digest);
        }
        assert!(
            dialog
                .describe(
                    "id".into(),
                    &AgentEvent::ApprovalRequested {
                        request: "blind write".into(),
                        effects: vec![Effect::Write("code".into())]
                    },
                    None
                )
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn a_native_reply_requires_the_same_grant_and_key_across_windows() -> Test {
        use crate::NativeProvider;
        let root = tempfile::tempdir()?;
        let project = root.path().join("cart");
        std::fs::create_dir(&project)?;
        for provider in NativeProvider::ALL {
            let access = super::super::test_client(root.path())
                .with_model(provider.select(provider.default_model(), None)?);
            let (tx, rx) = mpsc::channel();
            let prompts = Prompts::default().on_approval(move || {
                let _ = tx.send(());
            });
            for change in ["revoke", "regrant", "remove", "replace", "race"] {
                access.set_provider(&project, provider, true)?;
                access.credentials.save(provider.id(), &"fake-key".into())?;
                let dialog = prompts
                    .dialog("s", "cart", Control::default(), false)
                    .for_turn(&access, &project)?;
                let worker = std::thread::spawn(move || {
                    dialog.approve(
                        &AgentEvent::ApprovalRequested {
                            request: "Run a check".into(),
                            effects: vec![Effect::Execute {
                                program: "test".into(),
                                args: vec![],
                            }],
                        },
                        Offer::default(),
                    )
                });
                rx.recv_timeout(Duration::from_secs(4))?;
                let request = prompts.approval().ok_or("no request")?;
                let turn = request.turn.as_ref().ok_or("turn")?;
                assert!(turn.project.ends_with("cart"));
                assert_eq!(turn.model, provider.default_model());
                assert!(!turn.plan);
                assert!(!serde_json::to_string(&request)?.contains("fake-key"));
                let approve = || prompts.approve("s", &request.id, &request.digest, true);
                match change {
                    "revoke" => {
                        access.set_provider(&project, provider, false)?;
                        // No click is required to retire a revoked prompt.
                        let until = Instant::now() + Duration::from_secs(4);
                        while !worker.is_finished() && Instant::now() < until {
                            std::thread::sleep(Duration::from_millis(25));
                        }
                        assert!(worker.is_finished());
                    }
                    "regrant" => {
                        access.set_provider(&project, provider, false)?;
                        access.set_provider(&project, provider, true)?;
                    }
                    "remove" => access.remove_provider_key(provider)?,
                    "replace" => access.credentials.save(provider.id(), &"new-key".into())?,
                    _ => {
                        let gate = std::sync::Barrier::new(2);
                        let reply = || {
                            gate.wait();
                            approve()
                        };
                        let replies = std::thread::scope(|scope| {
                            let other = scope.spawn(reply);
                            (reply(), other.join())
                        });
                        assert!(matches!(
                            (replies.0, replies.1.map_err(|_| "second window")?),
                            (ActionResult::Stale, ActionResult::Done { .. })
                                | (ActionResult::Done { .. }, ActionResult::Stale)
                        ));
                    }
                }
                assert!(matches!(approve(), ActionResult::Stale));
                let result = worker.join().map_err(|_| "dialog")?;
                if change == "race" {
                    assert_eq!(result?, Some(ApprovalReply::Once));
                } else {
                    assert!(result.is_err());
                }
                assert!(prompts.approval().is_none());
            }
        }
        Ok(())
    }

    #[test]
    fn questions_cannot_be_approved_and_cancellation_retires_pending_requests() -> Test {
        let (tx, rx) = mpsc::channel();
        let prompts = Prompts::default().on_approval(move || {
            let _ = tx.send(());
        });
        let control = Control::default();
        let dialog = prompts.dialog("s", "cart", control.clone(), false);
        let worker = std::thread::spawn(move || {
            let event = AgentEvent::ApprovalRequested {
                request: "run tests".into(),
                effects: vec![],
            };
            assert_eq!(dialog.answer(&event)?, None);
            dialog.approve(&event, Offer::default())
        });
        rx.recv_timeout(Duration::from_secs(4))?;
        let request = prompts.approval().ok_or("no approval")?;
        assert!(matches!(
            prompts.answer("s", &request.id, &request.digest, Some("yes".into())),
            ActionResult::Stale
        ));
        {
            let mut pending = prompts.pending.lock().map_err(|_| "lock")?;
            let SessionItem::Approval { request: changed } = &mut pending[0].prompt else {
                return Err("no prompt".into());
            };
            changed.facts[0].value.push_str(" with changed arguments");
        }
        assert!(matches!(
            prompts.approve("s", &request.id, &request.digest, true),
            ActionResult::Stale
        ));
        assert!(!worker.is_finished());
        control.cancel();
        assert!(matches!(
            prompts.approve("s", &request.id, &request.digest, true),
            ActionResult::Stale
        ));
        assert_eq!(worker.join().map_err(|_| "worker")??, None);
        assert!(prompts.approval().is_none());
        Ok(())
    }
}
