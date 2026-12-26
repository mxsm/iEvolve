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
fn refusal_follows_the_target_across_tools_and_the_sandbox()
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
    let sandbox = shell.sandbox.ok_or("missing sandbox contract")?;
    assert!(!sandbox.permits(&write("deploy/next")));
    assert!(sandbox.permits(&write("deployment")));
    assert!(!sandbox.permits(&Effect::Unknown));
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
    let sandbox = evaluation.sandbox.ok_or(io::ErrorKind::InvalidData)?;
    assert!(!sandbox.permits(&net("example.org")));
    assert!(!sandbox.permits(&net("sub.example.org")));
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
