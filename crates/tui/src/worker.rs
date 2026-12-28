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
    Command(ievolve_runtime::CommandUpdate),
    Phase(ievolve_runtime::Phase),
    Output(Update, Instant),
    Waited(Duration),
    Prompt {
        approval: bool,
        preview: Option<ievolve_runtime::ReplacementPreview>,
        details: crate::decision::Details,
        command: Option<crate::decision::Command>,
        reply: Sender<String>,
    },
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
    fn command(&self, update: ievolve_runtime::CommandUpdate) {
        let _ = self.tx.send(Notice::Command(update));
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
        if !matches!(event, AgentEvent::Question { .. }) {
            return Ok(None);
        }
        self.ask(event, Default::default(), None)
    }
    // The prompt still reads a typed word. The list with every choice follows.
    fn approve(
        &self,
        event: &AgentEvent,
        offer: Offer<'_>,
    ) -> Result<Option<ApprovalReply>, RunError> {
        let AgentEvent::ApprovalRequested { request, effects } = event else {
            return Ok(None);
        };
        let details = crate::decision::Details::new(request, effects);
        let answer = self.ask(event, details, Some(offer))?;
        Ok(answer.map(|text| ApprovalReply::typed(&text)))
    }
}

impl Dialog {
    fn ask(
        &self,
        event: &AgentEvent,
        details: crate::decision::Details,
        approval: Option<Offer<'_>>,
    ) -> Result<Option<String>, RunError> {
        let (reply, rx) = mpsc::channel();
        let started = Instant::now();
        self.tx
            .send(Notice::Prompt {
                details,
                command: crate::decision::Command::parse(event),
                approval: approval.is_some(),
                reply,
                preview: approval.and_then(|offer| offer.preview.cloned()),
            })
            .map_err(|_| disconnected())?;
        let result = self.wait_for_reply(rx);
        if approval.is_some() {
            let _ = self.tx.send(Notice::Waited(started.elapsed()));
        }
        result
    }

    fn wait_for_reply(&self, rx: Receiver<String>) -> Result<Option<String>, RunError> {
        while !self.control.cancelled() {
            match rx.recv_timeout(Duration::from_millis(25)) {
                Ok(_) if self.control.cancelled() => break,
                Ok(s) => return Ok(Some(s)),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        Ok(None)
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
    pub approve_plan: bool,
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
        let control = run.launch.control(control);
        Self::spawn(Kind::Conversation, control, move |mut dialog| {
            dialog.pasted = run.pasted;
            dialog.pictures = run.pictures;
            let options = SessionOptions {
                id: Some(&run.id),
                record: run.record.as_deref(),
                user: Some(&dialog),
                ..run.launch.turn(run.approve_plan)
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
        session: false,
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
    #[test]
    fn replacement_preview_lives_only_with_the_new_reply_channel()
    -> Result<(), Box<dyn std::error::Error>> {
        let (tx, rx) = mpsc::channel();
        let dialog = Dialog {
            pictures: vec![],
            pasted: false,
            tx,
            control: Control::default(),
        };
        let pending = thread::spawn(move || {
            let event = AgentEvent::ApprovalRequested {
                request: "write".into(),
                effects: vec![],
            };
            let preview = ievolve_runtime::ReplacementPreview {
                path: "cart.js".into(),
                before: Some(String::new()),
                after: "hello".into(),
            };
            let offer = Offer {
                preview: Some(&preview),
                session: false,
            };
            let refused = dialog.approve(&event, offer)?;
            Ok::<_, RunError>((refused, dialog.approve(&event, Offer::default())?))
        });
        let Notice::Prompt {
            preview: Some(file),
            reply,
            ..
        } = rx.recv_timeout(Duration::from_secs(3))?
        else {
            return Err("missing preview".into());
        };
        assert!(
            file.path == "cart.js" && file.before.as_deref() == Some("") && file.after == "hello"
        );
        reply.send("no".into())?;
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(3))?,
            Notice::Waited(_)
        ));
        let Notice::Prompt {
            preview: None,
            reply: next,
            ..
        } = rx.recv_timeout(Duration::from_secs(3))?
        else {
            return Err("stale preview".into());
        };
        assert!(reply.send("yes".into()).is_err());
        drop(next);
        let answers = pending.join().map_err(|_| "worker")??;
        assert_eq!(answers, (Some(ApprovalReply::Refuse(None)), None));
        Ok(())
    }
    #[test]
    fn only_a_fresh_response_can_approve_and_escape_releases_a_waiting_tool()
    -> Result<(), Box<dyn std::error::Error>> {
        let refused = || Some(ApprovalReply::Refuse(None));
        for (answer, expected) in [
            (Some("yes"), Some(ApprovalReply::Once)),
            (Some(" yes "), refused()),
            (Some("yes "), refused()),
            (Some("YES"), refused()),
            (Some(""), refused()),
            (
                Some("no reason"),
                Some(ApprovalReply::Refuse(Some("reason".into()))),
            ),
            (None, None),
        ] {
            let (tx, rx) = mpsc::channel();
            let control = Control::default();
            let dialog = Dialog {
                pictures: vec![],
                pasted: false,
                tx,
                control: control.clone(),
            };
            let job = thread::spawn(move || {
                let event = AgentEvent::ApprovalRequested {
                    request: "write".into(),
                    effects: vec![],
                };
                assert_eq!(dialog.answer(&event)?, None);
                dialog.approve(&event, Offer::default())
            });
            let Notice::Prompt {
                approval: true,
                preview: None,
                reply,
                ..
            } = rx.recv_timeout(Duration::from_secs(3))?
            else {
                return Err("prompt".into());
            };
            match answer {
                Some(s) => reply.send(s.into())?,
                None => control.cancel(),
            }
            assert_eq!(job.join().map_err(|_| "worker")??, expected);
        }
        Ok(())
    }
}
