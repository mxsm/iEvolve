//! A writable child's private project copy. Only proposed text crosses back.
use super::{Reads, Replacement, Result, comparison_key, error, failure, unavailable};
use ievolve_core::{Tool, ToolCall, ToolOutput};
use ievolve_store::redact::redact;
use ievolve_tools::{Change, Editor, Project};
use ievolve_workspace::Workspace;
use secrecy::SecretString;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::Path,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct State {
    reads: Reads,
    edited: BTreeMap<String, Vec<u8>>,
    size: Size,
}

// Apply the sandbox snapshot limits both on import and after each draft edit.
#[derive(Default)]
struct Size {
    files: usize,
    names: usize,
    bytes: usize,
}

impl Size {
    fn replacing(&self, name: &str, before: Option<&[u8]>, after: &[u8]) -> Result<Self> {
        let new = usize::from(before.is_none());
        let size = Self {
            files: self.files + new,
            names: self.names + new * name.len(),
            bytes: self.bytes - before.map_or(0, <[u8]>::len) + after.len(),
        };
        if size.files > 2048
            || size.names > 256 * 1024
            || size.bytes > 32 * 1024 * 1024
            || name.split('/').any(|part| part.len() > 255)
            || after.len() > 1024 * 1024
        {
            return Err(error("draft_too_large"));
        }
        Ok(size)
    }
}

pub(crate) struct Draft {
    project: Project,
    original: BTreeMap<String, Vec<u8>>,
    state: Mutex<State>,
    key: SecretString,
    directory: tempfile::TempDir,
}

impl Draft {
    pub(crate) fn new(staged: Vec<(String, String)>, key: SecretString) -> Result<Arc<Self>> {
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let directory = builder
            .prefix("ievolve-draft-")
            .rand_bytes(16)
            .tempdir()
            .map_err(unavailable)?;
        let root = directory.path().join("project");
        fs::create_dir(&root).map_err(unavailable)?;
        let mut original = BTreeMap::new();
        let mut state = State::default();
        for (name, text) in staged {
            // Ignore files must be present for readers and new-file checks,
            // but the editing API never permits them as a write target.
            let leaf = name.rsplit('/').next().unwrap_or_default();
            if leaf.eq_ignore_ascii_case(".gitignore") {
                let parent = &name[..name.len() - leaf.len()];
                Change::validate_write(&format!("{parent}ignorefile"), "")?;
            } else {
                Change::validate_write(&name, "")?;
            }
            if redact(&name, &key) != name
                || redact(&text, &key) != text
                || text.contains('\0')
                || ievolve_tools::sensitive_snapshot_file(Path::new(&name), text.as_bytes())
            {
                return Err(error("invalid_content"));
            }
            state.size = state.size.replacing(&name, None, text.as_bytes())?;
            let path = root.join(&name);
            fs::create_dir_all(path.parent().ok_or_else(|| error("invalid_path"))?)
                .map_err(unavailable)?;
            fs::File::create_new(path)
                .and_then(|mut file| file.write_all(text.as_bytes()))
                .map_err(unavailable)?;
            original.insert(name, text.into_bytes());
        }
        Ok(Arc::new(Self {
            project: Project::open(&root)?,
            original,
            state: Mutex::new(state),
            key,
            directory,
        }))
    }

    pub(crate) fn tools(self: &Arc<Self>) -> Result<Vec<Arc<dyn Tool>>> {
        let owner = self.clone();
        let mut tools = ievolve_tools::read_tracked(
            &self.directory.path().join("project"),
            Arc::new(move |read| {
                if let Ok(mut state) = owner.state.lock() {
                    state.reads.observe(read);
                }
            }),
        )?;
        tools.extend(
            ievolve_tools::editing(self.clone())?
                .into_iter()
                .filter(|tool| matches!(tool.spec().name.as_str(), "edit" | "write")),
        );
        Ok(tools)
    }

    pub(crate) fn delivered(
        &self,
        items: &[ievolve_core::Item],
    ) -> std::result::Result<(), ievolve_core::ModelError> {
        self.state
            .lock()
            .map_err(|_| ievolve_core::ModelError::InvalidItem)?
            .reads
            .delivered(items)
    }

    pub(crate) fn proposal(&self) -> Result<Vec<Replacement>> {
        let state = self.state.lock().map_err(unavailable)?;
        let mut batch = Vec::new();
        for (name, after) in &state.edited {
            if self.project.current(name)?.as_ref() != Some(after) {
                return Err(error("draft_conflict"));
            }
            let before = self.original.get(name);
            if before != Some(after) {
                batch.push(Replacement {
                    path: name.clone(),
                    before: before.cloned(),
                    after: after.clone(),
                });
            }
        }
        Ok(batch)
    }
}

impl Editor for Draft {
    fn perform(&self, call: &ToolCall, action: Change) -> Result<ToolOutput> {
        let name = match &action {
            Change::Write { path, .. } | Change::Edit { path, .. } => path,
            Change::Check { .. } => return Err(error("invalid_tool")),
        };
        if name.eq_ignore_ascii_case(crate::verification::CONFIG)
            || redact(name, &self.key) != *name
            || redact(call.arguments.get(), &self.key) != call.arguments.get()
        {
            return Ok(failure("This change is not allowed."));
        }
        let mut state = self.state.lock().map_err(unavailable)?;
        let Ok(current) = self.project.current(name) else {
            return Ok(failure("File is unavailable for editing."));
        };
        let expected = state.edited.get(name).or_else(|| self.original.get(name));
        if current.as_ref() != expected {
            return Ok(failure("Read the current file before editing it."));
        }
        if let Err(reason) = state.reads.authorize(name, current.as_deref(), &action) {
            return Ok(failure(reason));
        }
        if current
            .as_deref()
            .is_some_and(|bytes| String::from_utf8_lossy(bytes).contains("[REDACTED]"))
        {
            return Ok(failure("A file containing masked text is read-only."));
        }
        let Ok(after) = action.replacement(current.as_deref()) else {
            return Ok(failure(
                "The edit must match one unique location and contain safe text.",
            ));
        };
        let text = std::str::from_utf8(&after).map_err(unavailable)?;
        if redact(text, &self.key) != text {
            return Ok(failure("The replacement contains sensitive text."));
        }
        let size = state.size.replacing(name, current.as_deref(), &after)?;
        let root = self.directory.path();
        Workspace::open(&root.join("project"), &root.join("shadow"))
            .map_err(unavailable)?
            .replace(Path::new(name), current.as_deref(), &after)
            .map_err(unavailable)?;
        state.size = size;
        state.reads.0.remove(&comparison_key(name));
        state.edited.insert(name.clone(), after);
        Ok(ToolOutput {
            ok: true,
            output: "Draft updated.".into(),
            image: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json, value::to_raw_value};

    type Test = std::result::Result<(), Box<dyn std::error::Error>>;

    async fn invoke(tools: &[Arc<dyn Tool>], name: &str, args: Value) -> Result<ToolOutput> {
        let call = ToolCall {
            call_id: "test".into(),
            name: name.into(),
            arguments: to_raw_value(&args).map_err(|_| error("invalid_call"))?,
        };
        let tool = tools
            .iter()
            .find(|t| t.spec().name == name)
            .ok_or_else(|| error("missing_tool"))?;
        tool.run(&call).await
    }

    fn deliver(draft: &Draft, output: &str) -> Test {
        let item = ievolve_core::Item {
            raw: to_raw_value(
                &json!({"type":"function_call_output","call_id":"test","output":output}),
            )?,
        };
        draft.delivered(&[item]).map_err(|_| "delivery failed")?;
        Ok(())
    }

    #[test]
    fn snapshot_limits_apply_to_the_result_of_each_edit() -> Test {
        let full = Size {
            files: 2048,
            names: 256 * 1024,
            bytes: 32 * 1024 * 1024,
        };
        assert!(full.replacing("new", None, b"").is_err());
        assert!(full.replacing("old", Some(b"1"), b"12").is_err());
        let smaller = full.replacing("old", Some(b"12"), b"1")?;
        assert_eq!(smaller.bytes, full.bytes - 1);
        assert_eq!(smaller.names, full.names);
        assert_eq!(smaller.files, full.files);
        assert!(
            Size::default()
                .replacing(&"a".repeat(256), None, b"")
                .is_err()
        );
        assert!(
            Size::default()
                .replacing("large", None, &vec![0; 1024 * 1024 + 1])
                .is_err()
        );
        Ok(())
    }

    #[tokio::test]
    async fn draft_overwrite_rejects_truncated_masked_and_missing_results() -> Test {
        let text = format!("heading\r\n{}tail", "文".repeat(2000));
        let draft = Draft::new(
            vec![("long".into(), text), ("short".into(), "hello".into())],
            "test-secret".into(),
        )?;
        let tools = draft.tools()?;
        let partial = invoke(&tools, "read", json!({"path":"long"})).await?;
        assert!(partial.output.contains("[truncated]"));
        deliver(&draft, &partial.output)?;
        assert!(
            !invoke(&tools, "write", json!({"path":"long","content":"loss"}))
                .await?
                .ok
        );
        let short = invoke(&tools, "read", json!({"path":"short"})).await?;
        deliver(&draft, "1: [REDACTED]\n")?;
        let write = json!({"path":"short","content":"loss"});
        assert!(!invoke(&tools, "write", write.clone()).await?.ok);
        invoke(&tools, "read", json!({"path":"short"})).await?;
        draft.delivered(&[]).map_err(|_| "delivery failed")?;
        deliver(&draft, &short.output)?;
        assert!(!invoke(&tools, "write", write).await?.ok);
        assert!(draft.proposal()?.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn unexpected_changes_in_the_copy_cannot_enter_a_proposal() -> Test {
        let draft = Draft::new(Vec::new(), "test-secret".into())?;
        let tools = draft.tools()?;
        let write = json!({"path":"file", "content":"first"});
        assert!(invoke(&tools, "write", write.clone()).await?.ok);
        let path = draft.directory.path().join("project/file");
        fs::write(&path, "unexpected")?;
        assert!(invoke(&tools, "read", json!({"path":"file"})).await?.ok);
        assert!(!invoke(&tools, "write", write).await?.ok);
        assert_eq!(fs::read(path)?, b"unexpected");
        assert!(matches!(draft.proposal(), Err(e) if e.code == "draft_conflict"));
        Ok(())
    }

    #[tokio::test]
    async fn separate_read_sets_and_only_final_changes_leave_the_copy() -> Test {
        let files = vec![("src/lib.rs".into(), "one".into())];
        let a = Draft::new(files.clone(), "test-secret".into())?;
        let b = Draft::new(files, "test-secret".into())?;
        let tools = a.tools()?;
        assert_eq!(
            tools
                .iter()
                .map(|t| t.spec().name.as_str())
                .collect::<Vec<_>>(),
            [
                "read",
                "search",
                "read_range",
                "search_scope",
                "edit",
                "write"
            ]
        );
        let read = json!({"path":"src/lib.rs"});
        let edit = json!({"path":"src/lib.rs", "old_string":"one", "new_string":"two"});
        assert!(invoke(&tools, "search", json!({"query":"one"})).await?.ok);
        assert!(!invoke(&tools, "edit", edit.clone()).await?.ok);
        assert!(invoke(&tools, "read", read.clone()).await?.ok);
        assert!(!invoke(&b.tools()?, "edit", edit.clone()).await?.ok);
        assert!(invoke(&tools, "edit", edit).await?.ok);
        assert!(b.proposal()?.is_empty());
        assert!(
            invoke(&b.tools()?, "read", read.clone())
                .await?
                .output
                .contains("one")
        );
        let write = json!({"path":"src/lib.rs", "content":"three"});
        assert!(!invoke(&tools, "write", write.clone()).await?.ok);
        let result = invoke(&tools, "read", read.clone()).await?;
        assert!(result.output.contains("two"));
        assert!(!invoke(&tools, "write", write.clone()).await?.ok);
        deliver(&a, &result.output)?;
        assert!(invoke(&tools, "write", write).await?.ok);
        assert!(
            invoke(
                &tools,
                "write",
                json!({"path":"src/new.rs","content":"new"})
            )
            .await?
            .ok
        );
        let batch = a.proposal()?;
        assert_eq!(batch.len(), 2);
        assert_eq!(batch[0].path, "src/lib.rs");
        assert_eq!(batch[0].before.as_deref(), Some(b"one".as_slice()));
        assert_eq!(batch[0].after, b"three");
        assert_eq!(batch[1].before, None);
        assert_eq!(batch[1].after, b"new");
        deliver(&a, &invoke(&tools, "read", read).await?.output)?;
        assert!(
            invoke(
                &tools,
                "write",
                json!({"path":"src/lib.rs","content":"one"})
            )
            .await?
            .ok
        );
        let batch = a.proposal()?;
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].path, "src/new.rs");
        Ok(())
    }

    #[tokio::test]
    async fn a_draft_rejects_ignored_files_check_changes_and_sensitive_content() -> Test {
        let a = Draft::new(
            vec![(".gitignore".into(), "blocked\n".into())],
            "test-secret".into(),
        )?;
        let tools = a.tools()?;
        for (path, content) in [
            ("blocked", "x"),
            ("ievolve-checks.json", "[]"),
            (".env", "x"),
            ("secret", "test-secret"),
            ("secret", "[REDACTED]"),
            ("../outside", "x"),
            (".gitignore", ""),
            ("test-secret", "x"),
        ] {
            assert!(
                !invoke(&tools, "write", json!({"path":path,"content":content}))
                    .await
                    .is_ok_and(|o| o.ok),
                "{path}"
            );
        }
        assert!(a.proposal()?.is_empty());
        Ok(())
    }

    #[test]
    fn a_draft_rejects_invalid_staging_paths_and_duplicates() -> Test {
        for name in [
            "../outside",
            "ignored/.env",
            "file:stream",
            ".git/config",
            "x/../link",
        ] {
            assert!(Draft::new(vec![(name.into(), "x".into())], "".into()).is_err());
        }
        let row: (String, String) = ("file".into(), "one".into());
        assert!(Draft::new(vec![row.clone(), row], "".into()).is_err());
        Ok(())
    }

    #[tokio::test]
    async fn a_masked_file_is_read_only_and_unrelated_text_remains_editable() -> Test {
        let files = vec![
            ("settings".into(), "key=[REDACTED]".into()),
            ("lib".into(), "public".into()),
        ];
        let draft = Draft::new(files, "test-secret".into())?;
        let tools = draft.tools()?;
        let masked = invoke(&tools, "read", json!({"path":"settings"})).await?;
        assert!(masked.ok && masked.output.contains("[REDACTED]"));
        deliver(&draft, &masked.output)?;
        assert!(
            !invoke(
                &tools,
                "write",
                json!({"path":"settings","content":"different"})
            )
            .await?
            .ok
        );
        deliver(
            &draft,
            &invoke(&tools, "read", json!({"path":"lib"})).await?.output,
        )?;
        assert!(
            invoke(&tools, "write", json!({"path":"lib","content":"changed"}))
                .await?
                .ok
        );
        assert_eq!(draft.proposal()?.len(), 1);
        Ok(())
    }
}
