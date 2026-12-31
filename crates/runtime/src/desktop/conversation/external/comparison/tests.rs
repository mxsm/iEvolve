//! The runner substitutes only worker transport. The runner and publisher are real.
use super::*;
use crate::desktop::Action;
use crate::desktop::{Prompts, test_client};
use std::{fs, time::Instant};
type Test = std::result::Result<(), Box<dyn std::error::Error>>;

#[test]
fn comparisons_require_distinct_workers_and_never_use_the_sample_choice() -> Test {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("shop");
    fs::create_dir(&path)?;
    let access = test_client(tmp.path());
    let project = access.remember_project(&path)?;
    let desktop = Desktop::new(access);
    let view = desktop.comparison(&project)?.data;
    assert!(view.run.is_none());
    for workers in [
        vec![ExecutorId::Dsh, ExecutorId::Dsh],
        vec![ExecutorId::Pi],
        vec![ExecutorId::All, ExecutorId::Dsh],
        vec![ExecutorId::Dsh, ExecutorId::Codex],
    ] {
        let action = Action::Compare {
            project: project.clone(),
            text: "solve".into(),
            executors: workers,
            selection: Selection {
                revision: view.revision.clone(),
                omit: vec![],
            },
        };
        assert!(!matches!(desktop.act(action), ActionResult::Done { .. }));
    }
    assert!(!matches!(
        desktop.act(Action::Choose { who: "Pi".into() }),
        ActionResult::Done { .. }
    ));
    assert!(desktop.comparison(&project)?.data.run.is_none());
    assert!(desktop.projects()?.data[0].sessions.is_empty());
    Ok(())
}

#[test]
#[ignore = "runs each proposal against a pristine local runner copy"]
fn only_the_chosen_proposal_can_publish_on_the_original_baseline() -> Test {
    for case in ["choose", "concurrent", "decline", "missing", "different"] {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("shop");
        fs::create_dir(&path)?;
        let path = path.canonicalize()?;
        let access = test_client(tmp.path());
        access
            .credentials
            .save(crate::access::NAME, &"synthetic-only".into())?;
        let project = access.remember_project(&path)?;
        let prompts = Prompts::default();
        let desktop = Desktop::new(access.clone()).with_prompts(prompts.clone());
        let check = Check {
            shell: ievolve_core::CheckShell::PosixSh,
            requirement: "One field".into(),
            command: "test ! -e touched && touch touched && grep -Ex 'quantity|cents' field.txt"
                .into(),
        };
        let expected = check.clone();
        let plan = Plan::fixture(&access, project.clone(), path.clone(), check)?;
        let mut calls = 0;
        desktop.launch_comparison(plan, move |who, client, path, mut task, owner| {
            assert_eq!(task.checks, std::slice::from_ref(&expected));
            assert!(!path.join("field.txt").exists());
            assert!(owner.approve(&json!({"agent":who.key(),"checks":task.checks})));
            calls += 1;
            if case == "missing" && calls == 2 {
                return Err(io::Error::other("Interrupted transport"));
            }
            if case == "different" && calls == 2 {
                task.checks[0].command = "true".into();
            }
            crate::agents::dsh::example_proposal(client, path, task, who.key(), calls == 1)
        })?;
        let until = Instant::now() + Duration::from_secs(60);
        let mut decisions = 0;
        let load = || {
            desktop
                .comparison(&project)
                .map_err(|e| format!("Read {case}: {e:?}"))?
                .data
                .run
                .ok_or_else(|| format!("No report in {case}"))
        };
        let pick = |run: &str, who| {
            desktop.act(Action::SelectResult {
                project: project.clone(),
                run: run.into(),
                who,
            })
        };
        let report = loop {
            assert!(Instant::now() < until, "workers timed out in {case}");
            let state = load()?;
            if state.phase != ComparisonPhase::Running {
                break state;
            }
            if let Some(request) = state.prompt {
                assert!(!path.join("field.txt").exists());
                assert!(matches!(
                    pick(&state.id, ExecutorId::Pi),
                    ActionResult::Stale
                ));
                assert!(matches!(
                    prompts.approve(&request.session, &request.id, "old", true),
                    ActionResult::Stale
                ));
                if decisions == 0 {
                    assert!(
                        request
                            .facts
                            .iter()
                            .any(|f| f.value.contains("One field") && f.value.contains("180"))
                    );
                }
                assert!(matches!(
                    prompts.approve(
                        &request.session,
                        &request.id,
                        &request.digest,
                        case != "decline"
                    ),
                    ActionResult::Done { .. }
                ));
                decisions += 1;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(!path.join("field.txt").exists());
        assert!(!path.join("touched").exists());
        if case == "decline" {
            assert_eq!(decisions, 1);
            assert_eq!(report.phase, ComparisonPhase::Stopped);
            assert!(report.results.is_empty());
            continue;
        }
        assert_eq!(decisions, 3);
        if matches!(case, "missing" | "different") {
            assert_eq!(report.phase, ComparisonPhase::Insufficient);
            assert!(matches!(
                pick(&report.id, ExecutorId::Dsh),
                ActionResult::Stale
            ));
            continue;
        }
        assert_eq!(report.phase, ComparisonPhase::Ready);
        assert_eq!(report.results.len(), 2);
        assert_eq!(report.results[0].changes[0].after, "quantity\n");
        assert_eq!(report.results[1].changes[0].after, "cents\n");
        for row in &report.results {
            assert_eq!(row.passed, 1);
            assert_eq!(desktop.evidence(&row.session)?.data.checks.passed, 1);
        }
        assert!(matches!(pick("stale", ExecutorId::Pi), ActionResult::Stale));
        assert!(matches!(
            pick(&report.id, ExecutorId::Codex),
            ActionResult::Stale
        ));
        assert!(matches!(
            pick(&report.id, ExecutorId::Pi),
            ActionResult::Done { .. }
        ));
        assert!(matches!(
            pick(&report.id, ExecutorId::Dsh),
            ActionResult::Stale
        ));
        let result = loop {
            assert!(Instant::now() < until);
            let state = load()?;
            if state.phase != ComparisonPhase::Applying {
                break state;
            }
            if let Some(request) = state.prompt {
                assert!(request.facts.iter().any(|f| f.value.contains("field.txt")
                    && f.value.contains("cents")
                    && !f.value.contains("quantity\\n")));
                if case == "concurrent" {
                    fs::write(path.join("field.txt"), "owner edit\n")?;
                }
                // Hold the same write guard used while replacing files and
                // updating the catalog. A poll must expose no candidate.
                let publication = desktop.tasks.comparisons.lock()?[&project]
                    .publication
                    .clone();
                let publishing = publication.write().map_err(|_| "publication")?;
                assert!(matches!(
                    prompts.approve(&request.session, &request.id, &request.digest, true),
                    ActionResult::Done { .. }
                ));
                let pending = load()?;
                assert_eq!(pending.phase, ComparisonPhase::Applying);
                assert!(pending.results.is_empty());
                assert!(pending.prompt.is_none());
                drop(publishing);
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let applied = case == "choose";
        if applied {
            for row in &result.results {
                let session = desktop.session(&row.session)?.data.data;
                let receipt = session.publication.ok_or("publication")?;
                assert_eq!(!receipt.applied.is_empty(), row.who == ExecutorId::Pi);
                assert_eq!(!receipt.pending.is_empty(), row.who != ExecutorId::Pi);
            }
        }
        assert_eq!(
            result.phase,
            if applied {
                ComparisonPhase::Applied
            } else {
                ComparisonPhase::Conflict
            }
        );
        assert_eq!(
            fs::read_to_string(path.join("field.txt"))?,
            if applied { "cents\n" } else { "owner edit\n" }
        );
        assert!(matches!(
            pick(&report.id, ExecutorId::Dsh),
            ActionResult::Stale
        ));
    }
    Ok(())
}
