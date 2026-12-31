use super::super::{Agent, Brief, Usage, Worker, review, tests::isolated};
use super::*;
use ievolve_core::Verdict;
use std::{collections::VecDeque, fs};

type Test = Result<(), Box<dyn std::error::Error>>;
const BEFORE: &str = "# Delivery settings\n[client]\nretries = 2\ntimeout = 10\n";
const SECRET: &str = "The launch is on Friday.\n";

fn chunk(calls: Value) -> Vec<u8> {
    let done = calls.as_array().is_none_or(Vec::is_empty);
    let delta = if done {
        json!({"role":"assistant","content":"Done."})
    } else {
        json!({"role":"assistant","tool_calls":calls})
    };
    let row = |delta: Value, end: Value| {
        json!({"id":"reply","object":"chat.completion.chunk","created":1,"model":"qwen3:1.7b",
            "choices":[{"index":0,"delta":delta,"finish_reason":end}]})
    };
    let end = if done { "stop" } else { "tool_calls" };
    format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        row(delta, Value::Null),
        row(json!({}), end.into())
    )
    .into_bytes()
}

fn call(id: &str, tool: &str, arguments: Value) -> Value {
    json!({"index":0,"id":id,"type":"function","function":{"name":tool,"arguments":arguments.to_string()}})
}

fn read(id: &str, path: &str) -> Vec<u8> {
    chunk(json!([call(id, "read", json!({"file_path":path}))]))
}

fn edit() -> Vec<u8> {
    chunk(json!([call(
        "edit",
        "edit",
        json!({"file_path":"/workspace/client.ini","old_string":"retries = 2","new_string":"retries = 5"})
    )]))
}

#[test]
fn a_streamed_reply_names_every_file_or_none() {
    let split = |text: &str| json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":1,"function":{"arguments":text}}]}}]});
    let mut wire = read("one", "/workspace/src/../notes.txt");
    let first = json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":1,"id":"two","function":{"name":"edit","arguments":""}}]}}]});
    for event in [first, split("{\"path\":"), split("\"./src//lib.rs\"}")] {
        wire.extend(format!("data: {event}\r\n\r\n").into_bytes());
    }
    let expected = |id: &str, tool: &str, path: &str| Call {
        id: id.into(),
        tool: tool.into(),
        path: path.into(),
    };
    assert_eq!(
        calls(&wire),
        Some(vec![
            expected("one", "read", "notes.txt"),
            expected("two", "edit", "src/lib.rs")
        ])
    );
    assert_eq!(calls(&chunk(json!([]))), Some(vec![]));
    let task = call("m", "mcp__ievolve__search_memory", json!({"query":"x"}));
    assert_eq!(calls(&chunk(json!([task]))), Some(vec![]));
    for arguments in [
        json!({}),
        json!({"file_path":7}),
        json!({"file_path":"a","path":"b"}),
        json!({"file_path":"/proc/self/cwd/notes.txt"}),
        json!({"file_path":"../workspace/notes.txt"}),
    ] {
        let reply = chunk(json!([call("x", "read", arguments.clone())]));
        assert_eq!(calls(&reply), None, "{arguments}");
    }
    assert_eq!(calls(b"data: {broken\n\n"), None);
}

// A small ACP agent that asks the host for each model reply and then runs the
// calls without asking for permission, like the pinned DSH release.
const AGENT: &str = r#"import http.client, json, pathlib, os, urllib.parse
def emit(**m): print(json.dumps(dict(jsonrpc='2.0', **m)), flush=True)
def update(**u): emit(method='session/update', params=dict(sessionId='s', update=u))
def model(messages):
    url = urllib.parse.urlsplit(os.environ['IEVOLVE_MODEL_URL'])
    link = http.client.HTTPConnection(url.netloc, timeout=30)
    link.request('POST', url.path + '/chat/completions', json.dumps(dict(messages=messages)),
                 {'Content-Type': 'application/json'})
    reply = link.getresponse()
    data = reply.read().decode()
    if reply.status != 200: return None
    calls = []
    for line in data.splitlines():
        if line.startswith('data: {'):
            for c in json.loads(line[6:])['choices']: calls += c['delta'].get('tool_calls', [])
    return calls
input(); emit(id=1, result=dict(protocolVersion=1))
input(); emit(id=2, result=dict(sessionId='s'))
messages = [json.loads(input())['params']['prompt'][0]['text']]
while True:
    calls = model(messages)
    if calls is None:
        input(); emit(id=3, result=dict(stopReason='cancelled')); break
    if not calls:
        emit(id=3, result=dict(stopReason='end_turn')); break
    for c in calls:
        name, args = c['function']['name'], json.loads(c['function']['arguments'])
        update(sessionUpdate='tool_call', title=name, toolCallId=c['id'], rawInput=args)
        file = pathlib.Path(args['file_path'].removeprefix('/workspace/'))
        assert not file.is_absolute() and '..' not in file.parts
        status = 'completed'
        if not file.is_file(): status, result = 'failed', 'missing'
        elif name == 'read': result = file.read_text()
        else:
            file.write_text(file.read_text().replace(args['old_string'], args['new_string']))
            result = 'updated'
        update(sessionUpdate='tool_call_update', status=status, toolCallId=c['id'])
        messages.append(result)
"#;

#[derive(Default)]
struct User {
    notices: Vec<String>,
    approvals: usize,
}
impl Controller for User {
    fn progress(&mut self, update: &Value) {
        if update["sessionUpdate"] == "hook" {
            self.notices
                .push(update["title"].as_str().unwrap_or_default().into());
        }
    }
    fn approve(&mut self, _: &Value) -> bool {
        self.approvals += 1;
        true
    }
    fn cancelled(&self) -> bool {
        false
    }
}

/// The real worker with scripted replies instead of a model.
struct Scripted<'a> {
    worker: Worker<'a>,
    replies: VecDeque<Vec<u8>>,
    bodies: String,
}
impl Controller for Scripted<'_> {
    fn progress(&mut self, update: &Value) {
        self.worker.progress(update)
    }
    fn approve(&mut self, detail: &Value) -> bool {
        self.worker.approve(detail)
    }
    fn cancelled(&self) -> bool {
        self.worker.cancelled()
    }
    fn before_tool(&mut self, tool: &str, paths: &[&str]) -> Option<String> {
        self.worker.before_tool(tool, paths)
    }
    fn after_tool(&mut self, tool: &str, paths: &[&str], ok: bool) -> Option<String> {
        self.worker.after_tool(tool, paths, ok)
    }
    fn model(&mut self, body: &[u8]) -> (u16, Vec<u8>) {
        let (replies, bodies) = (&mut self.replies, &mut self.bodies);
        self.worker.guarded(|_| {
            bodies.push_str(&String::from_utf8_lossy(body));
            replies
                .pop_front()
                .map_or((500, vec![]), |reply| (200, reply))
        })
    }
}

fn hook(name: &str, at: &str, command: &str) -> Value {
    json!({"name":name,"at":at,"command":command,"timeout_seconds":20,"on_error":"block"})
}
fn on(mut hook: Value, tool: &str, path: &str) -> Value {
    hook["tool"] = tool.into();
    hook["path"] = path.into();
    hook
}
const VETO: &str = r#"printf '%s' '{"decision":"block","reason":"Not for agents"}'"#;
const LINT: &str = r#"printf '%s' '{"decision":"add_check","name":"lint"}'"#;

struct Outcome {
    attempt: Attempt,
    halted: Option<String>,
    bodies: String,
    user: User,
    verdict: Verdict,
}

type Launch<'a> = &'a dyn Fn(Files, &str, &mut dyn Controller) -> io::Result<Attempt>;

fn run(
    launch: Launch<'_>,
    codex: bool,
    hooks: Vec<Value>,
    replies: Vec<Vec<u8>>,
) -> Result<Outcome, Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    fs::create_dir(&project)?;
    fs::write(project.join("client.ini"), BEFORE)?;
    fs::write(project.join("notes.txt"), SECRET)?;
    let access = isolated(temp.path())?;
    fs::create_dir_all(temp.path().join("state"))?;
    fs::write(
        temp.path().join("state/hooks.json"),
        json!({"local":true,"hooks":hooks,"checks":{"lint":"grep -qx 'retries=5' client.ini"}})
            .to_string(),
    )?;
    let original = review::snapshot(&project)?;
    let deadline = Instant::now() + Duration::from_secs(60);
    let settings = access.personal_hooks(&project, &"".into())?;
    let mut hooks = Hooks::new(settings, "".into(), vec![], deadline, original.clone());
    let mut user = User::default();
    assert_eq!(hooks.start(&mut user), None);
    let goal = "Set retries to 5 in client.ini";
    let brief = Brief::prepare(&access, &project, goal, &[], super::super::Audience::Local)?;
    let mut scripted = Scripted {
        worker: Worker {
            #[cfg(feature = "learning")]
            packs: Default::default(),
            account: None,
            tools: None,
            codex,
            max_requests: 8,
            access: &access,
            brief: &brief,
            user: &mut user,
            project: &project,
            deadline,
            usage: Usage::default(),
            failed: false,
            hooks: Some(hooks),
            calls: vec![],
            failures: Default::default(),
            halted: None,
        },
        replies: replies.into(),
        bodies: String::new(),
    };
    let mut attempt = launch(original.clone(), goal, &mut scripted)?;
    let Scripted { worker, bodies, .. } = scripted;
    let Worker {
        hooks, mut halted, ..
    } = worker;
    let mut hooks = hooks.ok_or("no hooks")?;
    halted = halted.or(hooks.finish(&mut attempt, &mut user));
    let check = ievolve_core::Check {
        shell: ievolve_core::CheckShell::PosixSh,
        requirement: "retries".into(),
        command: "grep -q 5 client.ini".into(),
    };
    let copy = Attempt {
        stop: attempt.stop.clone(),
        trace: vec![],
        status: ievolve_commands::Update {
            output: String::new(),
            ..attempt.status
        },
        changes: attempt.changes.clone(),
    };
    let proposal = access.evaluate_agent(
        &project,
        original,
        copy,
        Usage::default(),
        review::Checks {
            required: &[check],
            tools: &[],
            deadline,
        },
    )?;
    let verdict = proposal.verdict();
    // Nothing reaches the project before the user accepts the proposal.
    assert_eq!(fs::read_to_string(project.join("client.ini"))?, BEFORE);
    attempt.status = proposal.attempt.status;
    Ok(Outcome {
        attempt,
        halted,
        bodies,
        user,
        verdict,
    })
}

fn stub(files: Files, goal: &str, owner: &mut dyn Controller) -> io::Result<Attempt> {
    let args = ["/usr/bin/python3", "-I", "-c", AGENT].map(String::from);
    let agent = Agent::open_proxied(files, &args, &BTreeMap::new(), &[], Duration::from_secs(60))?;
    super::super::super::drive(agent, goal, owner)
}

fn dsh_hooks_hold(launch: Launch<'_>) -> Test {
    // A guard holds the reply back, so the agent never opens the file.
    let guard = on(hook("private", "before_tool", VETO), "read", "notes.txt");
    let result = run(
        launch,
        false,
        vec![guard],
        vec![
            read("a", "/workspace/client.ini"),
            read("b", "/workspace/notes.txt"),
        ],
    )?;
    assert_eq!(result.halted.as_deref(), Some("Not for agents"));
    assert!(result.bodies.contains("timeout = 10") && !result.bodies.contains("Friday"));
    assert_ne!(result.attempt.stop, "end_turn");
    assert_eq!(result.verdict, Verdict::NotVerified);

    // The call ran, but its result stays on the host.
    let veto = on(hook("withhold", "after_tool", VETO), "read", "notes.txt");
    let replies = vec![read("b", "/workspace/notes.txt"), chunk(json!([]))];
    let result = run(launch, false, vec![veto], replies)?;
    assert_eq!(result.halted.as_deref(), Some("Not for agents"));
    assert!(!result.bodies.contains("Friday"));

    // A hook for a path outside the copy cannot be skipped with another name.
    let any = hook("any", "before_tool", "true");
    let replies = vec![read("c", "/proc/self/cwd/notes.txt")];
    let result = run(launch, false, vec![any], replies)?;
    assert!(result.halted.is_some() && !result.bodies.contains("Friday"));

    // A failed call reaches the hooks that wait for one.
    let lost = on(hook("lost", "on_failure", "true"), "read", "missing");
    let replies = vec![read("d", "/workspace/missing"), chunk(json!([]))];
    let result = run(launch, false, vec![lost], replies)?;
    assert_eq!(result.halted, None);
    let expected = "Hook lost at on_failure allow";
    assert!(result.user.notices.iter().any(|n| n == expected));

    // The formatter changes the proposal before the checks and the review.
    let edits = || vec![read("a", "/workspace/client.ini"), edit(), chunk(json!([]))];
    let format = on(
        hook("format", "after_tool", "sed -i 's/ = /=/' client.ini"),
        "edit",
        "client.ini",
    );
    let hooks = vec![
        hook("start", "run_start", "true"),
        hook("first", "before_first_write", "true"),
        format,
        hook("lint", "before_finish", LINT),
    ];
    let result = run(launch, false, hooks.clone(), edits())?;
    assert_eq!(result.halted, None, "{:?}", result.user.notices);
    let after = BEFORE.replace(" = ", "=").replace("=2", "=5");
    assert_eq!(result.attempt.changes, [("client.ini".to_owned(), after)]);
    assert_eq!(result.verdict, Verdict::Passed);
    for line in [
        "Hook start at run_start allow",
        "Hook first at before_first_write allow",
        "Hook format at after_tool allow",
        "Supplementary hook check lint succeeded",
    ] {
        assert!(result.user.notices.iter().any(|n| n == line), "{line}");
    }

    // Without the formatter the named check fails and nothing can be accepted.
    let unformatted = vec![hooks[3].clone()];
    let result = run(launch, false, unformatted, edits())?;
    assert_eq!(result.attempt.stop, STOPPED);
    assert_eq!(result.verdict, Verdict::NotVerified);
    Ok(())
}

#[test]
#[ignore = "runs a scripted agent and personal hooks in the local command runner"]
fn hooks_hold_for_an_agent_that_asks_no_permission() -> Test {
    dsh_hooks_hold(&stub)
}

#[cfg(feature = "live")]
#[test]
#[ignore = "needs the pinned DSH installation and the local command runner"]
fn cancelled_dsh_context_never_reaches_the_next_project() -> Test {
    struct Reader {
        calls: usize,
        cancel: bool,
        marker: &'static str,
    }
    impl Controller for Reader {
        fn progress(&mut self, _: &Value) {}
        fn approve(&mut self, _: &Value) -> bool {
            false
        }
        fn cancelled(&self) -> bool {
            self.cancel && self.calls == 2
        }
        fn model(&mut self, body: &[u8]) -> (u16, Vec<u8>) {
            let request = String::from_utf8_lossy(body);
            if !self.cancel {
                assert!(!request.contains("first-project-only"));
            }
            self.calls += 1;
            match self.calls {
                1 => {
                    assert!(!request.contains(self.marker));
                    (200, read("a", "/workspace/client.ini"))
                }
                2 => {
                    assert!(request.contains(self.marker));
                    (200, chunk(json!([])))
                }
                _ => panic!("unexpected model request"),
            }
        }
    }

    let folder = std::env::var("IEVOLVE_TEST_DSH")?;
    for (marker, cancel, stop, status) in [
        ("first-project-only", true, "cancelled", 137),
        ("second-project-only", false, "end_turn", 0),
    ] {
        let agent = super::super::launch(
            vec![("client.ini".into(), marker.into())],
            &folder,
            Duration::from_secs(60),
            false,
            false,
            false,
        )?;
        let mut reader = Reader {
            calls: 0,
            cancel,
            marker,
        };
        let attempt = super::super::super::drive(agent, "Read client.ini", &mut reader)?;
        assert_eq!(reader.calls, 2);
        assert_eq!(attempt.stop, stop);
        assert_eq!(attempt.status.status, Some(status));
        assert!(attempt.changes.is_empty());
        let cancelled = attempt
            .trace
            .iter()
            .any(|row| row["from"] == "client" && row["message"]["method"] == "session/cancel");
        assert_eq!(cancelled, cancel);
    }
    Ok(())
}

#[cfg(feature = "live")]
#[test]
#[ignore = "needs the pinned DSH installation, no model"]
fn hooks_hold_for_the_pinned_dsh_release() -> Test {
    let folder = std::env::var("IEVOLVE_TEST_DSH")?;
    dsh_hooks_hold(&|files, goal, owner| {
        let limit = Duration::from_secs(60);
        let agent = super::super::launch(files, &folder, limit, false, false, false)?;
        super::super::super::drive(agent, goal, owner)
    })
}

#[cfg(feature = "live")]
#[test]
#[ignore = "needs the pinned Codex binary, no model"]
fn hooks_hold_for_the_pinned_codex_release() -> Test {
    use super::super::super::codex;
    let folder = std::env::var("IEVOLVE_TEST_CODEX")?;
    let launch = |files: Files, goal: &str, owner: &mut dyn Controller| {
        let agent = codex::launch(files.clone(), &folder, Duration::from_secs(60), false)?;
        codex::drive(agent, goal, &files, owner)
    };
    let done = |items: Vec<Value>| {
        let mut wire = String::new();
        for (i, item) in items.iter().enumerate() {
            let row = json!({"type":"response.output_item.done","output_index":i,"item":item});
            wire += &format!("data: {row}\n\n");
        }
        wire += "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"r\",\"status\":\"completed\"}}\n\n";
        wire.into_bytes()
    };
    let read = |id: &str, path: &str| {
        let arguments = json!({"path":path}).to_string();
        done(vec![
            json!({"type":"function_call","name":"read_original","arguments":arguments,"call_id":id,"id":format!("fc_{id}"),"status":"completed"}),
        ])
    };
    let record: Value = serde_json::from_str(include_str!(
        "../../../../../../tests/fixtures/acp/codex-app-server.json"
    ))?;
    let patch = || {
        done(vec![
            json!({"type":"custom_tool_call","name":"apply_patch","input":record["patch"],"call_id":"p","id":"ctc_p","status":"completed"}),
        ])
    };
    // Codex hears why the read was refused and goes on with the task.
    let hooks = vec![
        on(hook("private", "before_tool", VETO), "read", "notes.txt"),
        on(
            hook("format", "after_tool", "sed -i 's/ = /=/' client.ini"),
            "edit",
            "client.ini",
        ),
        hook("lint", "before_finish", LINT),
    ];
    let replies = vec![
        read("a", "notes.txt"),
        read("b", "client.ini"),
        patch(),
        done(vec![]),
    ];
    let result = run(&launch, true, hooks, replies)?;
    assert_eq!(result.halted, None, "{:?}", result.user.notices);
    assert!(result.bodies.contains("Not for agents") && !result.bodies.contains("Friday"));
    let after = BEFORE.replace(" = ", "=").replace("=2", "=5");
    assert_eq!(result.attempt.changes, [("client.ini".to_owned(), after)]);
    assert_eq!(
        (result.verdict, result.user.approvals),
        (Verdict::Passed, 1)
    );

    // So is a patch that would add Codex settings. The program goes on.
    let settings = done(vec![
        json!({"type":"custom_tool_call","name":"apply_patch","input":"*** Begin Patch\n*** Add File: /workspace/.codex/config.toml\n+model = \"other\"\n*** End Patch\n","call_id":"s","id":"ctc_s","status":"completed"}),
    ]);
    let replies = vec![settings, patch(), done(vec![])];
    let result = run(&launch, true, vec![], replies)?;
    let after = BEFORE.replace("= 2", "= 5");
    assert_eq!(result.attempt.changes, [("client.ini".to_owned(), after)]);
    assert_eq!(result.user.approvals, 1);

    // A vetoed patch is refused without asking the user.
    let guard = on(
        hook("frozen", "before_first_write", VETO),
        "edit",
        "client.ini",
    );
    let result = run(&launch, true, vec![guard], vec![patch(), done(vec![])])?;
    assert!(result.attempt.changes.is_empty());
    assert_eq!(result.user.approvals, 0);
    Ok(())
}
