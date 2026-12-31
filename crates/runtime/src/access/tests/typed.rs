//! Commands that the user types with `!`.
use super::*;
use crate::{Action, ApprovalReply, Control, Offer, PermissionMode, User, Writes};
use ievolve_core::{AgentEvent, RunError, Verdict};
use serde_json::json;

/// Allows everything and remembers the commands.
#[derive(Default)]
struct Person(Mutex<Vec<(String, bool)>>);

impl User for Person {
    fn interactive(&self) -> bool {
        true
    }
    fn answer(&self, _: &AgentEvent) -> std::result::Result<Option<String>, RunError> {
        Ok(None)
    }
    fn approve(
        &self,
        event: &AgentEvent,
        offer: Offer<'_>,
    ) -> std::result::Result<Option<ApprovalReply>, RunError> {
        if let AgentEvent::ApprovalRequested { request, .. } = event
            && request.starts_with("shell ")
            && let Ok(mut seen) = self.0.lock()
        {
            seen.push((request.clone(), offer.session));
        }
        Ok(Some(ApprovalReply::Once))
    }
}

struct Trial {
    _temp: tempfile::TempDir,
    project: PathBuf,
    access: CloudAccess,
    server: MockServer,
    person: Person,
    id: Option<String>,
}

impl Trial {
    async fn new() -> Result<Self> {
        let temp = tempfile::tempdir()?;
        let project = temp.path().join("project");
        fs::create_dir(&project)?;
        fs::write(project.join("cart.js"), "let total = 0;\n")?;
        let server = MockServer::start().await;
        let vault = Arc::new(FakeStore::default());
        vault.save(NAME, &FAKE.into())?;
        let access = temporary(temp.path(), &server, vault);
        let text = json!([{"type":"output_text","text":"Done"}]);
        let message = json!([{"type":"message","role":"assistant","content":text}]);
        Mock::given(method("POST"))
            .respond_with(answer_with_calls(message))
            .mount(&server)
            .await;
        Ok(Self {
            _temp: temp,
            project,
            access,
            server,
            person: Person::default(),
            id: None,
        })
    }

    async fn send(
        &mut self,
        mode: PermissionMode,
        plan: bool,
        text: &str,
    ) -> Result<Vec<AgentEvent>> {
        let id = self.id.clone();
        let mut control = Control::default();
        if let Some(command) = text.strip_prefix('!') {
            control = control.with_command(command.into());
        }
        let options = crate::SessionOptions {
            id: id.as_deref(),
            mode,
            plan,
            writes: Writes::Project { denied: vec![] },
            user: Some(&self.person),
            ..crate::LaunchOptions::default().turn(false)
        };
        let action = Action::Run {
            goal: text,
            options,
        };
        let mut events = Vec::new();
        self.access
            .act_controlled(&self.project, action, control, |update| {
                if let AgentEvent::Session { id } = &update.event {
                    self.id = Some(id.clone());
                }
                events.push(update.event);
                Ok(())
            })
            .await
            .map_err(|error| error.code)?;
        Ok(events)
    }

    async fn requests(&self) -> Result<Vec<serde_json::Value>> {
        let sent = self.server.received_requests().await.ok_or("requests")?;
        let parse = |r: &wiremock::Request| serde_json::from_slice(&r.body);
        Ok(sent
            .iter()
            .map(parse)
            .collect::<std::result::Result<_, _>>()?)
    }
}

fn finished(events: &[AgentEvent]) -> Vec<bool> {
    let ok = |event: &AgentEvent| match event {
        AgentEvent::ToolFinished { ok, .. } => Some(*ok),
        _ => None,
    };
    events.iter().filter_map(ok).collect()
}

#[tokio::test]
async fn a_typed_command_needs_consent_and_keeps_read_only_mode() -> Result {
    let mut trial = Trial::new().await?;
    let refused = trial.send(PermissionMode::Auto, false, "!ls").await;
    assert_eq!(
        refused.err().map(|e| e.to_string()).as_deref(),
        Some("project_consent_required")
    );
    trial.access.set(&trial.project, true)?;
    let events = trial
        .send(PermissionMode::ReadOnly, false, "!rm cart.js")
        .await?;
    assert_eq!(finished(&events), [false]);
    assert!(trial.project.join("cart.js").exists());
    // There was no model, so there is no reply and no cost.
    assert!(!events.iter().any(|event| matches!(
        event,
        AgentEvent::Text(_) | AgentEvent::Usage { .. } | AgentEvent::Summary { .. }
    )));
    let reason =
        AgentEvent::Notice("Only file reads are available. The command was not run.".into());
    assert!(events.contains(&reason));
    assert!(trial.requests().await?.is_empty());
    // The next message carries the command and what came of it.
    trial.send(PermissionMode::ReadOnly, false, "Why?").await?;
    let sent = trial.requests().await?;
    assert_eq!(sent.len(), 1);
    let input = sent[0]["input"].as_array().ok_or("input")?;
    let find = |kind: &str| input.iter().find(|item| item["type"] == kind);
    let call = find("function_call").ok_or("call")?;
    let output = find("function_call_output").ok_or("output")?;
    assert!(
        call["arguments"]
            .as_str()
            .is_some_and(|a| a.contains("rm cart.js"))
    );
    assert_eq!(call["call_id"], output["call_id"]);
    assert!(output.to_string().contains("The command was not run."));
    assert!(!events.contains(&AgentEvent::Notice(crate::typed::RAN.into())));
    Ok(())
}

#[tokio::test]
#[ignore = "requires the local command runner"]
async fn a_typed_command_runs_locally_with_the_current_permissions() -> Result {
    let mut trial = Trial::new().await?;
    trial.access.set(&trial.project, true)?;
    let command = "echo 'let total = 1;' > cart.js";
    let typed = format!("!{command}");
    // A plan never changes files.
    let events = trial.send(PermissionMode::Auto, true, &typed).await?;
    assert_eq!(finished(&events), [true]);
    let path = trial.project.join("cart.js");
    assert_eq!(fs::read_to_string(&path)?, "let total = 0;\n");
    let id = trial.id.clone().ok_or("session")?;
    assert_eq!(
        trial.access.plan_state(&trial.project, &id)?,
        crate::PlanState::Drafting
    );
    trial.access.leave_plan(&trial.project, &id)?;
    let events = trial.send(PermissionMode::Ask, false, &typed).await?;
    let asked = trial.person.0.lock().map_err(|_| "lock")?.clone();
    assert_eq!(asked[0], (crate::command_request(command), true));
    assert_eq!(fs::read_to_string(&path)?, "let total = 1;\n");
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Summary { verdict: Verdict::NotVerified, changed, .. } if changed.len() == 1
    )));
    // Prove the new boundary with a disposable sibling file. Even when
    // staged writes are discarded a process can read another absolute path.
    let fixture = trial._temp.path().join("outside");
    fs::write(&fixture, "fixture")?;
    let local = format!("!grep -qx fixture '{}'", fixture.display());
    let events = trial.send(PermissionMode::Auto, false, &local).await?;
    assert_eq!(finished(&events), [true]);
    // Publishing needs a decision even if the user typed it.
    let before = trial.person.0.lock().map_err(|_| "lock")?.len();
    trial
        .send(PermissionMode::Auto, false, "!git push origin main")
        .await?;
    let asked = trial.person.0.lock().map_err(|_| "lock")?.clone();
    assert!(asked.len() == before + 1 && !asked[before].1);
    assert!(trial.requests().await?.is_empty());
    Ok(())
}
