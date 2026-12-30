use super::*;
use std::sync::Mutex;

#[derive(Default)]
struct Mock(Mutex<Vec<Change>>);

impl Editor for Mock {
    fn perform(
        &self,
        call: &ToolCall,
        action: Change,
    ) -> std::result::Result<ToolOutput, RunError> {
        assert_eq!(call.call_id, "test");
        self.0.lock().map_err(|_| invalid())?.push(action);
        Ok(ToolOutput {
            image: None,
            ok: true,
            output: "done".into(),
        })
    }
}

#[tokio::test(flavor = "current_thread")]
async fn strict_edit_schemas_dispatch_only_the_declared_change() -> Result {
    let service = Arc::new(Mock::default());
    let tools = editing(service.clone())?;
    let again = editing(service.clone())?;
    assert_eq!(tools.len(), 3);
    for (i, name, args, action, fields, effect) in [
        (
            0,
            "edit",
            json!({"path":"src/文档","old_string":"before","new_string":"after"}),
            Change::Edit {
                path: "src/文档".into(),
                old_string: "before".into(),
                new_string: "after".into(),
            },
            json!(["path", "old_string", "new_string"]),
            Effect::Write("src/文档".into()),
        ),
        (
            1,
            "write",
            json!({"path":"new","content":""}),
            Change::Write {
                path: "new".into(),
                content: "".into(),
            },
            json!(["path", "content"]),
            Effect::Write("new".into()),
        ),
        (
            2,
            "run_check",
            json!({"command":"cargo test"}),
            Change::Check {
                command: "cargo test".into(),
            },
            json!(["command"]),
            Effect::Unknown,
        ),
    ] {
        let spec = tools[i].spec();
        assert_eq!(spec.name, name);
        assert_eq!(spec.retry, RetrySafety::CheckFirst);
        assert_eq!(spec.parameters.get(), again[i].spec().parameters.get());
        let schema: Value = serde_json::from_str(spec.parameters.get())?;
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(schema["required"], fields);
        for key in fields.as_array().ok_or("invalid fields")? {
            assert_eq!(
                schema["properties"][key.as_str().ok_or("bad key")?]["type"],
                "string"
            );
        }
        let request = call(name, args)?;
        assert_eq!(tools[i].effects(&request)?, [effect]);
        assert!(service.0.lock().map_err(|_| "lock")?.is_empty());
        assert_eq!(tools[i].run(&request).await?.output, "done");
        assert_eq!(service.0.lock().map_err(|_| "lock")?.pop(), Some(action));
    }
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn invalid_arguments_or_hidden_markers_never_reach_the_editor() -> Result {
    let service = Arc::new(Mock::default());
    let tools = editing(service.clone())?;
    let mut cases = vec![
        (0, json!({"path":"a","old_string":"","new_string":"more"})),
        (
            0,
            json!({"path":"a","old_string":"[REDACTED]","new_string":"more"}),
        ),
        (
            0,
            json!({"path":"a","old_string":"a","new_string":"b[REDACTED]"}),
        ),
        (0, json!({"path":"a","content":"x"})),
        (
            0,
            json!({"path":"a","old_string":"a","new_string":"b","extra":true}),
        ),
        (1, json!({"path":"a","content":"x[REDACTED]\n"})),
        (1, json!({"path":"a","content":"x\0y"})),
        (1, json!({"path":"a","content":"a".repeat(1_048_577)})),
        (1, json!(["a", "content"])),
        (2, json!({"command":" "})),
        (2, json!({"command":"x\0y"})),
        (2, json!({"command":"x".repeat(4097)})),
        (2, json!({"command":"test","background":true})),
    ];
    for path in [
        "../x",
        "/x",
        "x/../a",
        ".git/config",
        "AUX",
        ".env.local",
        "a/.ssh/key",
        "a/.gitignore",
        "a:stream",
        "[REDACTED]",
        "a//x",
    ] {
        cases.push((0, json!({"path":path,"old_string":"a","new_string":"b"})));
        cases.push((1, json!({"path":path,"content":"c"})));
    }
    for (i, args) in cases {
        let request = call(&tools[i].spec().name, args)?;
        assert!(tools[i].effects(&request).is_err());
        assert!(tools[i].run(&request).await.is_err());
    }
    let mut request = call("write", json!({"path":"x","content":"a"}))?;
    assert!(tools[0].effects(&request).is_err());
    request.call_id.clear();
    assert!(tools[1].run(&request).await.is_err());
    assert!(service.0.lock().map_err(|_| "lock")?.is_empty());
    Ok(())
}

#[test]
fn replacement_requires_one_exact_match_including_overlaps_and_preserves_other_bytes() -> Result {
    let edit = |old: &str, new: &str| Change::Edit {
        path: "a".into(),
        old_string: old.into(),
        new_string: new.into(),
    };
    let before = "a\r\n文档\r\nlast".as_bytes();
    assert_eq!(
        edit("文档", "新").replacement(Some(before))?,
        "a\r\n新\r\nlast".as_bytes()
    );
    assert_eq!(
        edit("a\r\n", "").replacement(Some(before))?,
        "文档\r\nlast".as_bytes()
    );
    // A file without one style of line endings needs the exact bytes.
    let code = |old: &str, body: &str| {
        let result = edit(old, "b").replacement(Some(body.as_bytes()));
        result.err().map(|e| e.code)
    };
    for (old, body) in [("a\nb", "a\r\nb\n"), ("a\r\nb", "a\nb\n")] {
        assert_eq!(code(old, body), Some("edit_no_match".into()));
    }
    for (old, body) in [("ab", "abcab"), ("aa", "aaa"), ("文文", "文文文")] {
        assert_eq!(
            edit(old, "b")
                .replacement(Some(body.as_bytes()))
                .err()
                .map(|e| e.code),
            Some("edit_ambiguous".into())
        );
    }
    assert!(edit("a", "b").replacement(None).is_err());
    assert!(edit("x", "AC").replacement(Some(b"[REDxTED]")).is_err());
    let write = |content: &str| Change::Write {
        path: "a".into(),
        content: content.into(),
    };
    assert_eq!(write("ok").replacement(None)?, b"ok");
    assert_eq!(write("ok").replacement(Some(before))?, b"ok");
    assert!(write("[REDACTED]").replacement(None).is_err());
    Ok(())
}

#[test]
fn an_edit_keeps_the_line_endings_of_a_crlf_file() -> Result {
    let edit = |old: &str, new: &str, body: &str| {
        let change = Change::Edit {
            path: "a".into(),
            old_string: old.into(),
            new_string: new.into(),
        };
        change.replacement(Some(body.as_bytes()))
    };
    let body = "one\r\ntwo\r\n\r\nlast";
    for (old, new, after) in [
        ("one\ntwo\n", "1\n2\n3\n", "1\r\n2\r\n3\r\n\r\nlast"),
        // One line becomes several.
        ("two", "2\n3", "one\r\n2\r\n3\r\n\r\nlast"),
        // The match starts or ends within a line ending.
        ("\ntwo", "", "one\r\n\r\nlast"),
        ("one\r", "1\r", "1\r\ntwo\r\n\r\nlast"),
        // CRLF in the edit stays as it is, also next to LF.
        ("one\r\ntwo\n", "1\r\n2\n", "1\r\n2\r\n\r\nlast"),
    ] {
        assert_eq!(edit(old, new, body)?, after.as_bytes(), "{old:?}");
    }
    let code = |old: &str, body: &str| edit(old, "x", body).err().map(|e| e.code);
    assert_eq!(code("two\none", body), Some("edit_no_match".into()));
    assert_eq!(
        code("a\nb", "a\r\nb\r\na\r\nb"),
        Some("edit_ambiguous".into())
    );
    // Elsewhere the new text is written as given.
    assert_eq!(edit("a", "b\r\nc", "a\n")?, b"b\r\nc\n");
    assert_eq!(edit("a", "b\nc", "a\r\nd\n")?, b"b\nc\r\nd\n");
    assert_eq!(edit("a", "b\nc", "a")?, b"b\nc");
    Ok(())
}

#[test]
fn a_truncated_read_observes_the_version_but_has_no_complete_output() -> Result {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let observer = seen.clone();
    let tools = read_tracked(
        root,
        Arc::new(move |read| {
            if let Ok(mut log) = observer.lock() {
                log.push((
                    read.path.to_owned(),
                    read.bytes.to_owned(),
                    read.complete_output.is_some(),
                ));
            }
        }),
    )?;
    let text = format!("marker\r\n{}tail", "文".repeat(MAX_OUTPUT));
    fs::write(root.join("a"), &text)?;
    assert!(search(&tools, "marker")?.ok);
    assert!(!read(&tools, "missing")?.ok);
    assert!(seen.lock().map_err(|_| "lock")?.is_empty());
    assert!(read(&tools, "a")?.output.contains("[truncated]"));
    fs::write(root.join("a"), "changed")?;
    assert_eq!(
        *seen.lock().map_err(|_| "lock")?,
        [("a".to_owned(), text.into_bytes(), false)]
    );
    Ok(())
}

#[test]
fn current_requires_a_pinned_project_and_checks_new_paths_before_reporting_absence() -> Result {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("project");
    fs::create_dir_all(root.join("src"))?;
    fs::write(root.join("src/.gitignore"), "ignored\n")?;
    fs::write(root.join("src/a"), "x\r\n")?;
    fs::write(root.join("src/binary"), [0xff])?;
    fs::write(tmp.path().join("outside"), "not project data")?;
    fs::hard_link(tmp.path().join("outside"), root.join("hard"))?;
    symlink_dir(tmp.path(), root.join("alias"))?;
    let project = Project::open(&root)?;
    assert_eq!(project.current("src/a")?, Some(b"x\r\n".to_vec()));
    assert_eq!(project.current("src/new")?, None);
    for path in [
        "src/ignored",
        "src/binary",
        "hard",
        "alias/new",
        "../outside",
        "src/.env",
        "src/.gitignore",
        "missing/subfile",
    ] {
        assert!(project.current(path).is_err(), "{path}");
    }
    fs::rename(&root, tmp.path().join("moved"))?;
    fs::create_dir(&root)?;
    assert!(project.current("new").is_err());
    Ok(())
}
