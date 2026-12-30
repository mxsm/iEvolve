use crate::decision::{Decision, Details};
use ievolve_core::{AgentEvent, RunError};
use ievolve_runtime::{
    Action, ApprovalReply, CloudAccess, Control, LaunchOptions, Limits, Offer, ReviewTarget,
    SessionApprovals, SessionOptions, Update, User,
};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

pub enum Notice {
    LineStats(usize, Vec<ievolve_runtime::LineStats>),
    Tool(ievolve_runtime::ToolUpdate),
    Phase(ievolve_runtime::Phase),
    Output(Update, Instant),
    Waited(Duration),
    Approval(Box<Decision>, Sender<ApprovalReply>),
    /// Suggested answers and where the answer goes.
    Question(Vec<String>, Sender<String>),
    End(Result<(), String>),
}

pub struct Worker {
    pub rx: Receiver<Notice>,
    pub control: Control,
    kind: Kind,
    handle: Option<thread::JoinHandle<()>>,
}

enum Kind {
    Conversation,
    Review,
    Watch,
}

struct Dialog {
    /// The plan that the user has just accepted.
    plan: Option<String>,
    /// The command that the user has just typed.
    command: Option<String>,
    pictures: Vec<ievolve_runtime::Picture>,
    pasted: bool,
    tx: Sender<Notice>,
    control: Control,
}

impl Dialog {
    fn act(&self, client: &CloudAccess, project: &Path, action: Action<'_>) -> Result<(), String> {
        runtime()?
            .block_on(
                client.act_controlled(project, action, self.control.clone(), |update| {
                    self.tx
                        .send(Notice::Output(update, Instant::now()))
                        .map_err(|_| disconnected())
                }),
            )
            .map_err(|e| e.code)
    }
}

impl User for Dialog {
    fn wants_line_stats(&self) -> bool {
        true
    }
    fn line_stats(&self, message: usize, stats: Vec<ievolve_runtime::LineStats>) {
        let _ = self.tx.send(Notice::LineStats(message, stats));
    }
    fn phase(&self, phase: ievolve_runtime::Phase) {
        let _ = self.tx.send(Notice::Phase(phase));
    }
    fn tool(&self, update: ievolve_runtime::ToolUpdate) {
        let _ = self.tx.send(Notice::Tool(update));
    }
    fn pictures(&self) -> &[ievolve_runtime::Picture] {
        &self.pictures
    }
    fn interactive(&self) -> bool {
        true
    }
    fn pasted(&self) -> bool {
        self.pasted
    }
    fn answer(&self, event: &AgentEvent) -> Result<Option<String>, RunError> {
        let AgentEvent::Question { options, .. } = event else {
            return Ok(None);
        };
        let (reply, answers) = mpsc::channel();
        self.tx
            .send(Notice::Question(options.clone(), reply))
            .map_err(|_| disconnected())?;
        Ok(self.wait_for_reply(&answers, |_| false))
    }

    fn approve(
        &self,
        event: &AgentEvent,
        offer: Offer<'_>,
    ) -> Result<Option<ApprovalReply>, RunError> {
        let AgentEvent::ApprovalRequested { request, effects } = event else {
            return Ok(None);
        };
        // The user has seen exactly this text and chosen to start.
        let accepted = |plan: &String| ievolve_runtime::plan_request(plan) == *request;
        if effects.is_empty() && self.plan.as_ref().is_some_and(accepted) {
            return Ok(Some(ApprovalReply::Once));
        }
        // The user typed exactly this command. A pasted one, or one that also
        // reaches the network or publishes something, still needs an answer.
        let typed = |command: &String| ievolve_runtime::command_request(command) == *request;
        if offer.session && !self.pasted && self.command.as_ref().is_some_and(typed) {
            return Ok(Some(ApprovalReply::Once));
        }
        let details = Details::new(request, effects);
        let mut decision = Decision::new(offer.preview.cloned(), details, offer.session);
        decision.file_only = offer.file_only;
        decision.command = crate::decision::Command::parse(event);
        let (reply, answers) = mpsc::channel();
        let started = Instant::now();
        self.tx
            .send(Notice::Approval(Box::new(decision), reply))
            .map_err(|_| disconnected())?;
        // A refusal counts even if the task stops at the same time.
        let result = self.wait_for_reply(&answers, |reply| !reply.allows());
        let _ = self.tx.send(Notice::Waited(started.elapsed()));
        Ok(result)
    }
}

impl Dialog {
    /// Wait for the user. After the task was stopped, an answer only counts if
    /// it is `durable`.
    fn wait_for_reply<T>(&self, answers: &Receiver<T>, durable: fn(&T) -> bool) -> Option<T> {
        loop {
            let stopped = self.control.cancelled();
            match answers.recv_timeout(Duration::from_millis(25)) {
                Ok(answer) if durable(&answer) => return Some(answer),
                Ok(answer) => return (!self.control.cancelled()).then_some(answer),
                Err(mpsc::RecvTimeoutError::Timeout) if !stopped => {}
                Err(_) => return None,
            }
        }
    }
}

fn disconnected() -> RunError {
    RunError {
        code: "user_disconnected".into(),
    }
}

pub struct Run {
    pub pictures: Vec<ievolve_runtime::Picture>,
    pub pasted: bool,
    pub client: CloudAccess,
    pub project: PathBuf,
    pub id: String,
    pub launch: LaunchOptions,
    /// Start work on this plan, which the user has accepted.
    pub plan: Option<String>,
    /// Run this command instead of asking the model.
    pub command: Option<String>,
    pub approvals: SessionApprovals,
    pub goal: String,
    pub record: Option<PathBuf>,
}

impl Worker {
    fn spawn(
        kind: Kind,
        control: Control,
        task: impl FnOnce(Dialog) -> Result<(), String> + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let dialog = Dialog {
            plan: None,
            command: None,
            pictures: vec![],
            pasted: false,
            tx: tx.clone(),
            control: control.clone(),
        };
        let handle = thread::spawn(move || {
            let result = task(dialog);
            let _ = tx.send(Notice::End(result));
        });
        Self {
            rx,
            control,
            kind,
            handle: Some(handle),
        }
    }
    pub fn reviewing(&self) -> bool {
        matches!(self.kind, Kind::Review)
    }
    pub fn review(
        client: CloudAccess,
        project: PathBuf,
        target: ReviewTarget,
        limits: Limits,
        record: Option<PathBuf>,
    ) -> Self {
        Self::spawn(Kind::Review, Control::default(), move |dialog| {
            dialog.act(
                &client,
                &project,
                Action::Review {
                    target,
                    limits,
                    record: record.as_deref(),
                },
            )
        })
    }
    pub fn start(run: Run) -> Self {
        let control = Control::default().with_approvals(run.approvals.clone());
        let mut control = run.launch.control(control);
        if let Some(command) = &run.command {
            control = control.with_command(command.clone());
        }
        Self::spawn(Kind::Conversation, control, move |mut dialog| {
            dialog.pasted = run.pasted;
            dialog.pictures = run.pictures;
            dialog.plan = run.plan;
            dialog.command = run.command;
            let options = SessionOptions {
                id: Some(&run.id),
                record: run.record.as_deref(),
                user: Some(&dialog),
                ..run.launch.turn(dialog.plan.is_some())
            };
            dialog.act(
                &run.client,
                &run.project,
                Action::Run {
                    goal: &run.goal,
                    options,
                },
            )
        })
    }
    pub fn watch(mut subscription: ievolve_runtime::Follow) -> Self {
        Self::spawn(Kind::Watch, Control::default(), move |dialog| {
            runtime()?.block_on(async {
                let stopped = async {
                    while !dialog.control.cancelled() {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                };
                tokio::pin!(stopped);
                loop {
                    tokio::select! {
                        update=subscription.next()=>{
                            let output=update.map_err(|e|e.code)?;
                            if dialog.tx.send(Notice::Output(output,Instant::now())).is_err(){break;}
                        }
                        _=&mut stopped=>break,
                    }
                }
                Ok(())
            })
        })
    }
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "worker_failed".into())
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.control.cancel();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
impl Worker {
    /// A task that follows a script. It starts no model and no tool.
    pub(crate) fn scripted() -> Self {
        Self::spawn(Kind::Conversation, Control::default(), |dialog| {
            script(&dialog).map_err(|e| e.code)
        })
    }
}

#[cfg(test)]
fn script(dialog: &Dialog) -> Result<(), RunError> {
    let send = |event| {
        dialog
            .tx
            .send(Notice::Output(
                Update { sequence: 0, event },
                Instant::now(),
            ))
            .map_err(|_| disconnected())
    };
    let tool = |id: &str, name: &str, target: &str| {
        send(AgentEvent::ToolStarted {
            id: id.into(),
            name: name.into(),
            effects: vec![ievolve_core::Effect::Write(target.into())],
        })
    };
    send(AgentEvent::Checkpoint { message: 1 })?;
    tool("1", "edit", "购物车.js")?;
    let preview = ievolve_runtime::ReplacementPreview {
        path: "购物车.js".into(),
        before: Some("total(cart)\n".into()),
        after: "total(cart = [])\n".into(),
    };
    let offer = Offer {
        preview: Some(&preview),
        session: true,
        file_only: false,
    };
    let event = AgentEvent::ApprovalRequested {
        request: "write".into(),
        effects: vec![],
    };
    let ok = matches!(dialog.approve(&event, offer)?, Some(ApprovalReply::Once));
    send(AgentEvent::ToolFinished { id: "1".into(), ok })?;
    for i in 1..=2000 {
        // Models send parts of lines.
        send(AgentEvent::Text(format!("line {i}")))?;
        send(AgentEvent::Text(format!(" 第 {i} 行\n")))?;
        thread::sleep(Duration::from_micros(300));
    }
    tool("2", "shell", "slow")?;
    thread::sleep(Duration::from_secs(3));
    send(AgentEvent::ToolFinished {
        id: "2".into(),
        ok: true,
    })?;
    send(AgentEvent::Text("Done. 完成。".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    fn dialog(plan: Option<&str>) -> (Dialog, Receiver<Notice>) {
        let (tx, rx) = mpsc::channel();
        let dialog = Dialog {
            plan: plan.map(Into::into),
            command: None,
            pictures: vec![],
            pasted: false,
            tx,
            control: Control::default(),
        };
        (dialog, rx)
    }

    fn request(text: &str, effects: Vec<ievolve_core::Effect>) -> AgentEvent {
        AgentEvent::ApprovalRequested {
            request: text.into(),
            effects,
        }
    }

    fn asked(
        rx: &Receiver<Notice>,
    ) -> Result<(Box<Decision>, Sender<ApprovalReply>), Box<dyn std::error::Error>> {
        match rx.recv_timeout(Duration::from_secs(3))? {
            Notice::Approval(decision, reply) => Ok((decision, reply)),
            _ => Err("no approval".into()),
        }
    }

    #[test]
    fn replacement_preview_lives_only_with_the_new_reply_channel() -> Outcome {
        let (dialog, rx) = dialog(None);
        let pending = thread::spawn(move || {
            let event = request("write", vec![]);
            let preview = ievolve_runtime::ReplacementPreview {
                path: "cart.js".into(),
                before: Some(String::new()),
                after: "hello".into(),
            };
            let offer = Offer {
                preview: Some(&preview),
                session: true,
                file_only: false,
            };
            let refused = dialog.approve(&event, offer)?;
            Ok::<_, RunError>((refused, dialog.approve(&event, Offer::default())?))
        });
        let (decision, reply) = asked(&rx)?;
        let file = decision.file.as_ref().ok_or("missing preview")?;
        assert!(
            file.path == "cart.js" && file.before.as_deref() == Some("") && file.after == "hello"
        );
        // Enter alone allows only what can be allowed for the session.
        assert_eq!((decision.choices().len(), decision.selected), (4, 0));
        reply.send(ApprovalReply::Refuse(None))?;
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(3))?,
            Notice::Waited(_)
        ));
        let (decision, next) = asked(&rx)?;
        assert!(decision.file.is_none());
        assert_eq!((decision.choices().len(), decision.selected), (3, 1));
        assert!(reply.send(ApprovalReply::Once).is_err());
        drop(next);
        let answers = pending.join().map_err(|_| "worker")??;
        assert_eq!(answers, (Some(ApprovalReply::Refuse(None)), None));
        Ok(())
    }

    #[test]
    fn only_a_decision_approves_and_stopping_keeps_a_refusal() -> Outcome {
        use ApprovalReply::*;
        for (answer, stopped, expected) in [
            (Some(Once), false, Some(Once)),
            (Some(Session), false, Some(Session)),
            (Some(Refuse(None)), true, Some(Refuse(None))),
            (Some(Stop), true, Some(Stop)),
            // Permission from before the stop is worth nothing.
            (Some(Once), true, None),
            (None, true, None),
        ] {
            let (dialog, rx) = dialog(None);
            let control = dialog.control.clone();
            let job = thread::spawn(move || {
                let event = request("write", vec![]);
                assert_eq!(dialog.answer(&event)?, None);
                dialog.approve(&event, Offer::default())
            });
            let (_, reply) = asked(&rx)?;
            if stopped {
                control.cancel();
            }
            // The task may have ended already.
            if let Some(answer) = answer {
                let durable = !answer.allows();
                assert!(reply.send(answer).is_ok() || durable || stopped);
            }
            let result = job.join().map_err(|_| "worker")??;
            assert!(result == expected || (stopped && result.is_none()));
        }
        Ok(())
    }

    #[test]
    fn an_accepted_plan_starts_without_a_second_question() -> Outcome {
        let plan = "1. Fix the cart";
        let (accepted, rx) = dialog(Some(plan));
        let event = request(&ievolve_runtime::plan_request(plan), vec![]);
        let reply = accepted.approve(&event, Offer::default())?;
        assert_eq!(reply, Some(ApprovalReply::Once));
        assert!(rx.try_recv().is_err());
        // Another plan, a command and an edit still need a decision.
        for event in [
            request(&ievolve_runtime::plan_request("1. Remove the cart"), vec![]),
            request(
                &ievolve_runtime::plan_request(plan),
                vec![ievolve_core::Effect::Unknown],
            ),
            request(plan, vec![]),
        ] {
            let (dialog, rx) = dialog(Some(plan));
            let job = thread::spawn(move || dialog.approve(&event, Offer::default()));
            drop(asked(&rx)?);
            assert_eq!(job.join().map_err(|_| "worker")??, None);
        }
        Ok(())
    }

    #[test]
    fn a_typed_command_is_its_own_approval_but_a_pasted_one_is_not() -> Outcome {
        let command = "npm test";
        let event = |command| request(&ievolve_runtime::command_request(command), vec![]);
        let offer = |session| Offer {
            session,
            ..Offer::default()
        };
        let typed = |pasted| {
            let (mut dialog, rx) = dialog(None);
            dialog.command = Some(command.into());
            dialog.pasted = pasted;
            (dialog, rx)
        };
        let (dialog, rx) = typed(false);
        let reply = dialog.approve(&event(command), offer(true))?;
        assert_eq!(reply, Some(ApprovalReply::Once));
        assert!(rx.try_recv().is_err());
        for (pasted, name, session) in [
            (true, command, true),
            (false, "npm test; rm -r .", true),
            // For example, a request for network access.
            (false, command, false),
        ] {
            let (dialog, rx) = typed(pasted);
            let event = event(name);
            let job = thread::spawn(move || dialog.approve(&event, offer(session)));
            drop(asked(&rx)?);
            assert_eq!(job.join().map_err(|_| "worker")??, None);
        }
        Ok(())
    }

    #[test]
    fn an_answer_to_a_question_is_only_text() -> Outcome {
        let (dialog, rx) = dialog(None);
        let job = thread::spawn(move || {
            let event = AgentEvent::Question {
                question: "Which?".into(),
                options: vec!["yes".into()],
            };
            Ok::<_, RunError>((
                dialog.approve(&event, Offer::default())?,
                dialog.answer(&event)?,
            ))
        });
        let Notice::Question(options, reply) = rx.recv_timeout(Duration::from_secs(3))? else {
            return Err("no question".into());
        };
        assert_eq!(options, ["yes"]);
        reply.send("yes".into())?;
        let answers = job.join().map_err(|_| "worker")??;
        assert_eq!(answers, (None, Some("yes".into())));
        Ok(())
    }
}
