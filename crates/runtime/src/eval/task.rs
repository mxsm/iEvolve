//! Import one completed native task from its private project journal.
use crate::{CloudAccess, changes::Files, pack::inputs};
use ievolve_core::Check;
use ievolve_supervisor::Session;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path};

const UNAVAILABLE: &str = "Cannot import this task. Its verified snapshots, checks and collected goal must all be available in this project.";

pub(super) struct Verified {
    pub(super) initial: BTreeMap<String, String>,
    pub(super) changed: BTreeMap<String, String>,
    pub(super) goal: String,
    pub(super) checks: Vec<Check>,
}

pub(super) fn verified(
    access: &CloudAccess,
    project: &Path,
    session: &str,
    message: usize,
) -> Result<Verified, String> {
    let state = access
        .consent
        .state_root(project, false)
        .map_err(|_| UNAVAILABLE)?;
    let files = Files::open(project, &state).map_err(|_| UNAVAILABLE)?;
    let task = Session::verified_task(&state, &*access.credentials, session, message)
        .map_err(|_| UNAVAILABLE)?;
    let goal = access
        .project_store(project)
        .map_err(|_| UNAVAILABLE)?
        .task_goal(session, task.goal_id)
        .map_err(|_| UNAVAILABLE)?;
    if <[u8; 32]>::from(Sha256::digest(&goal)) != task.goal_sha
        || !inputs::safe(&goal)
        || task
            .checks
            .iter()
            .any(|check| !inputs::safe(&check.requirement) || !inputs::safe(&check.command))
    {
        return Err(UNAVAILABLE.into());
    }
    let before = task.before.parse().map_err(|_| UNAVAILABLE)?;
    let after = task.after.parse().map_err(|_| UNAVAILABLE)?;
    let pair = files
        .workspace()
        .map_err(|_| UNAVAILABLE)?
        .task_files(before, after, super::permitted)
        .map_err(|_| UNAVAILABLE)?;
    let reported = task
        .changed
        .into_iter()
        .map(|path| crate::changes::slashes(&path))
        .collect::<std::collections::BTreeSet<_>>();
    if pair.changed.is_empty() || !pair.changed.keys().all(|path| reported.contains(path)) {
        return Err(UNAVAILABLE.into());
    }
    Ok(Verified {
        initial: pair.parent,
        changed: pair.changed,
        goal,
        checks: task.checks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Writes,
        access::tests::FakeStore,
        evidence::{Collector, Kind},
    };
    use ievolve_core::{AgentEvent, CheckResult, Verdict};
    use ievolve_store::consent::ConsentStore;
    use std::{fs, path::PathBuf, sync::Arc};

    type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn setup(root: &Path) -> Test<(CloudAccess, PathBuf, PathBuf)> {
        let project = root.join("project");
        fs::create_dir(&project)?;
        fs::write(project.join("code"), "before\n")?;
        let access = CloudAccess {
            bundled_skills: &[],
            selection: None,
            folder: None,
            lease: None,
            consent: Arc::new(ConsentStore::new(root.join("state"))),
            credentials: Arc::new(FakeStore::default()),
            web_download: |_, _| panic!("offline task import"),
            endpoint: String::new(),
            toolset: Default::default(),
        };
        let state = access.consent.state_root(&project, true)?;
        Ok((access, project, state))
    }

    fn receipt() -> CheckResult {
        CheckResult {
            evidence: None,
            check: Check {
                shell: ievolve_core::CheckShell::PosixSh,
                requirement: "Regression suite".into(),
                command: "python test.py".into(),
            },
            started_ms: 1,
            duration_ms: 1,
            verdict: Verdict::Passed,
            output: "private diagnostic".into(),
        }
    }

    fn acceptance(session: &mut Session, check: &Check) -> Test {
        session.record_event(&AgentEvent::Checkpoint { message: 1 })?;
        session.add_project_checks(std::slice::from_ref(check))?;
        session.record_event(&AgentEvent::Acceptance(vec![check.clone()]))?;
        Ok(())
    }

    fn summary(session: &mut Session, result: CheckResult) -> Test {
        session.record_check(&result)?;
        session.record_event(&AgentEvent::Checked(result.clone()))?;
        session.record_event(&AgentEvent::Summary {
            changed: vec!["code".into()],
            verdict: result.verdict,
            checks: vec![result],
        })?;
        Ok(())
    }

    #[test]
    fn passing_legacy_summary_cannot_supply_a_goal_or_verified_snapshot() -> Test {
        let temp = tempfile::tempdir()?;
        let (access, project, state) = setup(temp.path())?;
        let mut session = Session::open(&state, &*access.credentials, None)?;
        let id = session.id().to_owned();
        let mut files = Files::open(&project, &state)?;
        files.start(&mut session, &Writes::Disabled)?;
        acceptance(&mut session, &receipt().check)?;
        fs::write(project.join("code"), "after\n")?;
        session.snapshot_taken(&files.workspace()?.snapshot()?.to_string())?;
        summary(&mut session, receipt())?;
        drop(files);
        drop(session);
        assert!(verified(&access, &project, &id, 1).is_err());
        assert_eq!(fs::read_to_string(project.join("code"))?, "after\n");
        Ok(())
    }

    const GOAL: &str = "Fix the regression.";

    #[test]
    fn only_opted_in_user_text_can_identify_a_task() -> Test {
        let temp = tempfile::tempdir()?;
        let (access, project, state) = setup(temp.path())?;
        let session = Session::open(&state, &*access.credentials, None)?;
        let collector = Collector {
            access: &access,
            project: &project,
            session: session.id().into(),
            key: "synthetic-token".into(),
            user: None,
            sequence: 1.into(),
        };
        assert!(collector.input(GOAL, Kind::Goal)?.is_none());
        access.set_collection(&project, true)?;
        for text in ["two\nlines", "synthetic-token", "[REDACTED]"] {
            assert!(collector.input(text, Kind::Goal)?.is_none());
        }
        let id = collector.input(GOAL, Kind::Requirement)?.ok_or("goal")?;
        let store = access.project_store(&project)?;
        assert_eq!(store.task_goal(session.id(), id)?, GOAL);
        assert!(store.task_goal("another-session", id).is_err());
        Ok(())
    }

    fn begin(
        access: &CloudAccess,
        project: &Path,
        state: &Path,
        collected: &str,
    ) -> Test<(Session, String)> {
        let mut session = Session::open(state, &*access.credentials, None)?;
        access.set_collection(project, true)?;
        let evidence = Collector {
            access,
            project,
            session: session.id().into(),
            key: "".into(),
            user: None,
            sequence: 1.into(),
        }
        .input(collected, Kind::Goal)?
        .ok_or("missing goal evidence")?;
        session.pin_packs(vec![])?;
        let mut files = Files::open(project, state)?;
        files.start_with_goal(&mut session, &Writes::Disabled, Some((evidence, GOAL)))?;
        acceptance(&mut session, &receipt().check)?;
        fs::write(project.join("code"), "after\n")?;
        let after = files.workspace()?.snapshot()?.to_string();
        session.snapshot_taken(&after)?;
        Ok((session, after))
    }

    #[test]
    fn a_pass_requires_matching_goal_receipts_snapshot_and_completion() -> Test {
        for fault in [
            "goal",
            "expired",
            "failed",
            "missing",
            "order",
            "between",
            "later",
            "diverged",
            "interrupted",
        ] {
            let temp = tempfile::tempdir()?;
            let (access, project, state) = setup(temp.path())?;
            let collected = if fault == "goal" {
                "another task"
            } else {
                GOAL
            };
            let (mut session, mut after) = begin(&access, &project, &state, collected)?;
            let id = session.id().to_owned();
            if fault == "diverged" {
                session.diverged()?;
                session.snapshot_taken(&after)?;
            }
            if matches!(fault, "missing" | "order" | "between") {
                if fault == "order" {
                    session.record_event(&AgentEvent::Checked(receipt()))?;
                    session.record_check(&receipt())?;
                }
                if fault == "between" {
                    session.record_check(&receipt())?;
                    session.record_event(&AgentEvent::Checked(receipt()))?;
                    fs::write(project.join("code"), "late edit")?;
                    after = Files::open(&project, &state)?
                        .workspace()?
                        .snapshot()?
                        .to_string();
                    session.snapshot_taken(&after)?;
                }
                session.record_event(&AgentEvent::Summary {
                    changed: vec!["code".into()],
                    verdict: Verdict::Passed,
                    checks: vec![receipt()],
                })?;
            } else {
                let mut result = receipt();
                if fault == "failed" {
                    result.verdict = Verdict::Failed;
                }
                summary(&mut session, result)?;
            }
            if fault == "later" {
                fs::write(project.join("code"), "unverified\n")?;
                after = Files::open(&project, &state)?
                    .workspace()?
                    .snapshot()?
                    .to_string();
                session.snapshot_taken(&after)?;
            }
            if fault != "interrupted" {
                session.finish_verified_task(1, &after)?;
            }
            drop(session);
            if fault == "expired" {
                let db = rusqlite::Connection::open(state.join("state.db"))?;
                assert_eq!(db.execute("DELETE FROM evidence", [])?, 1);
            }
            assert!(verified(&access, &project, &id, 1).is_err(), "{fault}");
        }
        Ok(())
    }

    #[test]
    fn imports_only_the_selected_verified_bytes_and_checks_until_rewind() -> Test {
        let temp = tempfile::tempdir()?;
        let (access, project, state) = setup(temp.path())?;
        fs::write(project.join("unchanged"), "fixture\r\n")?;
        fs::write(project.join("credentials.json"), "{}")?;
        fs::write(project.join("binary"), [0, 255])?;
        let (mut session, _) = begin(&access, &project, &state, GOAL)?;
        let id = session.id().to_owned();
        fs::write(project.join("test.py"), "assert True\n")?;
        let after = Files::open(&project, &state)?
            .workspace()?
            .snapshot()?
            .to_string();
        session.snapshot_taken(&after)?;
        let result = receipt();
        session.record_check(&result)?;
        session.record_event(&AgentEvent::Checked(result.clone()))?;
        session.record_event(&AgentEvent::Summary {
            changed: vec!["code".into(), "test.py".into()],
            verdict: Verdict::Passed,
            checks: vec![result],
        })?;
        session.finish_verified_task(1, &after)?;
        session.checkpoint(&after)?;
        session.update_checks(&[], &[receipt().check.requirement])?;
        drop(session);
        fs::write(project.join("code"), "unrelated live edit")?;
        fs::remove_file(project.join("test.py"))?;
        let task = verified(&access, &project, &id, 1)?;
        assert_eq!(task.goal, GOAL);
        assert_eq!(task.checks, [receipt().check]);
        assert_eq!(
            task.initial,
            BTreeMap::from([
                ("code".into(), "before\n".into()),
                ("unchanged".into(), "fixture\r\n".into()),
            ])
        );
        assert_eq!(
            task.changed,
            BTreeMap::from([
                ("code".into(), "after\n".into()),
                ("test.py".into(), "assert True\n".into()),
            ])
        );
        assert!(!serde_json::to_string(&access.events(&project, &id, 0)?)?.contains(GOAL));
        assert_eq!(
            fs::read_to_string(project.join("code"))?,
            "unrelated live edit"
        );
        assert!(!project.join("test.py").exists());
        assert!(verified(&access, &project, &id, 0).is_err());
        assert!(verified(&access, &project, &id, 2).is_err());
        let other = temp.path().join("other");
        fs::create_dir(&other)?;
        access.consent.state_root(&other, true)?;
        assert!(verified(&access, &other, &id, 1).is_err());
        let mut session = Session::open(&state, &*access.credentials, Some(&id))?;
        session.rewind(1)?;
        drop(session);
        assert!(verified(&access, &project, &id, 1).is_err());
        Ok(())
    }
}
