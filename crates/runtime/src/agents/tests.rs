use super::*;
use std::collections::BTreeMap;
#[derive(Default)]
pub(super) struct Observer {
    seen: Vec<Value>,
    stop: bool,
    approvals: usize,
}
impl Controller for Observer {
    fn progress(&mut self, update: &Value) {
        self.seen.push(update.clone());
    }
    fn approve(&mut self, _: &Value) -> bool {
        self.approvals += 1;
        true
    }
    fn cancelled(&self) -> bool {
        self.stop && !self.seen.is_empty()
    }
}
const SCRIPT: &str = r#"import sys,json,pathlib
def recv(): return json.loads(input())
def send(**fields): print(json.dumps(dict(jsonrpc='2.0',**fields)),flush=True)
assert recv()['method']=='initialize'
send(id=1,result=dict(protocolVersion=1))
assert recv()['params']==dict(cwd=str(pathlib.Path.cwd()),mcpServers=[])
send(id=2,result=dict(sessionId='cart'))
assert recv()['method']=='session/prompt'
send(id=30,method='session/request_permission',params=dict(sessionId='cart',toolCall={'title':'change'},options=[dict(kind='allow_once',optionId='once')]))
assert recv()['result']['outcome']['optionId']=='once'
pathlib.Path('client.ini').write_text('edited')
send(method='session/update',params=dict(sessionId='cart',update={'sessionUpdate':'future','field':42}))
if sys.argv[1]=='cancel':
    assert recv()['method']=='session/cancel'
    send(id=3,result=dict(stopReason='cancelled'))
else: send(id=3,result=dict(stopReason='end_turn'))
"#;
#[test]
#[ignore = "launches an ACP agent in the local command runner"]
fn controller_runs_one_turn_and_collects_on_cancellation() -> io::Result<()> {
    for (mode, expected) in [("normal", "end_turn"), ("cancel", "cancelled")] {
        let agent = Agent::open(
            vec![("client.ini".into(), "base".into())],
            &[
                "python3".into(),
                "-I".into(),
                "-c".into(),
                SCRIPT.into(),
                mode.into(),
            ],
            &BTreeMap::new(),
            &[],
            Duration::from_secs(10),
        )?;
        let mut owner = Observer {
            seen: vec![],
            stop: mode == "cancel",
            approvals: 0,
        };
        let run = drive(agent, "change", &mut owner)?;
        assert_eq!(run.stop, expected);
        assert_eq!(run.changes, vec![("client.ini".into(), "edited".into())]);
        assert_eq!(owner.approvals, 1);
        assert_eq!(owner.seen[0]["field"], 42);
        assert!(
            run.trace
                .iter()
                .any(|m| m["message"]["params"]["update"]["field"] == 42)
        );
    }
    Ok(())
}
#[test]
fn every_model_attempt_rechecks_scope_and_logs_before_sending()
-> Result<(), Box<dyn std::error::Error>> {
    use ievolve_store::consent::{ConsentStore, Level, Settings};
    let temp = tempfile::tempdir()?;
    let store = ConsentStore::new(temp.path().join("config"));
    let project = temp.path().join("project");
    std::fs::create_dir(&project)?;
    let host = "api.deepseek.com";
    let allowed = |target| authorize(&store, &project, target, true);
    assert!(!allowed(host));
    let grant = Settings {
        level: Level::Selected,
        domains: [host.to_owned()].into(),
        ..Default::default()
    };
    store.configure(&project, &grant)?;
    assert!(allowed(host));
    assert!(!allowed("other.example.com"));
    store.configure(&project, &Settings::default())?;
    assert!(!allowed(host));
    assert!(allowed("127.0.0.1"));
    assert!(!allowed(""));
    assert!(!authorize(&store, &project, "127.0.0.1", false));
    let log = store.connections(&project)?;
    assert_eq!(log.len(), 7);
    assert_eq!(log.iter().filter(|e| e.outcome == "attempt").count(), 2);
    assert!(log.iter().all(|e| e.kind == "agent" && e.address.is_none()));
    Ok(())
}
#[test]
fn codex_requires_both_domain_and_provider() -> Result<(), Box<dyn std::error::Error>> {
    use ievolve_store::consent::Settings;
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    std::fs::create_dir(&project)?;
    let store = ConsentStore::new(temp.path().join("config"));
    let host = "api.openai.com";
    let mut scope = Settings {
        level: Level::Selected,
        domains: [host.to_owned()].into(),
        ..Default::default()
    };
    store.configure(&project, &scope)?;
    assert!(!authorize(&store, &project, host, true));
    scope.openai = true;
    store.configure(&project, &scope)?;
    assert!(authorize(&store, &project, host, true));
    scope.domains.clear();
    store.configure(&project, &scope)?;
    assert!(!authorize(&store, &project, host, true));
    Ok(())
}
