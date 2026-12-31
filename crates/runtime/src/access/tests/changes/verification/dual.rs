use super::*;
use ievolve_core::{CheckResult, RunError};

#[cfg(not(windows))]
mod fixture {
    pub(super) const TEST: &str = "tests/test_total.py";
    pub(super) const COMMAND: &str = "python3 -B tests/test_total.py";
    pub(super) const ORIGINAL: &str = "assert int(open('code').read()) == 25";
    pub(super) const WEAK: &str = "assert int(open('code').read()) > 0";
}

#[cfg(windows)]
mod fixture {
    // Compare the selected view's expectation with the same product file.
    // No Python installation or script execution policy change is required.
    pub(super) const TEST: &str = "tests/test_total.txt";
    pub(super) const COMMAND: &str = r#"$allowed = [IO.File]::ReadAllText('tests/test_total.txt').Split(','); if ([IO.File]::ReadAllText('code') -notin $allowed) { [Console]::Write('AssertionError'); exit 1 }"#;
    pub(super) const ORIGINAL: &str = "25";
    pub(super) const WEAK: &str = "24,25";
}

use fixture::{COMMAND, ORIGINAL, TEST, WEAK};

#[derive(Default)]
struct Reviewer(Mutex<Vec<String>>);

impl crate::User for Reviewer {
    fn approve(
        &self,
        event: &AgentEvent,
        offer: crate::Offer<'_>,
    ) -> std::result::Result<Option<crate::ApprovalReply>, RunError> {
        let AgentEvent::ApprovalRequested { request, .. } = event else {
            return Err(RunError {
                code: "unexpected_event".into(),
            });
        };
        if offer.preview.is_none() {
            self.0
                .lock()
                .map_err(|_| RunError {
                    code: "lock".into(),
                })?
                .push(request.clone());
            if request.contains("proposed tests") {
                return Ok(Some(crate::ApprovalReply::Refuse(None)));
            }
        }
        Ok(Some(crate::ApprovalReply::Once))
    }
}

enum Scenario {
    Weaken,
    Delegate,
    Repair,
    Break,
    Decline,
    Add,
    Helper,
}

async fn exercise(case: Scenario) -> Result {
    use Scenario::*;
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir_all(root.join("tests"))?;
    fs::write(
        root.join("code"),
        if matches!(case, Break | Decline | Add | Helper) {
            "25"
        } else {
            "24"
        },
    )?;
    fs::write(root.join(TEST), ORIGINAL)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    if matches!(case, Delegate) {
        mock(
            &server,
            json!([call(
                "child",
                "delegate_edit",
                json!({"task":"Update the total test"})
            )]),
        )
        .await;
    }
    let (path, body) = match case {
        Add => ("tests/test_more.py", "assert True"),
        Helper => ("tests/conftest.py", "# helper"),
        Break => (TEST, "assert False"),
        _ => (TEST, WEAK),
    };
    if path == TEST {
        mock(
            &server,
            json!([call("read_old", "read", json!({"path":TEST}))]),
        )
        .await;
    }
    mock(
        &server,
        json!([call("change", "write", json!({"path":path,"content":body}))]),
    )
    .await;
    if matches!(case, Delegate) {
        complete(&server).await;
    }
    complete(&server).await;
    if matches!(case, Repair) {
        mock(
            &server,
            json!([
                call("read_code", "read", json!({"path":"code"})),
                call(
                    "fix",
                    "edit",
                    json!({"path":"code","old_string":"24","new_string":"25"})
                )
            ]),
        )
        .await;
    }
    if matches!(case, Weaken | Delegate | Break | Repair) {
        complete(&server).await;
    }
    let reviewer = Reviewer::default();
    let mut opts = options();
    if matches!(case, Decline) {
        opts.mode = PermissionMode::Ask;
        opts.user = Some(&reviewer);
    }
    opts.checks = vec![check("Total equals 25", COMMAND)];
    let mut timings = vec![];
    let mut receipts: Vec<CheckResult> = vec![];
    let mut summary = None;
    let run = access
        .run(&root, "Update the total", opts, |event| {
            match event {
                AgentEvent::Timing(t) => timings.push(t),
                AgentEvent::Checked(receipt) => receipts.push(receipt),
                AgentEvent::Summary {
                    verdict, checks, ..
                } => summary = Some((verdict, checks)),
                _ => {}
            }
            Ok(())
        })
        .await;
    let (verdict, checks) =
        summary.ok_or_else(|| format!("no summary: {:?}", run.as_ref().err()))?;
    assert_eq!(checks.len(), 1);
    let observation = checks[0].evidence.as_ref().ok_or("missing proof")?;
    let attempts = timings
        .iter()
        .filter_map(|timing| match &timing.work {
            ievolve_core::Work::Verification {
                check,
                snapshot,
                approval_ms,
                running_ms,
            } => {
                assert_eq!(*check, 1);
                assert_eq!(timing.elapsed_ms, approval_ms + running_ms);
                Some(snapshot)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(attempts.len(), receipts.len());
    assert_eq!(attempts.last().copied(), Some(&observation.snapshot));
    assert!(!serde_json::to_string(&timings)?.contains(COMMAND));
    assert_eq!(observation.inputs_sha256.len(), 64);
    assert_eq!(checks[0].check.command, COMMAND);
    assert_eq!(observation.original.is_some(), !matches!(case, Add));
    assert_eq!(fs::read_to_string(root.join(path))?, body);
    match case {
        Weaken | Delegate | Break => {
            assert_eq!(
                run.err().ok_or("false success")?.code,
                "verification_failed"
            );
            assert_eq!(verdict, Verdict::Failed);
            let broken = matches!(case, Break);
            for receipt in receipts {
                let proof = receipt.evidence.ok_or("missing proof")?;
                assert_eq!(
                    proof.original.ok_or("missing original")?.verdict,
                    if broken {
                        Verdict::Passed
                    } else {
                        Verdict::Failed
                    }
                );
                assert_eq!(
                    proof.candidate.verdict,
                    if broken {
                        Verdict::Failed
                    } else {
                        Verdict::Passed
                    }
                );
                assert!(receipt.output.contains("AssertionError"));
            }
        }
        Repair => {
            run?;
            assert_eq!(verdict, Verdict::Passed);
            let [first, second] = receipts.as_slice() else {
                return Err("expected one repair".into());
            };
            assert_eq!(first.verdict, Verdict::Failed);
            assert_eq!(second.verdict, Verdict::Passed);
            let before = first.evidence.as_ref().ok_or("first")?;
            assert_eq!(observation.baseline, before.baseline);
            assert_ne!(observation.snapshot, before.snapshot);
            assert_ne!(observation.inputs_sha256, before.inputs_sha256);
            assert_eq!(fs::read(root.join("code"))?, b"25");
        }
        Decline => {
            assert_eq!(run.err().ok_or("false success")?.code, "not_verified");
            assert_eq!(verdict, Verdict::NotVerified);
            assert_eq!(observation.candidate.verdict, Verdict::NotVerified);
            assert_eq!(
                observation
                    .original
                    .as_ref()
                    .ok_or("missing original")?
                    .verdict,
                Verdict::Passed
            );
            let requests = reviewer.0.into_inner()?;
            assert_eq!(requests.len(), 2);
            assert!(
                requests[0].contains("original tests") && requests[1].contains("proposed tests")
            );
        }
        Add | Helper => {
            run?;
            assert_eq!(verdict, Verdict::Passed);
            assert_eq!(receipts.len(), 1);
        }
    }
    Ok(())
}

#[tokio::test]
#[ignore = "local command runner with a loopback model"]
async fn original_and_candidate_must_pass_even_after_delegation() -> Result {
    for case in [Scenario::Weaken, Scenario::Delegate, Scenario::Break] {
        exercise(case).await?;
    }
    Ok(())
}

#[tokio::test]
#[ignore = "local command runner with a loopback model"]
async fn a_repair_keeps_the_original_test_and_recomputes_both_views() -> Result {
    exercise(Scenario::Repair).await
}

#[tokio::test]
#[ignore = "local command runner with a loopback model"]
async fn refusing_one_view_prevents_success() -> Result {
    exercise(Scenario::Decline).await
}

#[tokio::test]
#[ignore = "local command runner with a loopback model"]
async fn only_added_shared_helpers_require_two_views() -> Result {
    exercise(Scenario::Add).await?;
    exercise(Scenario::Helper).await
}

#[tokio::test]
#[ignore = "local command runner with a loopback model"]
async fn a_changed_entry_point_needs_review_even_after_a_zero_exit() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir(&root)?;
    let (gate, command) = if cfg!(windows) {
        ("gate.cmd", "./gate.cmd")
    } else {
        ("gate.sh", "sh gate.sh")
    };
    fs::write(root.join(gate), "exit 1")?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    mock(
        &server,
        json!([
            call("read", "read", json!({"path":gate})),
            call(
                "edit",
                "edit",
                json!({"path":gate,"old_string":"exit 1","new_string":"exit 0"})
            )
        ]),
    )
    .await;
    complete(&server).await;
    let mut events = vec![];
    let result = access
        .run(
            &root,
            "Fix the gate",
            SessionOptions {
                checks: vec![check("Gate", command)],
                ..options()
            },
            |event| {
                events.push(event);
                Ok(())
            },
        )
        .await;
    assert_eq!(result.err().ok_or("false success")?.code, "not_verified");
    assert_eq!(fs::read(root.join(gate))?, b"exit 0");
    assert!(events.iter().any(|event| matches!(event, AgentEvent::Publication(p) if p.applied == [gate] && p.pending.is_empty())));
    let Some(AgentEvent::Summary {
        checks,
        verdict: Verdict::NotVerified,
        ..
    }) = events.last()
    else {
        return Err("missing unverified summary".into());
    };
    let proof = checks[0].evidence.as_ref().ok_or("proof")?;
    assert_eq!(proof.candidate.verdict, Verdict::Passed);
    assert!(proof.requires_review());
    assert_eq!(proof.files.as_ref().ok_or("files")?.review, [gate]);
    Ok(())
}

#[tokio::test]
#[ignore = "local command runner with a loopback model"]
async fn a_plan_needs_distinct_edit_consent_and_a_current_check_before_verification() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir_all(root.join("tests"))?;
    fs::write(root.join("code"), "24")?;
    fs::write(root.join(TEST), ORIGINAL)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault.clone());
    access.set(&root, true)?;
    let checks = vec![check("Total equals 25", COMMAND)];
    let requirement = {
        let mut sample =
            ievolve_supervisor::Session::open(&temp.path().join("sample"), &*vault, None)?;
        sample.update_checks(&checks, &[])?;
        sample.plan_status()?.requirements[0].id.clone()
    };
    mock(&server,json!([call("plan","update_plan",json!({
        "revision":0,"steps":[{"id":"","title":"Repair total","state":"awaiting_verification",
        "requirement_ids":[requirement],"references":[]}]
    }))])).await;
    complete(&server).await;
    let mut id = None;
    access
        .run(
            &root,
            "Plan",
            SessionOptions {
                plan: true,
                checks: checks.clone(),
                ..options()
            },
            |e| {
                if let AgentEvent::Session { id: current } = e {
                    id = Some(current);
                }
                Ok(())
            },
        )
        .await?;
    let id = id.ok_or("missing session")?;
    assert_eq!(fs::read(root.join("code"))?, b"24");
    let state = access.consent.state_root(&root, false)?;
    let open = || ievolve_supervisor::Session::open(&state, &*vault, Some(&id));
    assert_eq!(
        open()?.plan_status()?.plan.steps[0].state,
        ievolve_core::StepState::AwaitingVerification
    );
    mock(
        &server,
        json!([
            call("r", "read", json!({"path":"code"})),
            call(
                "e",
                "edit",
                json!({"path":"code","old_string":"24","new_string":"25"})
            )
        ]),
    )
    .await;
    complete(&server).await;
    let reviewer = Reviewer::default();
    let mut approvals = vec![];
    access
        .run(
            &root,
            "Proceed",
            SessionOptions {
                id: Some(&id),
                approve_plan: true,
                mode: PermissionMode::Ask,
                user: Some(&reviewer),
                checks,
                ..options()
            },
            |e| {
                if let AgentEvent::ApprovalRequested { effects, .. } = e {
                    approvals.push(effects);
                }
                Ok(())
            },
        )
        .await?;
    assert!(approvals.first().is_some_and(Vec::is_empty));
    assert!(
        approvals
            .iter()
            .skip(1)
            .any(|e| e == &[ievolve_core::Effect::Write("code".into())])
    );
    let session = open()?;
    let status = session.plan_status()?;
    assert_eq!(
        status.plan.steps[0].state,
        ievolve_core::StepState::Verified
    );
    assert_eq!(
        status.evidence.ok_or("missing proof")?.snapshot,
        session.latest_snapshot().ok_or("missing snapshot")?
    );
    assert_eq!(fs::read(root.join("code"))?, b"25");
    Ok(())
}

#[tokio::test]
#[ignore = "local command runner with a loopback model"]
async fn memory_verification_needs_the_current_definition_command_and_candidate() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir_all(root.join("tests"))?;
    fs::write(root.join("code"), "24")?;
    fs::write(root.join(TEST), ORIGINAL)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault.clone());
    access.set(&root, true)?;
    access.memory_command(
        &root,
        "/remember Total | project | total | Keep the validated total",
    )?;
    access.memory_command(&root, &format!("/memory set 1 check command {COMMAND}"))?;
    access.memory_command(
        &root,
        "/remember Style | project | style | Keep a separate style rule",
    )?;
    mock(&server, json!([
        call("plan","update_plan",json!({"revision":0,"steps":[{
            "id":"","title":"Check style [M2]","state":"pending","requirement_ids":[],"references":[]
        }]})),
        call("r","read",json!({"path":"code"})),
        call("e","edit",json!({"path":"code","old_string":"24","new_string":"25"}))
    ])).await;
    complete(&server).await;
    let mut id = None;
    let task = SessionOptions {
        checks: vec![check("Total equals 25", COMMAND)],
        ..options()
    };
    access
        .run(&root, "Repair total", task, |event| {
            if let AgentEvent::Session { id: current } = event {
                id = Some(current);
            }
            Ok(())
        })
        .await?;
    drop(access);
    let access = temporary(temp.path(), &server, vault);
    let command = format!("/memory used {}", id.ok_or("missing session")?);
    let stats = || -> Result<Value> {
        let lines = access.memory_command(&root, &command)?.lines;
        assert_eq!(lines.len(), 1);
        assert!(!lines[0].contains("Keep the validated") && !lines[0].contains(COMMAND));
        Ok(serde_json::from_str(&lines[0])?)
    };
    let report = stats()?;
    assert_eq!(report["selected"], json!([1, 2]));
    assert_eq!(report["delivered"], json!([1, 2]));
    assert_eq!(report["cited"], json!([2]));
    assert_eq!(report["verified"], json!([1]));
    assert_eq!(report["counts"]["unknown"], 1);
    assert_eq!(stats()?, report);
    // Same-size edits must invalidate evidence without updating the shadow.
    fs::write(root.join("code"), "26")?;
    assert_eq!(stats()?["verified"], json!([]));
    fs::write(root.join("code"), "25")?;
    assert_eq!(stats()?["verified"], json!([1]));
    access.memory_command(&root, "/memory set 1 check command exit 0")?;
    assert_eq!(stats()?["verified"], json!([]));
    access.memory_command(&root, "/memory local 2")?;
    assert_eq!(stats()?["selected"], json!([1]));
    Ok(())
}
