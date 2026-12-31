use super::*;
use ievolve_core::{Effect, RunError};

const WINDOWS_COMMAND: &str =
    "if (-not [IO.File]::ReadAllText('cart.js').Contains('totalCents(cart = [])')) { exit 7 }";

#[cfg(windows)]
const CART_COMMAND: &str = WINDOWS_COMMAND;

#[derive(Clone, Copy)]
enum Decision {
    Approve,
    RefuseWrite,
    ExternalEdit,
    RefuseCheck,
    MismatchedShell,
}

struct Reviewer<'a> {
    file: &'a Path,
    before: &'a str,
    after: &'a str,
    decision: Decision,
}

impl crate::User for Reviewer<'_> {
    fn interactive(&self) -> bool {
        true
    }

    fn approve(
        &self,
        event: &AgentEvent,
        offer: crate::Offer<'_>,
    ) -> std::result::Result<Option<crate::ApprovalReply>, RunError> {
        let Some(preview) = offer.preview else {
            assert!(!offer.file_only);
            return self.check(event);
        };
        assert!(offer.file_only && !offer.session);
        assert!(
            matches!(event, AgentEvent::ApprovalRequested { effects, .. }
            if effects.as_slice() == [Effect::Write("cart.js".into())])
        );
        assert_eq!(preview.path, "cart.js");
        assert_eq!(preview.before.as_deref(), Some(self.before));
        assert_eq!(preview.after, self.after);
        assert_eq!(
            fs::read_to_string(self.file).as_deref().ok(),
            Some(self.before)
        );
        match self.decision {
            Decision::RefuseWrite => {
                return Ok(Some(crate::ApprovalReply::Refuse(Some(
                    "keep cart.js".into(),
                ))));
            }
            Decision::ExternalEdit => {
                fs::write(self.file, self.before.replace("totalCents", "otherCents")).map_err(
                    |_| RunError {
                        code: "fixture_io".into(),
                    },
                )?;
            }
            _ => {}
        }
        Ok(Some(crate::ApprovalReply::Once))
    }
}

impl Reviewer<'_> {
    fn check(
        &self,
        event: &AgentEvent,
    ) -> std::result::Result<Option<crate::ApprovalReply>, RunError> {
        assert!(
            matches!(event, AgentEvent::ApprovalRequested { request, effects }
            if request.starts_with("run_check ") && request.contains(CART_COMMAND)
                && effects.as_slice() == [Effect::Unknown])
        );
        assert_eq!(
            fs::read_to_string(self.file).as_deref().ok(),
            Some(self.after)
        );
        Ok(Some(match self.decision {
            Decision::Approve => crate::ApprovalReply::Once,
            Decision::RefuseCheck => crate::ApprovalReply::Refuse(Some("skip the check".into())),
            _ => panic!("unpublished changes must not trigger verification"),
        }))
    }
}

async fn direct_edit(decision: Decision) -> Result {
    run_edit(decision, false).await
}

async fn run_edit(decision: Decision, tool_conflict: bool) -> Result {
    let temp = crate::toolchains::tool_fixture()?;
    let root = temp.path().join("cart");
    copy_cart(&root)?;
    let file = root.join("cart.js");
    let before = fs::read_to_string(&file)?;
    let after = before.replace("totalCents(cart)", "totalCents(cart = [])");
    let mut required = check("Empty cart default", CART_COMMAND);
    let mismatch = matches!(decision, Decision::MismatchedShell);
    let config = if mismatch {
        use ievolve_core::CheckShell;
        required.shell = match required.shell {
            CheckShell::PosixSh => CheckShell::PowerShell,
            CheckShell::PowerShell => CheckShell::PosixSh,
        };
        serde_json::to_vec(std::slice::from_ref(&required))?
    } else {
        serde_json::to_vec(&json!([{
            "requirement":required.requirement,
            "commands":{"posix-sh":super::CART_COMMAND,"powershell":WINDOWS_COMMAND}
        }]))?
    };
    fs::write(root.join("ievolve-checks.json"), config)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    access.set_collection(&root, true)?;
    if tool_conflict {
        let tool = root.join("tools");
        fs::create_dir(&tool)?;
        access.set_tool_folders(&root, &[tool.to_string_lossy().into_owned()])?;
    }
    mock(
        &server,
        json!([call("read", "read", json!({"path":"cart.js"}))]),
    )
    .await;
    mock(&server, json!([call("edit", "edit", json!({
        "path":"cart.js", "old_string":"totalCents(cart)", "new_string":"totalCents(cart = [])"
    }))])).await;
    complete(&server).await;
    let reviewer = Reviewer {
        file: &file,
        before: &before,
        after: &after,
        decision,
    };
    let task = SessionOptions {
        mode: PermissionMode::Ask,
        user: Some(&reviewer),
        checks: vec![],
        ..options()
    };
    let mut events = vec![];
    let result = access
        .run(
            &root,
            "Default the cart to an empty array.",
            task,
            |event| {
                events.push(event);
                Ok(())
            },
        )
        .await;
    let Some(AgentEvent::Session { id }) = events.first() else {
        return Err("missing session".into());
    };
    let published = mismatch || matches!(decision, Decision::Approve | Decision::RefuseCheck);
    assert!(events.contains(&AgentEvent::ToolFinished {
        id: "edit".into(),
        ok: published,
    }));
    let refusals = access
        .evidence(&root, None)?
        .into_iter()
        .filter(|e| e.kind == crate::evidence::Kind::Refusal)
        .count();
    assert_eq!(
        refusals,
        usize::from(matches!(
            decision,
            Decision::RefuseCheck | Decision::RefuseWrite
        ))
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, AgentEvent::ApprovalRequested { .. }))
            .count(),
        1 + usize::from(published && !mismatch && !tool_conflict)
    );
    if !published {
        result?;
        let expected = if matches!(decision, Decision::ExternalEdit) {
            before.replace("totalCents", "otherCents")
        } else {
            before
        };
        assert_eq!(fs::read_to_string(&file)?, expected);
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, AgentEvent::Checked(_) | AgentEvent::Summary { .. }))
        );
        return Ok(());
    }
    if mismatch || tool_conflict {
        let reason = if mismatch {
            "shell_mismatch"
        } else {
            "command_unavailable"
        };
        assert!(
            events
                .iter()
                .any(|event| matches!(event, AgentEvent::Checked(receipt)
            if receipt.check == required && receipt.duration_ms == 0
                && receipt.evidence.is_none() && receipt.output.contains(reason)))
        );
        assert!(!events.iter().any(|event| matches!(event,
            AgentEvent::ToolStarted { name, .. } if name == "run_check")));
    }
    let verdict = if mismatch || tool_conflict || matches!(decision, Decision::RefuseCheck) {
        assert!(result.is_err_and(|e| e.code == "not_verified"));
        Verdict::NotVerified
    } else {
        result?;
        Verdict::Passed
    };
    assert_eq!(fs::read_to_string(&file)?, after);
    assert!(
        matches!(events.last(), Some(AgentEvent::Summary { changed, checks, verdict: final_verdict })
        if changed == &["cart.js"] && *final_verdict == verdict && checks.len() == 1
            && checks[0].check == required && checks[0].verdict == verdict)
    );
    let branch = temp.path().join("fork");
    let child = access.fork(&root, id, 1, &branch)?;
    assert!(!access.check_consent(&branch));
    assert!(access.events(&branch, &child, 0)?.is_empty());
    assert_eq!(fs::read_to_string(branch.join("cart.js"))?, before);
    assert_eq!(fs::read_to_string(&file)?, after);
    access.undo(&root, id, 1)?;
    assert_eq!(fs::read_to_string(&file)?, before);
    Ok(())
}

#[tokio::test]
#[ignore = "runs the project check in the local command runner"]
async fn direct_cart_edit_and_check_require_separate_approval() -> Result {
    direct_edit(Decision::Approve).await?;
    direct_edit(Decision::RefuseCheck).await
}

#[tokio::test]
async fn refused_or_stale_cart_edits_cannot_start_verification() -> Result {
    direct_edit(Decision::RefuseWrite).await?;
    direct_edit(Decision::ExternalEdit).await
}

#[tokio::test]
async fn incompatible_check_cannot_prompt_run_or_pass_after_a_real_edit() -> Result {
    direct_edit(Decision::MismatchedShell).await
}

#[cfg(windows)]
#[tokio::test]
async fn a_failed_first_probe_after_an_edit_has_no_process_evidence() -> Result {
    run_edit(Decision::Approve, true).await
}
