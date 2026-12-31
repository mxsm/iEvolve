use super::*;
use crate::{PermissionMode, SessionOptions, Writes};
use ievolve_core::AgentEvent;
use serde_json::{Value, json};
mod approval_draft;
mod delegation;
mod edits;
mod file_review;
mod hooks;
mod interpreters;
mod network;
mod plans;
mod verification;

#[test]
fn profile_nested_under_a_temporary_directory() -> Result {
    let temp = tempfile::Builder::new()
        .prefix("ievolve-live-")
        .rand_bytes(32)
        .tempdir()?;
    let root = temp.path().join("cart");
    let state = temp
        .path()
        .join("profile/.ievolve/projects")
        .join("a".repeat(64));
    fs::create_dir_all(&state)?;
    fs::create_dir(&root)?;
    fs::write(root.join("cart.js"), "example")?;
    let files = crate::changes::Files::open(&root, &state)?;
    let mut ws = files.workspace()?;
    ws.snapshot()?;
    Ok(())
}

fn call(id: &str, name: &str, arguments: Value) -> Value {
    json!({"type":"function_call","call_id":id,"name":name,"arguments":arguments.to_string()})
}
async fn mock(server: &MockServer, items: Value) {
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(answer_with_calls(items))
        .up_to_n_times(1)
        .mount(server)
        .await;
}
async fn complete(server: &MockServer) {
    mock(server,json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Ready"}]}])).await
}
fn options() -> SessionOptions<'static> {
    SessionOptions {
        id: None,
        limits: crate::DEFAULT_LIMITS,
        record: None,
        mode: PermissionMode::Auto,
        checks: vec![ievolve_core::Check {
            shell: ievolve_core::CheckShell::PosixSh,
            requirement: "Code still present".into(),
            command: "test -f code".into(),
        }],
        remove_checks: vec![],
        writes: Writes::Project {
            denied: vec!["deploy".into()],
        },
        plan: false,
        approve_plan: false,
        user: None,
    }
}

#[derive(Default)]
struct Written(std::sync::Mutex<Vec<[String; 4]>>);
impl crate::User for Written {
    fn tool(&self, update: crate::ToolUpdate) {
        let crate::ToolUpdate::Edited { id, files } = update else {
            return;
        };
        if let Ok(mut seen) = self.0.lock() {
            seen.extend(files.into_iter().map(|file| {
                let before = file.before.unwrap_or_default();
                [id.clone(), file.path, before, file.after]
            }));
        }
    }
}

#[tokio::test]
#[ignore = "needs the local command runner and helper"]
async fn terminal_and_editor_obey_the_same_refusal_and_undo_the_same_message() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir_all(root.join("deploy"))?;
    let original = b"one\r\ntwo\n";
    fs::write(root.join("deploy/code"), original)?;
    fs::write(root.join("code"), original)?;
    fs::write(root.join("note"), b"hi\r\n")?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    mock(
        &server,
        json!([
            call("a", "read", json!({"path":"code"})),
            call("b", "read", json!({"path":"deploy/code"})),
            call(
                "c",
                "edit",
                json!({"path":"deploy/code","old_string":"one","new_string":"bad"})
            ),
            call("d", "write", json!({"path":"deploy/code","content":"bad"})),
            call(
                "e",
                "shell",
                json!({"command":"printf bad > deploy/code","background":false})
            ),
            call(
                "f",
                "edit",
                json!({"path":"code","old_string":"one","new_string":"safe"})
            ),
            call(
                "g",
                "shell",
                json!({"command":"printf world > note","background":false})
            ),
            call(
                "h",
                "run_check",
                json!({"command":"grep safe code && grep world note && touch generated"})
            )
        ]),
    )
    .await;
    complete(&server).await;
    let mut events = vec![];
    let watcher = Written::default();
    let live = SessionOptions {
        user: Some(&watcher),
        ..options()
    };
    access
        .run(&root, "message to undo", live, |e| {
            events.push(e);
            Ok(())
        })
        .await?;
    // Only files that were written are reported, with their exact text.
    let written = watcher.0.lock().map_err(|_| "lock")?.clone();
    let expected = [
        ("f", "code", "one\r\ntwo\n", "safe\r\ntwo\n"),
        ("g", "note", "hi\r\n", "world"),
    ]
    .map(|v| [v.0, v.1, v.2, v.3].map(str::to_owned));
    assert_eq!(written, expected);
    assert_eq!(fs::read(root.join("deploy/code"))?, original);
    assert_eq!(fs::read(root.join("code"))?, b"safe\r\ntwo\n");
    assert_eq!(fs::read(root.join("note"))?, b"world");
    assert!(!root.join("generated").exists());
    assert!(events.contains(&AgentEvent::Checkpoint { message: 1 }));
    for id in ["a", "b", "c", "d", "e", "f", "g", "h"] {
        assert!(
            events.contains(&AgentEvent::ToolFinished {
                id: id.into(),
                ok: !matches!(id, "c" | "d" | "e")
            }),
            "{id}"
        );
    }
    let Some(AgentEvent::Session { id }) = events.first() else {
        return Err("no session".into());
    };
    access.set(&root, false)?;
    access.undo(&root, id, 1)?;
    assert_eq!(fs::read(root.join("code"))?, original);
    assert_eq!(fs::read(root.join("note"))?, b"hi\r\n");
    access.set(&root, true)?;
    complete(&server).await;
    access
        .run_session(
            &root,
            Some(id),
            "after rewind",
            crate::DEFAULT_LIMITS,
            None,
            |_| Ok(()),
        )
        .await?;
    let requests = access.watch(&root, id)?;
    let input = std::str::from_utf8(requests.last().ok_or("missing request")?)?;
    assert!(input.contains("after rewind") && !input.contains("message to undo"));
    Ok(())
}

#[tokio::test]
#[ignore = "needs the local command runner and helper"]
async fn stale_edit_must_read_again_after_a_same_size_change() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir(&root)?;
    fs::write(root.join("code"), "one two")?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    let edit = json!({"path":"code","old_string":"one","new_string":"next"});
    mock(&server, json!([call("r", "read", json!({"path":"code"}))])).await;
    mock(
        &server,
        json!([
            call("e", "edit", edit.clone()),
            call("w", "write", json!({"path":"code","content":"bad"}))
        ]),
    )
    .await;
    mock(
        &server,
        json!([
            call("r2", "read", json!({"path":"code"})),
            call("e2", "edit", edit)
        ]),
    )
    .await;
    complete(&server).await;
    let mut events = vec![];
    access
        .run(&root, "fix code", options(), |e| {
            if matches!(&e,AgentEvent::ToolFinished{id,..} if id=="r") {
                fs::write(root.join("code"), "one red").map_err(|_| ievolve_core::RunError {
                    code: "fixture".into(),
                })?;
            }
            events.push(e);
            Ok(())
        })
        .await?;
    for id in ["e", "w"] {
        assert!(events.contains(&AgentEvent::ToolFinished {
            id: id.into(),
            ok: false
        }));
    }
    assert_eq!(fs::read(root.join("code"))?, b"next red");
    let Some(AgentEvent::Session { id }) = events.first() else {
        return Err("no session".into());
    };
    assert!(access.undo(&root, id, 1).is_err());
    assert_eq!(fs::read(root.join("code"))?, b"next red");
    Ok(())
}

#[tokio::test]
#[ignore = "needs the local command runner and helper"]
async fn edits_copied_from_the_read_output_keep_crlf() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir(&root)?;
    fs::write(root.join("code"), "one\r\ntwo\r\nthree\r\n")?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    let edit = |id: &str, old: &str, new: &str| {
        call(
            id,
            "edit",
            json!({"path":"code","old_string":old,"new_string":new}),
        )
    };
    let read = |id: &str| call(id, "read", json!({"path":"code"}));
    mock(&server, json!([read("r")])).await;
    // The second edit still matches after the first one added lines.
    mock(
        &server,
        json!([
            edit("e", "one", "1\n1b"),
            read("r2"),
            edit("e2", "1b\ntwo\n", "2\n")
        ]),
    )
    .await;
    complete(&server).await;
    let watcher = Written::default();
    let live = SessionOptions {
        user: Some(&watcher),
        ..options()
    };
    let mut events = vec![];
    access
        .run(&root, "fix code", live, |e| {
            events.push(e);
            Ok(())
        })
        .await?;
    let after = "1\r\n2\r\nthree\r\n";
    assert_eq!(fs::read_to_string(root.join("code"))?, after);
    // The approval and the record show the bytes that were written.
    let written = watcher.0.lock().map_err(|_| "lock")?.clone();
    let middle = "1\r\n1b\r\ntwo\r\nthree\r\n";
    let texts: Vec<_> = written.iter().map(|v| [&v[2][..], &v[3][..]]).collect();
    assert_eq!(
        texts,
        [["one\r\ntwo\r\nthree\r\n", middle], [middle, after]]
    );
    Ok(())
}

#[tokio::test]
#[ignore = "needs the local command runner and helper"]
async fn output_survives_when_file_changes_cannot_be_saved() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir(&root)?;
    fs::write(root.join("code"), "one")?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    let shell = |id, command| call(id, "shell", json!({"command":command,"background":false}));
    mock(
        &server,
        json!([
            shell("remove", "rm code; echo first-result; exit 3"),
            shell(
                "cache",
                "mkdir __pycache__ && printf '\\000' > __pycache__/a.pyc && echo second-result"
            )
        ]),
    )
    .await;
    complete(&server).await;
    let mut events = vec![];
    access
        .run(&root, "run the tests", options(), |e| {
            events.push(e);
            Ok(())
        })
        .await?;
    for (id, ok) in [("remove", false), ("cache", true)] {
        assert!(
            events.contains(&AgentEvent::ToolFinished { id: id.into(), ok }),
            "{id}"
        );
    }
    assert_eq!(fs::read(root.join("code"))?, b"one");
    assert!(!root.join("__pycache__").exists());
    let requests = server.received_requests().await.ok_or("mock")?;
    let reply = std::str::from_utf8(&requests[1].body)?;
    assert!(reply.contains("none of its file changes were saved"));
    assert!(reply.contains("first-result") && reply.contains("second-result"));
    Ok(())
}

#[tokio::test]
#[ignore = "needs the local command runner and helper"]
async fn folders_chosen_by_the_user_reach_commands_and_checks() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir(&root)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    for unsafe_folder in ["/etc/ssl", "/mnt/c/Users", "/opt/a b"] {
        assert!(matches!(
            access.set_tool_folders(&root, &[unsafe_folder.into()]),
            Err(crate::ToolsError::Refused(_))
        ));
    }
    assert!(access.tool_folders(&root)?.is_empty());
    access.set_tool_folders(&root, &["/usr/share/dpkg".into()])?;
    mock(
        &server,
        json!([call(
            "tool",
            "shell",
            json!({"command":"test -s /usr/share/dpkg/cputable && echo yes > found","background":false})
        )]),
    )
    .await;
    complete(&server).await;
    let mut options = options();
    options.checks[0].command = "test -s /usr/share/dpkg/cputable && test -f found".into();
    let mut events = vec![];
    access
        .run(&root, "look for the tool", options, |e| {
            events.push(e);
            Ok(())
        })
        .await?;
    assert_eq!(fs::read(root.join("found"))?, b"yes\n");
    assert!(events.iter().any(|e| matches!(e,
        AgentEvent::Checked(c) if c.verdict == ievolve_core::Verdict::Passed)));
    Ok(())
}

#[tokio::test]
#[ignore = "needs the local command runner and helper"]
async fn plan_test_can_write_only_in_the_disposable_copy() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir(&root)?;
    fs::write(root.join("code"), "one")?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    mock(
        &server,
        json!([
            call("read", "read", json!({"path":"code"})),
            call(
                "edit",
                "edit",
                json!({"path":"code","old_string":"one","new_string":"bad"})
            ),
            call(
                "shell",
                "shell",
                json!({"command":"printf scratch > code && grep scratch code","background":false})
            ),
            call(
                "check",
                "run_check",
                json!({"command":"grep one code && touch compiled"})
            ),
            call("plan", "update_plan", json!({"steps":["Inspect"]}))
        ]),
    )
    .await;
    complete(&server).await;
    let mut events = vec![];
    access
        .run(
            &root,
            "plan",
            SessionOptions {
                plan: true,
                ..options()
            },
            |e| {
                events.push(e);
                Ok(())
            },
        )
        .await?;
    for id in ["read", "edit", "shell", "check", "plan"] {
        assert!(
            events.contains(&AgentEvent::ToolFinished {
                id: id.into(),
                ok: id != "edit"
            }),
            "{id}"
        );
    }
    assert_eq!(fs::read(root.join("code"))?, b"one");
    assert!(!root.join("compiled").exists());
    Ok(())
}
