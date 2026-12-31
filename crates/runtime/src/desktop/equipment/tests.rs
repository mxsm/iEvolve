use super::*;
use crate::desktop::{Action, Prompts, test_client};
use std::{
    fs,
    time::{Duration, Instant},
};
type Test = std::result::Result<(), Box<dyn std::error::Error>>;

const CONFIG: &str = r#"{ "mcpServers" : { "cart":{"command":"python3","args":["-I","server.py"],"env":["CART_FLAG"]} }, "unrelated": 1.00 }"#;

fn run(desktop: &Desktop, project: &str, revision: &str, change: ToolChange) -> ActionResult {
    desktop.act(Action::ManageTools {
        project: project.into(),
        revision: revision.into(),
        change,
    })
}
fn review(
    desktop: &Desktop,
    project: &str,
    change: ToolChange,
    allow: bool,
    during: impl FnOnce(),
) -> std::result::Result<ActionResult, Box<dyn std::error::Error>> {
    let current = desktop.equipment(project)?.data;
    let client = desktop.clone();
    let id = project.to_string();
    let task = std::thread::spawn(move || run(&client, &id, &current.revision, change));
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(8) && !task.is_finished() {
        if let Some(req) = desktop.knowledge_review(project)?.data {
            assert!(!req.facts.is_empty());
            during();
            assert!(matches!(
                desktop
                    .tasks
                    .prompts
                    .approve(&req.session, &req.id, "wrong", true),
                ActionResult::Stale
            ));
            assert!(matches!(
                desktop
                    .tasks
                    .prompts
                    .approve(&req.session, &req.id, &req.digest, allow),
                ActionResult::Done { .. }
            ));
            return task.join().map_err(|_| "review panicked".into());
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    Err("management review missing".into())
}

#[test]
fn a_trial_shows_the_selected_destination_and_invalidates_an_old_cap() -> Test {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("shop");
    fs::create_dir(&path)?;
    let provider = crate::NativeProvider::DeepSeek;
    let access =
        test_client(temp.path()).with_model(provider.select(provider.default_model(), None)?);
    let project = access.remember_project(&path)?;
    let mut desktop = Desktop::new(access);
    desktop.tasks.max_micros = Some(120_000);
    let before = desktop.equipment(&project)?.data;
    let trial = before.trial.ok_or("missing trial")?;
    assert_eq!(trial.host.as_deref(), Some("api.deepseek.com"));
    assert_eq!(trial.max_micros, 120_000);
    assert_eq!(u64::from(trial.tokens), crate::DEFAULT_LIMITS.tokens);
    desktop.tasks.max_micros = Some(u32::MAX);
    let after = desktop.equipment(&project)?.data;
    assert_eq!(
        u64::from(after.trial.ok_or("missing updated trial")?.max_micros),
        crate::DEFAULT_LIMITS.usd_micros
    );
    assert_ne!(before.revision, after.revision);
    assert!(matches!(
        run(
            &desktop,
            &project,
            &before.revision,
            ToolChange::Trial {
                who: ExecutorId::Native
            }
        ),
        ActionResult::Stale
    ));
    Ok(())
}

#[test]
fn registration_preserves_bytes_and_never_starts_or_approves_a_server() -> Test {
    let temp = tempfile::tempdir()?;
    let access = test_client(temp.path());
    let path = temp.path().join("shop");
    fs::create_dir(&path)?;
    let file = path.join(".mcp.json");
    fs::write(&file, CONFIG)?;
    let project = access.remember_project(&path)?;
    let desktop = Desktop::new(access.clone()).with_prompts(Prompts::default());
    let before = desktop.equipment(&project)?.data;
    assert_eq!(before.servers[0].requested, ["CART_FLAG"]);
    assert!(before.servers[0].command.contains("server.py"));
    assert_eq!(before.servers[0].status, McpState::Pending);
    assert!(matches!(
        run(
            &desktop,
            &project,
            &before.revision,
            ToolChange::Discover {
                name: "cart".into()
            }
        ),
        ActionResult::Refused { .. }
    ));
    let add = || ToolChange::RegisterLocal {
        name: "demo".into(),
        command: "python3".into(),
        args: vec!["-I".into(), "server.py".into()],
        env: vec![],
    };
    assert!(matches!(
        review(&desktop, &project, add(), false, || {})?,
        ActionResult::Refused { .. }
    ));
    assert_eq!(fs::read_to_string(&file)?, CONFIG);
    assert!(matches!(
        review(&desktop, &project, add(), true, || {})?,
        ActionResult::Done { .. }
    ));
    let body = fs::read_to_string(&file)?;
    assert!(body.ends_with(CONFIG.split_once("{ \"cart\"").ok_or("fixture")?.1));
    assert!(body.contains("\"demo\""));
    assert_eq!(access.consent.mcp_grants(&path)?, b"{}");
    assert!(matches!(
        run(&desktop, &project, &before.revision, add()),
        ActionResult::Stale
    ));
    let revision = desktop.equipment(&project)?.data.revision;
    assert!(matches!(
        run(&desktop, &project, &revision, add()),
        ActionResult::Refused { .. }
    ));
    let changed = review(
        &desktop,
        &project,
        ToolChange::ReviewServer {
            name: "cart".into(),
            env: vec![],
        },
        true,
        || assert!(fs::write(&file, CONFIG.replace("python3", "other")).is_ok()),
    )?;
    assert!(!matches!(changed, ActionResult::Done { .. }));
    assert_eq!(access.consent.mcp_grants(&path)?, b"{}");
    Ok(())
}

#[test]
fn secrets_and_invalid_settings_cannot_be_approved_or_overwritten() -> Test {
    let temp = tempfile::tempdir()?;
    let access = test_client(temp.path());
    let path = temp.path().join("shop");
    fs::create_dir(&path)?;
    let project = access.remember_project(&path)?;
    let file = path.join(".mcp.json");
    let desktop = Desktop::new(access.clone());
    fs::write(
        &file,
        CONFIG.replace("[\"CART_FLAG\"]", r#"{"CART_FLAG":"my-private-value"}"#),
    )?;
    let view = desktop.equipment(&project)?.data;
    assert!(!serde_json::to_string(&view)?.contains("my-private-value"));
    assert_eq!(view.servers[0].status, McpState::Unsupported);
    assert!(
        serde_json::from_value::<ToolChange>(
            serde_json::json!({"op":"reviewServer","name":"cart","env":[],"approved":true})
        )
        .is_err()
    );
    assert!(matches!(
        run(
            &desktop,
            &project,
            &view.revision,
            ToolChange::ReviewServer {
                name: "cart".into(),
                env: vec![]
            }
        ),
        ActionResult::Refused { .. }
    ));
    fs::write(&file, "{ ...")?;
    let invalid = desktop.equipment(&project)?.data;
    assert!(!invalid.writable);
    assert!(matches!(
        run(
            &desktop,
            &project,
            &invalid.revision,
            ToolChange::RegisterRemote {
                name: "new".into(),
                url: "https://example.org".into()
            }
        ),
        ActionResult::Refused { .. }
    ));
    assert_eq!(fs::read_to_string(file)?, "{ ...");
    Ok(())
}

#[test]
#[ignore = "starts a reviewed MCP server in the system local runner"]
fn discovery_hints_are_not_grants_and_revoke_ends_discovery() -> Test {
    let temp = tempfile::tempdir()?;
    let access = test_client(temp.path());
    let path = temp.path().join("shop");
    fs::create_dir(&path)?;
    fs::write(path.join(".mcp.json"), CONFIG)?;
    fs::write(path.join("server.py"), crate::mcp::tests::SERVER)?;
    let project = access.remember_project(&path)?;
    let desktop = Desktop::new(access.clone());
    let act = |op| -> std::result::Result<_, Refusal> {
        Ok(run(
            &desktop,
            &project,
            &desktop.equipment(&project)?.data.revision,
            op,
        ))
    };
    assert!(matches!(
        review(
            &desktop,
            &project,
            ToolChange::ReviewServer {
                name: "cart".into(),
                env: vec![]
            },
            true,
            || {}
        )?,
        ActionResult::Done { .. }
    ));
    assert!(matches!(
        act(ToolChange::Discover {
            name: "cart".into()
        })?,
        ActionResult::Done { .. }
    ));
    let view = desktop.equipment(&project)?.data;
    let entry = &view.servers[0].tools[0];
    assert_eq!(entry.hints, ["readOnlyHint=true"]);
    assert!(entry.effect.is_none());
    assert!(matches!(
        review(
            &desktop,
            &project,
            ToolChange::Rule {
                name: "cart".into(),
                tool: "total".into(),
                effect: "write".into(),
                seconds: 8
            },
            true,
            || {}
        )?,
        ActionResult::Done { .. }
    ));
    let row = &Desktop::new(access.clone())
        .equipment(&project)?
        .data
        .servers[0]
        .tools[0];
    assert_eq!(row.effect.as_deref(), Some("write"));
    assert_eq!(row.seconds, 8);
    assert!(matches!(
        act(ToolChange::Revoke {
            name: "cart".into()
        })?,
        ActionResult::Done { .. }
    ));
    assert!(
        desktop.equipment(&project)?.data.servers[0]
            .tools
            .is_empty()
    );
    assert!(matches!(
        act(ToolChange::Discover {
            name: "cart".into()
        })?,
        ActionResult::Refused { .. }
    ));
    Ok(())
}

#[test]
fn registration_in_a_new_project_never_opens_the_network_or_grants_another_project_access() -> Test
{
    let temp = tempfile::tempdir()?;
    let access = test_client(temp.path());
    let path = temp.path().join("shop");
    let other = temp.path().join("another");
    fs::create_dir(&path)?;
    fs::create_dir(&other)?;
    let project = access.remember_project(&path)?;
    let second = access.remember_project(&other)?;
    let desktop = Desktop::new(access.clone());
    let change = || ToolChange::RegisterRemote {
        name: "remote".into(),
        url: "https://tools.example.org/mcp".into(),
    };
    let initial = desktop.equipment(&project)?.data;
    assert!(matches!(
        run(&desktop, &second, &initial.revision, change()),
        ActionResult::Stale
    ));
    assert!(matches!(
        review(&desktop, &project, change(), true, || {})?,
        ActionResult::Done { .. }
    ));
    let view = desktop.equipment(&project)?.data;
    assert_eq!(view.servers[0].status, McpState::Blocked);
    assert!(matches!(
        run(
            &desktop,
            &project,
            &view.revision,
            ToolChange::Discover {
                name: "remote".into()
            }
        ),
        ActionResult::Refused { .. }
    ));
    assert!(access.mcp_plan(&path, "remote", &[]).is_err());
    assert_eq!(access.consent.mcp_grants(&path)?, b"{}");
    assert!(!other.join(".mcp.json").try_exists()?);
    assert!(desktop.equipment(&second)?.data.servers.is_empty());
    Ok(())
}
