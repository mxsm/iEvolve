use super::*;
use crate::{
    PermissionMode::{self, Ask, Auto, ReadOnly},
    capture::RunLog,
    interaction::{Channel, Prompt},
    terminal::{Commands, Gate},
};
use ievolve_core::{AgentEvent, Effect, Tool, ToolCall, ToolOutput};
use ievolve_supervisor::Session;
use serde_json::{Value, json, value::to_raw_value};
use tokio::sync::mpsc::UnboundedReceiver;

struct Terminal {
    tools: Vec<Arc<dyn Tool>>,
    prompts: UnboundedReceiver<Prompt>,
    log: RunLog,
}

enum Expected {
    NoPrompt,
    Prompt(Option<&'static str>),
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
        let gate = Gate {
            commands: Arc::new(Commands::new(&project, log.clone())?),
            channel,
            mode,
            plan,
            available: available.map(Into::into).unwrap_or_default(),
        };
        Ok(Self {
            tools: ievolve_tools::terminal(Arc::new(gate))?,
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
                        prompt.reply.send(answer.map(str::to_owned)).map_err(|_| "unread approval")?;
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
async fn each_action_needs_approval_and_refusal_blocks_the_other_tool_on_resume() -> Result {
    let dir = tempfile::tempdir()?;
    let vault = Arc::new(FakeStore::default());
    let mut terminal = Terminal::open(dir.path(), vault.clone(), None, Ask, false, Some(true))?;
    let read = json!({"action":"read","id":"absent","input":""});
    // A missing process lets the offline test distinguish dispatch from denial.
    let answer = terminal
        .invoke("first", read.clone(), Expected::Prompt(Some("yes")))
        .await?;
    assert!(!answer.ok && answer.output.contains("Unknown or finished process"));
    let answer = terminal
        .invoke("second", read, Expected::Prompt(Some("no")))
        .await?;
    assert!(!answer.ok && answer.output.contains("not approved"));
    let id = terminal.session()?.id().to_owned();
    drop(terminal);
    let mut reopened = Terminal::open(dir.path(), vault, Some(&id), Auto, false, Some(true))?;
    assert_eq!(reopened.session()?.refusals(), [Effect::Unknown]);
    let blocked = reopened
        .invoke("shell", shell("printf blocked"), Expected::NoPrompt)
        .await?;
    assert!(!blocked.ok && blocked.output.contains("refused"));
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
