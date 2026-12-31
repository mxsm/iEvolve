use super::*;
use Decision::*;
use ievolve_core::{BoxFut, RunError, ToolOutput, ToolSpec};

fn write(path: &str) -> Effect {
    Effect::Write(path.into())
}
fn net(name: &str) -> Effect {
    Effect::Connect {
        host: name.into(),
        port: 443,
    }
}
fn command() -> Effect {
    Effect::Execute {
        program: "sh".into(),
        args: vec!["-c".into(), "run".into()],
    }
}
fn open() -> Layer {
    Layer::new(Allow)
}

#[test]
fn modes_can_only_tighten_policy_and_plan_cannot_grant_write_access() -> io::Result<()> {
    use PermissionMode::{Auto, ReadOnly};
    let root = tempfile::tempdir()?;
    let read = Effect::Read("src".into());
    for limit in [Allow, Ask, Deny] {
        let policy = Policy::new(root.path(), Layer::new(limit), open(), open())?;
        for (mode, action) in [(ReadOnly, Deny), (PermissionMode::Ask, Ask), (Auto, Allow)] {
            for plan in [false, true] {
                for command_policy in [false, true] {
                    let check = |effects: &[Effect]| {
                        decide(mode, plan, command_policy, &policy.evaluate(effects))
                    };
                    assert_eq!(check(&[]), Deny);
                    assert_eq!(check(std::slice::from_ref(&read)), limit);
                    assert_eq!(check(&[Effect::Read("../outside".into())]), Deny);
                    let command_limit = if command_policy {
                        action.max(limit)
                    } else {
                        Deny
                    };
                    for effect in [command(), Effect::Unknown] {
                        assert_eq!(check(&[read.clone(), effect]), command_limit);
                    }
                    for effect in [write("src/main"), net("example.test")] {
                        assert_eq!(
                            check(&[read.clone(), command(), effect.clone()]),
                            if plan { Deny } else { command_limit }
                        );
                        assert_eq!(check(&[effect]), if plan { Deny } else { command_limit });
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn only_a_single_policy_permitted_write_in_ask_mode_can_be_reviewed() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    for limit in [Allow, Ask, Deny] {
        let mut policy = Policy::new(root.path(), Layer::new(limit), open(), open())?;
        policy.refuse(write("locked"))?;
        for mode in [
            PermissionMode::Ask,
            PermissionMode::Auto,
            PermissionMode::ReadOnly,
        ] {
            for plan in [false, true] {
                let review =
                    |effects: &[Effect]| reviewed_edit(mode, plan, &policy.evaluate(effects));
                let expected = if !plan && mode == PermissionMode::Ask {
                    Ask.max(limit)
                } else {
                    Deny
                };
                assert_eq!(review(&[write("notes")]), expected);
                assert_eq!(review(&[write("locked/file")]), Deny);
                assert_eq!(review(&[write("../outside")]), Deny);
                assert_eq!(review(&[]), Deny);
                for effect in [
                    Effect::Unknown,
                    command(),
                    net("example.test"),
                    Effect::Read("notes".into()),
                ] {
                    assert_eq!(review(std::slice::from_ref(&effect)), Deny);
                    assert_eq!(review(&[write("notes"), effect]), Deny);
                }
                assert_eq!(review(&[write("notes"), write("other")]), Deny);
            }
        }
    }
    Ok(())
}

#[test]
fn a_missing_command_policy_contract_blocks_unknown_and_execute_effects() {
    for effects in [
        vec![],
        vec![Effect::Unknown],
        vec![command()],
        vec![command(), Effect::Unknown],
    ] {
        let incomplete = Evaluation {
            decision: Allow,
            effects,
            command_policy: None,
        };
        assert_eq!(decide(PermissionMode::Auto, false, true, &incomplete), Deny);
    }
}

#[test]
fn neither_auto_nor_confirmation_can_override_a_prior_refusal() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let mut policy = Policy::new(root.path(), open(), open(), open())?;
    policy.refuse(write("locked"))?;
    policy.refuse(command())?;
    for mode in [
        PermissionMode::ReadOnly,
        PermissionMode::Ask,
        PermissionMode::Auto,
    ] {
        for effect in [write("locked/child"), command()] {
            assert_eq!(decide(mode, false, true, &policy.evaluate(&[effect])), Deny);
        }
    }
    Ok(())
}

#[test]
fn approval_binds_every_displayed_byte_and_effect_in_order() {
    let description = "Apply the change";
    let effects = [command(), write("src/main"), Effect::Unknown];
    let diff = b"+first\n+last\0\xff";
    let approve = || Approval::new(description, &effects, diff);
    assert!(approve().matches(description, &effects, diff));
    assert!(!approve().matches("Apply the change ", &effects, diff));
    assert!(!approve().matches(description, &effects, b"+first\n+last\0\xfe"));
    assert!(!approve().matches(description, &effects, b"+first\n+last"));
    assert!(!approve().matches(description, &effects[1..], diff));
    let mut reversed = effects.clone();
    reversed.reverse();
    assert!(!approve().matches(description, &reversed, diff));
    let mut modified = effects.clone();
    modified[1] = write("src//main");
    assert!(!approve().matches(description, &modified, diff));
    modified[1] = write("src/other");
    assert!(!approve().matches(description, &modified, diff));
    modified = effects.clone();
    modified[0] = Effect::Execute {
        program: "sh".into(),
        args: vec!["-c".into(), "run --force".into()],
    };
    assert!(!approve().matches(description, &modified, diff));
}

struct TestTool(Option<Effect>);
impl Tool for TestTool {
    fn spec(&self) -> &ToolSpec {
        panic!("authorization is independent of the tool name")
    }
    fn effects(&self, _: &ToolCall) -> Result<Vec<Effect>, RunError> {
        self.0.clone().map(|e| vec![e]).ok_or_else(|| RunError {
            code: "bad_arguments".into(),
        })
    }
    fn run<'a>(&'a self, _: &'a ToolCall) -> BoxFut<'a, Result<ToolOutput, RunError>> {
        panic!("inspection must never execute a tool")
    }
}

#[test]
fn refusal_follows_the_target_across_tools_and_the_command_policy()
-> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let mut policy = Policy::new(root.path(), open(), open(), open())?;
    policy.refuse(write("deploy/"))?;
    for name in ["edit", "copy", "rename"] {
        let call = ToolCall {
            call_id: "id".into(),
            name: name.into(),
            arguments: serde_json::value::RawValue::from_string("{}".into())?,
        };
        let tool = TestTool(Some(write("./deploy/artifacts/app")));
        assert_eq!(policy.check_tool(&tool, &call).decision, Deny);
        assert_eq!(policy.check_tool(&TestTool(None), &call).decision, Deny);
    }
    let shell = policy.evaluate(&[command()]);
    assert!(shell.effects.contains(&Effect::Unknown));
    let command_policy = shell
        .command_policy
        .ok_or("missing command_policy contract")?;
    assert!(!command_policy.permits(&write("deploy/next")));
    assert!(command_policy.permits(&write("deployment")));
    assert!(!command_policy.permits(&Effect::Unknown));
    assert_eq!(
        policy.evaluate(&[command(), write("deploy/data")]).decision,
        Deny
    );
    assert_eq!(policy.evaluate(&[write(".")]).decision, Deny);
    assert_eq!(
        policy
            .evaluate(&[Effect::Read("deploy/data".into())])
            .decision,
        Allow
    );
    assert_eq!(
        policy
            .evaluate(&[write("src"), write("deploy/data")])
            .decision,
        Deny
    );
    Ok(())
}

#[test]
fn restrictions_apply_to_exact_domains_and_commands() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let user = Layer::new(Ask)
        .with(net("example.org"), Allow)
        .with(command(), Allow);
    let mut policy = Policy::new(root.path(), user, open(), open())?;
    assert_eq!(policy.evaluate(&[net("EXAMPLE.ORG.")]).decision, Allow);
    for effect in [
        net("docs.example.org"),
        net("example.org.other"),
        Effect::Connect {
            host: "example.org".into(),
            port: 80,
        },
    ] {
        assert_eq!(policy.evaluate(&[effect]).decision, Ask);
    }
    assert_eq!(policy.evaluate(&[command()]).decision, Ask);
    policy.refuse(net("ExAmPle.org."))?;
    let evaluation = policy.evaluate(&[command()]);
    let command_policy = evaluation
        .command_policy
        .ok_or(io::ErrorKind::InvalidData)?;
    assert!(!command_policy.permits(&net("example.org")));
    assert!(!command_policy.permits(&net("sub.example.org")));
    assert_eq!(policy.evaluate(&[net("example.org")]).decision, Deny);
    policy.refuse(command())?;
    assert_eq!(policy.evaluate(&[command()]).decision, Deny);
    Ok(())
}

#[test]
fn untrusted_settings_and_invalid_effects_cannot_open_access() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let user = Layer::new(Deny).with(write("src"), Ask);
    let project = open().with(write("src"), Allow);
    let policy = Policy::new(root.path(), user, project, open())?;
    assert_eq!(policy.evaluate(&[write("src/lib")]).decision, Ask);
    assert_eq!(policy.evaluate(&[write("target")]).decision, Deny);
    let policy = Policy::new(root.path(), open(), open(), open())?;
    assert_eq!(policy.evaluate(&[]).decision, Deny);
    for bad in [
        net("a..example.org"),
        net("example.org:443"),
        net("*.org"),
        net("example.org/path"),
        net(""),
        net("foo @example.org"),
        write("../deploy"),
        Effect::Execute {
            program: String::new(),
            args: vec![],
        },
    ] {
        assert_eq!(policy.evaluate(std::slice::from_ref(&bad)).decision, Deny);
        assert!(Policy::new(root.path(), open(), open().with(bad, Allow), open()).is_err());
    }
    Ok(())
}
