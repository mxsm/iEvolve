use super::*;
use crate::{
    ApprovalReply::{self, Once, Refuse, Session as ForSession},
    PermissionMode::{self, Ask, Auto, ReadOnly},
    capture::RunLog,
    interaction::{Channel, Prompt, Reply},
    terminal::{Commands, Confirm, Gate},
};
use ievolve_core::{AgentEvent, Effect, Tool, ToolCall, ToolOutput};
use ievolve_supervisor::Session;
use serde_json::{Value, json, value::to_raw_value};
use tokio::sync::mpsc::UnboundedReceiver;

struct Terminal {
    gate: Arc<Gate>,
    tools: Vec<Arc<dyn Tool>>,
    prompts: UnboundedReceiver<Prompt>,
    log: RunLog,
}

enum Expected {
    NoPrompt,
    Prompt(Option<ApprovalReply>),
}

impl Terminal {
    fn open(
        dir: &Path,
        vault: Arc<FakeStore>,
        id: Option<&str>,
        mode: PermissionMode,
        plan: bool,
        available: Option<bool>,
    ) -> Result<Self> {
        let project = dir.join("project");
        fs::create_dir_all(&project)?;
        vault.save(NAME, &FAKE.into())?;
        let mut session = Session::open(&dir.join("state"), &*vault, id)?;
        if plan {
            session.start_plan()?;
        }
        let log = RunLog {
            session: Arc::new(Mutex::new(session)),
            vault,
            example: None,
        };
        let (channel, prompts) = Channel::new();
        let gate = Arc::new(Gate {
            commands: Arc::new(Commands::new(&project, log.clone())?),
            channel,
            mode,
            plan,
            available: available.map(Into::into).unwrap_or_default(),
        });
        Ok(Self {
            tools: ievolve_tools::terminal(gate.clone())?,
            gate,
            prompts,
            log,
        })
    }

    fn session(&self) -> Result<std::sync::MutexGuard<'_, Session>> {
        self.log.session.lock().map_err(|_| "session lock".into())
    }

    async fn invoke(
        &mut self,
        id: &str,
        args: Value,
        mut expected: Expected,
    ) -> Result<ToolOutput> {
        let tool = &self.tools[usize::from(args.get("action").is_some())];
        let call = ToolCall {
            call_id: id.into(),
            name: tool.spec().name.clone(),
            arguments: to_raw_value(&args)?,
        };
        let mut result = tool.run(&call);
        tokio::time::timeout(Duration::from_secs(40), async {
            loop {
                tokio::select! {
                    output = &mut result => {
                        assert!(matches!(expected, Expected::NoPrompt), "approval was skipped");
                        return Ok(output?);
                    }
                    Some(prompt) = self.prompts.recv() => {
                        let Expected::Prompt(answer) = expected else {
                            panic!("unexpected approval");
                        };
                        let AgentEvent::ApprovalRequested { request, effects } = prompt.event else {
                            panic!("expected an approval");
                        };
                        assert!(request.contains(&call.name) && request.contains(call.arguments.get()));
                        assert_eq!(effects, [Effect::Unknown]);
                        expected = Expected::NoPrompt;
                        prompt.reply.send(answer.map_or(Reply::Nothing, Reply::Decision)).map_err(|_| "unread approval")?;
                    }
                }
            }
        }).await?
    }
}

fn shell(command: &str) -> Value {
    json!({"command": command, "background": false})
}

#[tokio::test]
async fn unavailable_sandbox_or_read_only_mode_blocks_dispatch_before_approval() -> Result {
    for (mode, available) in [(Auto, false), (Ask, false), (ReadOnly, true)] {
        for plan in [false, true] {
            let dir = tempfile::tempdir()?;
            let mut terminal = Terminal::open(
                dir.path(),
                Arc::default(),
                None,
                mode,
                plan,
                Some(available),
            )?;
            let result = terminal
                .invoke(
                    "blocked",
                    shell("echo changed > sample"),
                    Expected::NoPrompt,
                )
                .await?;
            assert!(!result.ok && result.output.contains("not run"));
            assert!(!dir.path().join("project/sample").exists());
            let session = terminal.session()?;
            assert!(session.refusals().is_empty());
            assert!(session.pending_command().is_none());
        }
    }
    Ok(())
}

#[tokio::test]
async fn sensitive_arguments_never_reach_the_approval_channel() -> Result {
    let dir = tempfile::tempdir()?;
    let mut terminal = Terminal::open(dir.path(), Arc::default(), None, Ask, false, Some(true))?;
    let error = terminal
        .invoke(
            "sensitive",
            shell(&format!("printf {FAKE}")),
            Expected::NoPrompt,
        )
        .await
        .err()
        .ok_or("sensitive command accepted")?;
    assert_eq!(
        error
            .downcast_ref::<ievolve_core::RunError>()
            .map(|e| e.code.as_str()),
        Some("sensitive_command")
    );
    assert!(!error.to_string().contains(FAKE));
    Ok(())
}

#[tokio::test]
async fn explicit_git_mutations_need_their_own_approval_even_in_auto() -> Result {
    let dir = tempfile::tempdir()?;
    let mut terminal = Terminal::open(dir.path(), Arc::default(), None, Auto, false, Some(true))?;
    for (id, command) in [
        ("first", "git commit -m demo"),
        ("second", "git push origin topic"),
    ] {
        let answer = terminal
            .invoke(id, shell(command), Expected::Prompt(None))
            .await?;
        assert!(!answer.ok && answer.output.contains("not approved"));
    }
    Ok(())
}

#[tokio::test]
async fn missing_user_does_not_authorize_or_record_a_refusal() -> Result {
    let dir = tempfile::tempdir()?;
    let mut terminal = Terminal::open(dir.path(), Arc::default(), None, Ask, false, Some(true))?;
    let answer = terminal
        .invoke("absent", shell("printf no"), Expected::Prompt(None))
        .await?;
    assert!(!answer.ok && answer.output.contains("not approved"));
    let session = terminal.session()?;
    assert!(session.refusals().is_empty());
    assert!(
        ievolve_store::Store::observe(
            &dir.path().join("state"),
            &*terminal.log.vault,
            session.id()
        )?
        .is_empty()
    );
    Ok(())
}

#[tokio::test]
async fn a_refusal_covers_one_command_and_later_ones_ask_even_in_auto() -> Result {
    let dir = tempfile::tempdir()?;
    let vault = Arc::new(FakeStore::default());
    let mut terminal = Terminal::open(dir.path(), vault.clone(), None, Ask, false, Some(true))?;
    let read = |id: &str| json!({"action":"read","id":id,"input":""});
    // A missing process lets the offline test distinguish dispatch from denial.
    let answer = terminal
        .invoke("first", read("absent"), Expected::Prompt(Some(Once)))
        .await?;
    assert!(!answer.ok && answer.output.contains("Unknown or finished process"));
    let answer = terminal
        .invoke(
            "second",
            read("absent"),
            Expected::Prompt(Some(Refuse(None))),
        )
        .await?;
    assert!(!answer.ok && answer.output.contains("not approved"));
    let answer = terminal
        .invoke("repeat", read("absent"), Expected::NoPrompt)
        .await?;
    assert!(!answer.ok && answer.output.contains("declined this exact command"));
    let answer = terminal
        .invoke("other", read("another"), Expected::Prompt(Some(Once)))
        .await?;
    assert!(answer.output.contains("Unknown or finished process"));
    let id = terminal.session()?.id().to_owned();
    drop(terminal);
    let mut reopened = Terminal::open(dir.path(), vault, Some(&id), Auto, false, Some(true))?;
    assert_eq!(reopened.session()?.declined(), [Effect::Unknown]);
    assert!(reopened.session()?.refusals().is_empty());
    for (id, process) in [("auto", "absent"), ("again", "absent")] {
        let answer = reopened
            .invoke(id, read(process), Expected::Prompt(Some(ForSession)))
            .await?;
        assert!(answer.output.contains("Unknown or finished process"));
    }
    Ok(())
}

#[tokio::test]
async fn a_session_that_refused_all_commands_keeps_refusing_them() -> Result {
    let dir = tempfile::tempdir()?;
    let mut terminal = Terminal::open(dir.path(), Arc::default(), None, Auto, false, Some(true))?;
    terminal.session()?.refuse(&[Effect::Unknown])?;
    let blocked = terminal
        .invoke("shell", shell("printf blocked"), Expected::NoPrompt)
        .await?;
    assert!(!blocked.ok && blocked.output.contains("refused"));
    Ok(())
}

#[test]
fn a_session_approval_matches_the_exact_command_until_something_changes() -> Result {
    let dir = tempfile::tempdir()?;
    let terminal = Terminal::open(dir.path(), Arc::default(), None, Ask, false, Some(true))?;
    let (gate, mut prompts) = (terminal.gate.clone(), terminal.prompts);
    // Return whether the command was allowed and whether the prompt offered to
    // remember it. Nothing means that no prompt appeared.
    let mut ask = |command: &str, confirm, reply| -> Result<(bool, Option<bool>)> {
        let call = ToolCall {
            call_id: "check".into(),
            name: "shell".into(),
            arguments: to_raw_value(&shell(command))?,
        };
        let gate = gate.clone();
        let worker = std::thread::spawn(move || gate.authorize(&call, confirm));
        let mut offered = None;
        while !worker.is_finished() {
            if let Ok(prompt) = prompts.try_recv() {
                offered = Some(prompt.scope == crate::interaction::ApprovalScope::Session);
                let _ = prompt
                    .reply
                    .send(Reply::Decision(ApprovalReply::clone(&reply)));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let blocked = worker.join().map_err(|_| "worker")??;
        Ok((blocked.is_none(), offered))
    };
    const TEST: &str = "npm test";
    const REMEMBER: Option<bool> = Some(true);
    const THIS_TIME: Option<bool> = Some(false);
    let same = Confirm::Session;
    assert_eq!(ask(TEST, same, ForSession)?, (true, REMEMBER));
    assert_eq!(ask(TEST, same, Refuse(None))?, (true, None));
    for other in ["npm  test", "cd web && npm test", "npm test && npm run x"] {
        for _ in 0..2 {
            assert_eq!(ask(other, same, Once)?, (true, REMEMBER));
        }
    }
    // Network access and Git publication never last longer than one action.
    for _ in 0..2 {
        assert_eq!(ask(TEST, Confirm::Always, ForSession)?, (true, THIS_TIME));
    }
    let approvals = &gate.commands.control.approvals;
    approvals.begin("resumed", Ask, false);
    assert_eq!(ask(TEST, same, ForSession)?, (true, REMEMBER));
    let test = crate::Allowed::Command(TEST.into());
    assert_eq!(approvals.list(), std::slice::from_ref(&test));
    approvals.revoke(&test);
    assert!(approvals.list().is_empty());
    assert_eq!(ask(TEST, same, ForSession)?, (true, REMEMBER));
    assert_eq!(ask("rm x", same, Refuse(None))?, (false, REMEMBER));
    for _ in 0..2 {
        assert_eq!(ask(TEST, same, ForSession)?, (true, THIS_TIME));
    }
    // Stopping records nothing.
    assert_eq!(ask("ls", same, ApprovalReply::Stop)?, (false, THIS_TIME));
    assert_eq!(ask("ls", same, Once)?, (true, THIS_TIME));
    Ok(())
}

#[tokio::test]
#[ignore = "requires the live command sandbox and a local process helper"]
async fn automatic_plan_commands_can_read_but_cannot_change_the_project() -> Result {
    let dir = tempfile::tempdir()?;
    let mut terminal = Terminal::open(dir.path(), Arc::default(), None, Auto, true, None)?;
    let file = dir.path().join("project/sample");
    fs::write(&file, "original")?;
    let write = terminal
        .invoke(
            "write",
            shell("printf changed > sample"),
            Expected::NoPrompt,
        )
        .await?;
    let result: Value = serde_json::from_str(&write.output)?;
    assert!(!write.ok && result["exit"].as_i64().is_some_and(|code| code != 0));
    assert_eq!(fs::read_to_string(file)?, "original");
    let read = terminal
        .invoke("read", shell("cat sample"), Expected::NoPrompt)
        .await?;
    assert!(read.ok);
    assert_eq!(
        serde_json::from_str::<Value>(&read.output)?,
        json!({"exit":0,"output":"original"})
    );
    assert!(terminal.session()?.in_plan());
    Ok(())
}
