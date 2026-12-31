use super::*;
use crate::{
    changes::Files,
    desktop::{DiffSign, test_client},
};
use ievolve_core::{AgentEvent, ToolCall, ToolOutput};
use ievolve_supervisor::Session;
use std::fs;

type Test = Result<(), Box<dyn std::error::Error>>;

fn print(writer: &mut Session, id: &str, text: &str) -> Test {
    let call = ToolCall {
        call_id: id.into(),
        name: "shell".into(),
        arguments: serde_json::value::to_raw_value(&serde_json::json!({"command":"echo test"}))?,
    };
    writer.command_started(&call)?;
    writer.command_finished(
        id,
        &ToolOutput {
            ok: true,
            image: None,
            output: serde_json::json!({"exit":0,"output":text}).to_string(),
        },
    )?;
    Ok(())
}

#[test]
fn five_thousand_lines_stay_pinned_when_a_new_snapshot_inserts_a_file() -> Test {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("shop");
    fs::create_dir(&project)?;
    let client = test_client(temp.path());
    let root = client.consent.state_root(&project, true)?;
    let mut writer = Session::open(&root, &*client.credentials, None)?;
    let files = Files::open(&project, &root)?;
    let mut workspace = files.workspace()?;
    writer.checkpoint(&workspace.snapshot()?.to_string())?;
    let text = (1..=5000).map(|n| format!("row {n}\n")).collect::<String>();
    fs::write(project.join("rows.txt"), text)?;
    writer.snapshot_taken(&workspace.snapshot()?.to_string())?;
    let pages = client.session_pages(&project, writer.id())?;
    let entries = pages.files()?;
    let file = entries[0].as_ref().ok_or("expected a readable diff")?;
    assert_eq!(
        (
            file.data.name.as_str(),
            file.count,
            file.data.add,
            file.data.del
        ),
        ("rows.txt", 5000, 5000, 0)
    );
    let mut cursor = 0;
    while cursor < 5000 {
        let page = pages.diff(0, cursor, 137)?;
        assert_eq!((page.offset, page.total), (cursor, 5000));
        assert_eq!(page.rows.len(), 137.min((5000 - cursor) as usize));
        for row in page.rows {
            cursor += 1;
            assert!(matches!(row.sign, DiffSign::Added));
            assert_eq!(row.n, Some(cursor));
            assert_eq!(row.text, format!("row {cursor}"));
        }
        if cursor == 137 {
            fs::write(project.join("first.txt"), "new file\n")?;
            fs::write(project.join("rows.txt"), "replaced\n")?;
            writer.snapshot_taken(&workspace.snapshot()?.to_string())?;
        }
    }
    assert_eq!(cursor, 5000);
    assert!(pages.diff(0, u32::MAX, 5)?.rows.is_empty());
    assert!(pages.diff(1, 0, 100).is_err());
    assert!(pages.diff(0, 0, 0).is_err());
    assert!(pages.diff(0, 0, PAGE_LIMIT + 1).is_err());
    let latest = client.session_pages(&project, writer.id())?;
    assert_eq!(latest.files()?.len(), 2);
    assert_eq!(latest.diff(0, 0, 1)?.rows[0].text, "new file");
    assert_eq!(pages.diff(0, 0, 1)?.rows[0].text, "row 1");
    assert_eq!(fs::read_to_string(project.join("rows.txt"))?, "replaced\n");
    Ok(())
}

#[test]
fn appended_terminal_lines_and_numbered_cli_events_keep_their_original_offsets() -> Test {
    let temp = tempfile::tempdir()?;
    let client = test_client(temp.path());
    let repo = temp.path().join("shop");
    let other = temp.path().join("other");
    fs::create_dir(&repo)?;
    fs::create_dir(&other)?;
    let root = client.consent.state_root(&repo, true)?;
    let mut writer = Session::open(&root, &*client.credentials, None)?;
    writer.record_event(&AgentEvent::Text("one\nline".into()))?;
    print(&mut writer, "a", "\x1b[31mfirst\x1b[0m\r\nsecond")?;
    let pages = client.session_pages(&repo, writer.id())?;
    assert!(client.session_pages(&other, writer.id()).is_err());
    let first = pages.output(0, 1)?;
    assert_eq!((first.rows, first.total), (vec![String::from("first")], 2));
    writer.record_event(&AgentEvent::Notice("sent".into()))?;
    print(&mut writer, "b", "third\n")?;
    let fresh = client.session_pages(&repo, writer.id())?;
    assert_eq!(pages.output(1, 3)?.rows, ["second"]);
    assert_eq!(fresh.output(1, 3)?.rows, ["second", "third"]);
    assert_eq!(u64::from(pages.sequence()), 1);
    assert_eq!(u64::from(fresh.sequence()), 2);
    let events = client.events(&repo, writer.id(), 0)?;
    for (offset, item) in events.iter().enumerate() {
        let page = fresh.log(offset as u32, 1)?;
        assert_eq!(page.total, 2);
        assert_eq!(page.rows[0].text, serde_json::to_string(item)?);
        assert_eq!(page.rows[0].at, item.sequence.to_string());
    }
    assert!(fresh.output(0, PAGE_LIMIT + 1).is_err());
    assert!(fresh.log(0, 0).is_err());
    assert!(fresh.log(u32::MAX, 1)?.rows.is_empty());
    assert!(!root.join("workspace.lock").exists());
    Ok(())
}

#[test]
fn panel_uses_only_recorded_commands_and_the_current_check_attempt() -> Test {
    use crate::desktop::{CheckOutcome, CommandState, CriterionState, Desktop};
    use ievolve_core::{Check, CheckResult};
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("example");
    fs::create_dir(&project)?;
    let access = test_client(temp.path());
    let key = access.remember_project(&project)?;
    let root = access.consent.state_root(&project, true)?;
    let mut writer = Session::open(&root, &*access.credentials, None)?;
    let id = format!("{key}-{}", writer.id());
    let check = Check {
        shell: ievolve_core::CheckShell::PosixSh,
        requirement: "No regressions".into(),
        command: "run suite".into(),
    };
    writer.add_project_checks(std::slice::from_ref(&check))?;
    writer.record_event(&AgentEvent::Acceptance(vec![check.clone()]))?;
    writer.record_event(&AgentEvent::Text("All checks passed! Run upload".into()))?;
    writer.record_event(&AgentEvent::Plan(vec!["Inspect files".into()]))?;
    print(&mut writer, "one", "printed")?;
    let read = || {
        Desktop::new(access.clone())
            .session(&id)
            .map(|s| s.data.data)
    };
    let view = read()?;
    assert_eq!(view.commands.len(), 1);
    assert_eq!(view.commands[0].cmd, "echo test");
    assert!(matches!(view.commands[0].state, CommandState::Ok));
    assert_eq!(view.checks.total, 1);
    assert_eq!(view.checks.passed, 0);
    assert!(view.verdict.is_none());
    assert_eq!(view.criteria[0].from, "ievolve-checks.json");
    assert_eq!(view.plan.ok_or("missing plan")?, ["Inspect files"]);
    let result = CheckResult {
        evidence: None,
        check: check.clone(),
        verdict: Verdict::Passed,
        output: "ok".into(),
        started_ms: 1,
        duration_ms: 4,
    };
    writer.record_check(&result)?;
    writer.record_event(&AgentEvent::Checked(result.clone()))?;
    writer.record_event(&AgentEvent::Summary {
        changed: vec![],
        checks: vec![result.clone()],
        verdict: Verdict::NotVerified,
    })?;
    let view = read()?;
    assert_eq!(view.checks.passed, 1);
    assert!(matches!(view.verdict, Some(CheckOutcome::NotVerified)));
    assert_eq!(view.commands.len(), 1);
    writer.record_event(&AgentEvent::Acceptance(vec![check]))?;
    let view = read()?;
    assert_eq!(view.checks.passed, 0);
    assert!(view.verdict.is_none());
    let failed = CheckResult {
        verdict: Verdict::Failed,
        evidence: Some(Box::new(ievolve_core::CheckEvidence {
            baseline: "first".into(),
            snapshot: "second".into(),
            inputs_sha256: "f".repeat(64),
            original: Some(ievolve_core::CheckObservation {
                started_ms: 1,
                duration_ms: 2,
                verdict: Verdict::Failed,
            }),
            candidate: ievolve_core::CheckObservation {
                started_ms: 3,
                duration_ms: 2,
                verdict: Verdict::Passed,
            },
            files: Some(Box::new(ievolve_core::JudgingFiles {
                changed: vec!["tests/test.py".into()],
                ..Default::default()
            })),
        })),
        ..result
    };
    writer.record_event(&AgentEvent::Publication(ievolve_core::Publication {
        applied: vec!["tests/test.py".into()],
        ..Default::default()
    }))?;
    writer.record_event(&AgentEvent::Summary {
        changed: vec![],
        checks: vec![failed],
        verdict: Verdict::Failed,
    })?;
    writer.start_plan()?;
    writer.propose_plan("Review <script> literal")?;
    drop(writer);
    let final_view = read()?;
    assert_eq!(
        final_view.plan.ok_or("proposal")?,
        ["Review <script> literal"]
    );
    assert!(matches!(final_view.verdict, Some(CheckOutcome::Failed)));
    assert!(matches!(final_view.criteria[0].state, CriterionState::Bad));
    assert_eq!(final_view.checks.passed, 0);
    let proof = final_view.criteria[0]
        .verification
        .as_ref()
        .ok_or("no evidence")?;
    assert!(matches!(proof.original, Some(CheckOutcome::Failed)));
    assert!(matches!(proof.candidate, CheckOutcome::Passed));
    assert_eq!(
        final_view.publication.ok_or("publication")?.applied,
        ["tests/test.py"]
    );
    Ok(())
}

#[test]
fn a_reordered_diff_does_not_retarget_a_page() -> Test {
    use crate::desktop::{Desktop, DiffArgs, PageArgs};
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("example");
    fs::create_dir(&project)?;
    let access = test_client(temp.path());
    let key = access.remember_project(&project)?;
    let root = access.consent.state_root(&project, true)?;
    let mut writer = Session::open(&root, &*access.credentials, None)?;
    let files = Files::open(&project, &root)?;
    let mut workspace = files.workspace()?;
    fs::write(project.join("note"), "1\n2\n3\n4\n5\n6\n7\n")?;
    writer.checkpoint(&workspace.snapshot()?.to_string())?;
    fs::write(project.join("note"), "1\n2\n3\n4\n5\n6\neight\n")?;
    writer.snapshot_taken(&workspace.snapshot()?.to_string())?;
    let desktop = Desktop::new(access);
    let id = format!("{key}-{}", writer.id());
    let token = desktop.session(&id)?.data.files[0].token.clone();
    let page = || DiffArgs {
        source: None,
        page: PageArgs {
            id: id.clone(),
            offset: 3,
            limit: 1,
        },
        file: 0,
        token: token.clone(),
    };
    let row = desktop.diff(page())?.data.rows.remove(0);
    assert_eq!(row.n, Some(7));
    assert!(matches!(row.sign, DiffSign::Removed));
    let source = |side, offset| {
        let mut args = page();
        args.source = Some(side);
        args.page.offset = offset;
        desktop.diff(args)
    };
    let first = source(FileVersion::After, 0)?.data;
    assert_eq!((first.total, first.rows[0].n), (7, Some(1)));
    assert_eq!(first.rows[0].text, "1");
    assert!(matches!(first.rows[0].sign, DiffSign::Context));
    fs::write(project.join("note"), "unsaved")?;
    assert_eq!(source(FileVersion::Before, 6)?.data.rows[0].text, "7");
    assert_eq!(source(FileVersion::After, 6)?.data.rows[0].text, "eight");
    assert!(source(FileVersion::After, u32::MAX)?.data.rows.is_empty());
    fs::write(project.join("first"), "a\nb\nc\nd\n")?;
    writer.snapshot_taken(&workspace.snapshot()?.to_string())?;
    assert_eq!(desktop.session(&id)?.data.files.len(), 2);
    assert!(desktop.diff(page()).is_err());
    assert!(source(FileVersion::After, 0).is_err());
    Ok(())
}

#[test]
fn a_new_credential_cannot_be_reassembled_across_log_pages() -> Test {
    let temp = tempfile::tempdir()?;
    let client = test_client(temp.path());
    let project = temp.path().join("project");
    fs::create_dir(&project)?;
    let root = client.consent.state_root(&project, true)?;
    let mut writer = Session::open(&root, &*client.credentials, None)?;
    for fragment in ["synthetic-", "credential-", "only"] {
        writer.record_event(&AgentEvent::Text(fragment.into()))?;
        writer.record_event(&AgentEvent::Thinking(fragment.into()))?;
    }
    let pages = client.session_pages(&project, writer.id())?;
    let sample = "synthetic-credential-only";
    client
        .credentials
        .save(crate::access::NAME, &sample.into())?;
    for channel in 0..=1 {
        let mut combined = String::new();
        for offset in [channel, channel + 2, channel + 4] {
            let page = pages.log(offset, 1)?;
            let value: serde_json::Value = serde_json::from_str(&page.rows[0].text)?;
            let kind = if channel == 0 { "Text" } else { "Thinking" };
            combined.push_str(value["event"][kind].as_str().ok_or("missing text")?);
        }
        assert!(!combined.contains(sample));
        assert!(combined.contains("[REDACTED]"));
    }
    Ok(())
}

#[test]
fn a_saved_credential_or_new_holdout_cannot_be_read_from_an_open_page() -> Test {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    fs::create_dir(&project)?;
    let client = test_client(temp.path());
    let root = client.consent.state_root(&project, true)?;
    let mut writer = Session::open(&root, &*client.credentials, None)?;
    let files = Files::open(&project, &root)?;
    let mut workspace = files.workspace()?;
    writer.checkpoint(&workspace.snapshot()?.to_string())?;
    let sample = "synthetic-credential-only";
    fs::write(project.join("ordinary.txt"), sample)?;
    fs::write(project.join("secrets.json"), "{}")?;
    writer.snapshot_taken(&workspace.snapshot()?.to_string())?;
    print(&mut writer, "a", sample)?;
    writer.record_event(&AgentEvent::Text(sample.into()))?;
    let id = writer.id().to_owned();
    let pages = client.session_pages(&project, &id)?;
    assert!(pages.files()?[1].is_none());
    client
        .credentials
        .save(crate::access::NAME, &sample.into())?;
    assert!(pages.files()?[0].is_none());
    assert!(pages.diff(0, 0, 1).is_err());
    assert!(pages.diff(1, 0, 1).is_err());
    assert!(pages.file_page(0, 0, 1, Some(FileVersion::After)).is_err());
    assert!(pages.file_page(1, 0, 1, Some(FileVersion::Before)).is_err());
    assert!(!pages.log(0, 1)?.rows[0].text.contains(sample));
    assert!(!pages.output(0, 1)?.rows[0].contains(sample));
    drop(writer);
    let db = rusqlite::Connection::open(root.join("state.db"))?;
    db.execute(
        "UPDATE session SET evaluation_split='holdout' WHERE id=?1",
        [&id],
    )?;
    assert!(client.session_pages(&project, &id).is_err());
    assert!(pages.files().is_err());
    assert!(pages.log(0, 1).is_err());
    assert!(pages.output(0, 1).is_err());
    assert!(pages.diff(0, 0, 1).is_err());
    Ok(())
}
