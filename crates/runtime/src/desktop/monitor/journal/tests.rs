use crate::{
    changes::Files,
    desktop::{CheckOutcome, CriterionState, Desktop, Status, test_client},
};
use ievolve_core::{AgentEvent, Check, CheckResult, Usage, Verdict};
use ievolve_supervisor::Session;
use std::fs;

type Test = Result<(), Box<dyn std::error::Error>>;
#[test]
fn overview_and_evidence_share_the_session_attempt_and_cannot_follow_forgotten_projects() -> Test {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("shop");
    fs::create_dir(&project)?;
    let access = test_client(temp.path());
    let key = access.remember_project(&project)?;
    let root = access.consent.state_root(&project, true)?;
    let mut writer = Session::open(&root, &*access.credentials, None)?;
    let id = format!("{key}-{}", writer.id());
    let desktop = Desktop::new(access.clone());
    let check = Check {
        shell: ievolve_core::CheckShell::PosixSh,
        requirement: "Cart totals".into(),
        command: "verify".into(),
    };
    writer.add_project_checks(std::slice::from_ref(&check))?;
    writer.record_event(&AgentEvent::Acceptance(vec![check.clone()]))?;
    writer.display_input(
        "\n  Cart review synthetic-credential-only\nNever include the second line".into(),
    )?;
    let catalog = desktop.projects()?.data;
    let initial = catalog[0].sessions[0].revision.clone();
    let last = catalog[0].sessions[0]
        .when
        .as_deref()
        .ok_or("missing UTC time")?;
    assert!(last.ends_with('Z') && last.contains('T') && last.len() == 24);
    assert!(!serde_json::to_string(&catalog)?.contains("Cart review"));
    writer.record_event(&AgentEvent::Text("CLAIM_ALL_PASSED".into()))?;
    for (work, elapsed_ms) in [
        (ievolve_core::Work::Run, 3500),
        (ievolve_core::Work::Model, 6000),
        (ievolve_core::Work::Run, 850),
    ] {
        writer.record_event(&AgentEvent::Timing(ievolve_core::Timing {
            version: 1,
            run: 1,
            turn: 0,
            start_ms: 0,
            elapsed_ms,
            outcome: ievolve_core::TimingOutcome::Completed,
            work,
        }))?;
    }
    writer.record_event(&AgentEvent::Usage {
        tokens: Usage {
            input: 10,
            cached: 5,
            output: 7,
            reasoning: 2,
            ..Default::default()
        },
        usd_micros: None,
    })?;
    let mut result = CheckResult {
        evidence: None,
        check: check.clone(),
        verdict: Verdict::Passed,
        output: "first attempt".into(),
        started_ms: 1_750_000_000_000,
        duration_ms: 22,
    };
    let wrong = CheckResult {
        check: Check {
            shell: ievolve_core::CheckShell::PosixSh,
            requirement: check.requirement.clone(),
            command: "other".into(),
        },
        output: "unrelated".into(),
        ..result.clone()
    };
    writer.record_event(&AgentEvent::Checked(wrong))?;
    assert_eq!(desktop.evidence(&id)?.data.checks.passed, 0);
    writer.record_event(&AgentEvent::Checked(result.clone()))?;
    let live = desktop.overview()?.data;
    assert_eq!(live.running, 1);
    let task = live.tasks.first().ok_or("task missing")?;
    assert!(matches!(task.status, Status::Term));
    assert_eq!(task.can_interrupt, Some(false));
    assert_eq!(task.used, "17");
    assert_eq!(task.longest_run_ms.as_deref(), Some("3500"));
    assert_eq!(task.points.last().ok_or("point missing")?.passed, 1);
    assert!(task.verdict.is_none());
    assert_ne!(initial, desktop.projects()?.data[0].sessions[0].revision);
    result.verdict = Verdict::Failed;
    result.started_ms += 5000;
    result.output = "failure synthetic-credential-only".into();
    writer.record_event(&AgentEvent::Summary {
        changed: vec![],
        checks: vec![result],
        verdict: Verdict::Failed,
    })?;
    drop(writer);
    access
        .credentials
        .save(crate::access::NAME, &"synthetic-credential-only".into())?;
    let desk = Desktop::new(access.clone());
    let session = desk.session(&id)?;
    let report = desk.evidence(&id)?;
    let summary = desk.overview()?.data;
    let task = summary.tasks.first().ok_or("no history")?;
    assert_eq!(report.seq, session.seq);
    assert!(matches!(report.data.verdict, Some(CheckOutcome::Failed)));
    assert!(matches!(
        report.data.criteria[0].criterion.state,
        CriterionState::Bad
    ));
    assert_eq!(session.data.data.checks.passed, report.data.checks.passed);
    assert_eq!(report.data.checks.passed, 0);
    assert_eq!(
        task.points.iter().map(|p| p.passed).collect::<Vec<_>>(),
        [1, 0]
    );
    assert!(task.points[0].x < task.points[1].x);
    assert!(matches!(task.status, Status::Bad));
    let caption = task.caption.as_deref().ok_or("no display title")?;
    assert!(caption.starts_with("Cart review"));
    assert!(!caption.contains("second line"));
    let wire = serde_json::to_string(&(report, summary))?;
    assert!(wire.contains("failure"));
    for forbidden in [
        "CLAIM_ALL_PASSED",
        "unrelated",
        "first attempt",
        "synthetic-credential-only",
    ] {
        assert!(!wire.contains(forbidden));
    }
    assert!(access.forget_project(&key)?);
    assert!(desk.evidence(&id).is_err());
    assert!(desk.overview()?.data.tasks.is_empty());
    Ok(())
}

#[test]
fn evidence_keeps_unmapped_changes_separate_and_never_reads_working_tree_edits() -> Test {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("shop");
    fs::create_dir(&project)?;
    let access = test_client(temp.path());
    let key = access.remember_project(&project)?;
    let root = access.consent.state_root(&project, true)?;
    let mut writer = Session::open(&root, &*access.credentials, None)?;
    let id = format!("{key}-{}", writer.id());
    let check = Check {
        shell: ievolve_core::CheckShell::PosixSh,
        requirement: "cart.js".into(),
        command: "verify".into(),
    };
    writer.add_project_checks(std::slice::from_ref(&check))?;
    let files = Files::open(&project, &root)?;
    let mut workspace = files.workspace()?;
    writer.checkpoint(&workspace.snapshot()?.to_string())?;
    fs::write(project.join("cart.js"), "a\n")?;
    fs::write(project.join("other"), "b\n")?;
    writer.snapshot_taken(&workspace.snapshot()?.to_string())?;
    drop(workspace);
    drop(files);
    drop(writer);
    fs::write(project.join("other"), "post\nedit\n")?;
    let desktop = Desktop::new(access);
    let report = desktop.evidence(&id)?.data;
    assert_eq!(report.files.len(), 2);
    assert!(report.criteria[0].receipt.is_none());
    assert!(report.verdict.is_none());
    assert_eq!(report.files[1].criterion, None);
    assert_eq!(report.files[1].data.add, 1);
    assert_eq!(fs::read_to_string(project.join("other"))?, "post\nedit\n");
    let db = rusqlite::Connection::open(root.join("state.db"))?;
    db.execute("UPDATE session SET evaluation_split='holdout'", [])?;
    assert!(desktop.evidence(&id).is_err());
    assert!(desktop.overview()?.data.tasks.is_empty());
    Ok(())
}

#[test]
fn reader_summary_uses_latest_state_and_keeps_private_identifiers_out_of_the_view() -> Test {
    use super::ReaderState;
    use ievolve_core::{ChildState, ChildTask};
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("shop");
    fs::create_dir(&project)?;
    let access = test_client(temp.path());
    access.remember_project(&project)?;
    let root = access.consent.state_root(&project, true)?;
    let mut writer = Session::open(&root, &*access.credentials, None)?;
    let first = ChildTask {
        child: "private-reader-id".into(),
        baseline: "private-baseline".into(),
        state: ChildState::Running,
        requests: 0,
        tokens: Usage::default(),
        usd_micros: 0,
    };
    writer.record_event(&AgentEvent::Child(first.clone()))?;
    writer.record_event(&AgentEvent::Child(ChildTask {
        child: "other-reader".into(),
        ..first.clone()
    }))?;
    writer.record_event(&AgentEvent::Child(ChildTask {
        state: ChildState::Completed,
        requests: 3,
        tokens: Usage {
            input: 1200,
            output: 500,
            ..Usage::default()
        },
        usd_micros: 351,
        ..first
    }))?;
    let desktop = Desktop::new(access);
    let view = desktop.overview()?.data;
    let task = view.tasks.first().ok_or("task")?;
    assert_eq!(task.project.as_deref(), Some("shop"));
    assert!(task.when.is_some());
    let readers = task.readers.as_ref().ok_or("readers")?;
    assert_eq!(readers.len(), 2);
    assert!(matches!(readers[0].state, ReaderState::Completed));
    assert_eq!(readers[0].requests, 3);
    assert_eq!(readers[0].input, "1200");
    assert_eq!(readers[0].output, "500");
    assert_eq!(readers[0].usd_micros, "351");
    assert!(matches!(readers[1].state, ReaderState::Running));
    let serialized = serde_json::to_string(task)?;
    assert!(!serialized.contains("private-reader") && !serialized.contains("private-baseline"));
    drop(writer);
    let view = desktop.overview()?.data;
    let readers = view.tasks[0].readers.as_ref().ok_or("history")?;
    assert!(matches!(readers[1].state, ReaderState::Unconfirmed));
    Ok(())
}
