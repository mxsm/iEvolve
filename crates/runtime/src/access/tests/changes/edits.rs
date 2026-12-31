use super::*;
use crate::evidence::{Evidence, Kind};

struct Project {
    access: CloudAccess,
    server: MockServer,
    root: PathBuf,
    calls: usize,
}

impl Project {
    /// Let the agent write some files, then return the session.
    async fn agent(&mut self, id: Option<&str>, files: &[(&str, &str)]) -> Result<String> {
        let mut reads = vec![];
        let mut items = vec![];
        for (path, content) in files {
            self.calls += 2;
            let read = format!("read-{}", self.calls);
            reads.push(call(&read, "read", json!({"path":path})));
            let write = format!("write-{}", self.calls);
            items.push(call(
                &write,
                "write",
                json!({"path":path,"content":content}),
            ));
        }
        if !items.is_empty() {
            mock(&self.server, json!(reads)).await;
            mock(&self.server, json!(items)).await;
        }
        complete(&self.server).await;
        let mut session = None;
        let next = SessionOptions {
            id,
            checks: vec![],
            ..options()
        };
        let _ = self
            .access
            .run(&self.root, "work", next, |event| {
                if let AgentEvent::Session { id } = event {
                    session = Some(id);
                }
                Ok(())
            })
            .await;
        for (path, content) in files {
            assert_eq!(fs::read_to_string(self.root.join(path))?, *content);
        }
        session.ok_or_else(|| "session".into())
    }

    fn edits(&self) -> Result<Vec<Evidence>> {
        let mut all = self.access.evidence(&self.root, None)?;
        all.retain(|e| e.kind == Kind::Edit);
        Ok(all)
    }
}

#[tokio::test]
#[ignore = "needs the local command runner and helper"]
async fn later_edits_to_files_of_the_agent_are_saved_once() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir_all(root.join("src"))?;
    for path in ["src/code", "note", "gone", "hidden"] {
        fs::write(root.join(path), "one\ntwo\n")?;
    }
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    let mut p = Project {
        access,
        server,
        root: root.clone(),
        calls: 0,
    };
    let edit = |path: &str, text: &str| fs::write(root.join(path), text);

    // Work and edits before the user agreed are not compared later.
    p.agent(None, &[("src/code", "early\n")]).await?;
    edit("src/code", "early\nmine\n")?;
    p.access.set_collection(&root, true)?;
    p.agent(None, &[]).await?;
    assert!(p.edits()?.is_empty());

    let first = p
        .agent(
            None,
            &[
                ("src/code", "one\nthree\n"),
                ("gone", "x\n"),
                ("hidden", "x\n"),
            ],
        )
        .await?;
    // Another session without edits in between, then the edits of the user.
    p.agent(None, &[]).await?;
    assert!(p.edits()?.is_empty());
    edit("src/code", &format!("one\nfour {FAKE}\n"))?;
    edit("note", "not a file of the agent\n")?;
    edit("hidden", "private\n")?;
    edit(".gitignore", "hidden\n")?;
    fs::remove_file(root.join("gone"))?;
    let second = p.agent(None, &[]).await?;
    let saved = p.edits()?;
    assert_eq!(saved.len(), 1);
    assert_eq!(
        (&*saved[0].session, &*saved[0].source),
        (&*first, "project")
    );
    assert!(saved[0].important && saved[0].sequence > 0);
    let text = &saved[0].text;
    assert!(text.contains("--- a/src/code\n+++ b/src/code\n"), "{text}");
    assert!(text.contains(" one\n-three\n+four [REDACTED]\n"), "{text}");
    assert!(text.contains("gone was deleted\n") && !text.contains(FAKE));
    assert!(!text.contains("note") && !text.contains("private") && !text.contains("hidden"));
    p.agent(None, &[]).await?;
    assert_eq!(p.edits()?.len(), 1);
    // The next edit is compared with the last one, not with the agent's text.
    edit("src/code", "four\n")?;
    p.agent(None, &[]).await?;
    let saved = p.edits()?;
    assert_eq!((saved.len(), &saved[1].session), (2, &first));
    assert!(saved[1].text.contains("+four\n") && !saved[1].text.contains("three"));

    // The agent of another session, undo and line endings are not edits.
    p.agent(Some(&second), &[("src/code", "five\n")]).await?;
    p.agent(None, &[]).await?;
    p.agent(Some(&second), &[("src/code", "six\n"), ("new", "x\n")])
        .await?;
    let message = p
        .access
        .events(&root, &second, 0)?
        .iter()
        .fold(0, |last, e| match e.event {
            AgentEvent::Checkpoint { message } => message,
            _ => last,
        });
    p.access.undo(&root, &second, message)?;
    assert_eq!(fs::read_to_string(root.join("src/code"))?, "five\n");
    p.agent(None, &[]).await?;
    edit("src/code", "five\r\n")?;
    p.agent(None, &[]).await?;
    assert_eq!(p.edits()?.len(), 2);

    // After undo, the older work of the agent still counts. Its undone file
    // does not. A long difference goes to an encrypted file.
    let long = (0..2000).map(|n| format!("line {n}\n")).collect::<String>();
    edit("src/code", &long)?;
    edit("new", "mine\n")?;
    p.agent(None, &[]).await?;
    let saved = p.edits()?;
    assert_eq!(saved.len(), 3);
    assert_eq!(saved[2].session, second);
    assert!(saved[2].text.contains("-five\n+line 0\n") && saved[2].text.contains("+line 1999\n"));
    assert!(!saved[2].text.contains("mine"));

    // Edits while collection is off stay unknown.
    p.access.set_collection(&root, false)?;
    edit("src/code", "off\n")?;
    p.agent(None, &[]).await?;
    p.access.set_collection(&root, true)?;
    p.agent(None, &[]).await?;
    assert_eq!(p.edits()?.len(), 3);
    Ok(())
}
