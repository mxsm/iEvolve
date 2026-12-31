//! Replay a complete learning cycle on a disposable copy of the order service.
use super::{CloudAccess, Credentials, FAKE, FakeStore, NAME, temporary};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};
use wiremock::MockServer;

type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;

mod tasks;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Protocol {
    Historical,
    HostChecks,
}

#[tokio::test]
#[ignore = "requires the local command runner and Python 3"]
async fn replay_order_learning() -> Test {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/order-events");
    assert!(source.join("add.json").is_file(), "missing first recording");
    exercise(&source, Protocol::Historical, false).await
}

#[tokio::test]
#[ignore = "requires the local command runner and Python 3"]
async fn replay_host_checked_orders() -> Test {
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/order-events/host-checked");
    exercise(&source, Protocol::HostChecks, false).await
}

#[test]
fn a_rollback_that_schedules_a_check_is_not_a_replay() {
    assert!(no_pack_actions(&["run_check regression".into()]).is_err());
}

fn setup(dir: &Path, server: &MockServer) -> Test<(CloudAccess, PathBuf)> {
    let credentials = Arc::new(FakeStore::default());
    credentials.save(NAME, &FAKE.into())?;
    let owner =
        temporary(dir, server, credentials).with_model(crate::select("gpt-6-luna", Some("none"))?);
    let project = dir.join("orders");
    tasks::copy_fixture(&project)?;
    fs::write(
        project.join("current_check.py"),
        r#"import sys
import unittest
from current import field
from messages import order_created
from test_current import ConsumerTests

suite = unittest.defaultTestLoader.loadTestsFromTestCase(ConsumerTests)
result = unittest.TestResult()
suite.run(result)
assert field(order_created.emit("X1"), "channel") == "web"
sys.exit(0 if result.wasSuccessful() and not result.skipped else 1)
"#,
    )?;
    fs::write(
        project.join("refund_check.py"),
        r#"from current import field
from messages import refund_issued

assert field(refund_issued.emit("X1"), "currency") == "EUR"
"#,
    )?;
    commit(&project, "Start the order service")?;
    owner.set(&project, true)?;
    owner.set_collection(&project, true)?;
    Ok((owner, project))
}

fn commit(project: &Path, subject: &str) -> Test {
    use git2::{IndexAddOption, Repository, RepositoryInitOptions, Signature};
    let repo = if project.join(".git").exists() {
        Repository::open(project)?
    } else {
        Repository::init_opts(
            project,
            RepositoryInitOptions::new()
                .external_template(false)
                .initial_head("main")?,
        )?
    };
    let mut index = repo.index()?;
    index.add_all(["*"], IndexAddOption::DEFAULT, None)?;
    index.write()?;
    let tree = repo.find_tree(index.write_tree()?)?;
    let parent = repo.head().ok().map(|h| h.peel_to_commit()).transpose()?;
    let author = Signature::now("Example", "example@example.invalid")?;
    repo.commit(
        Some("HEAD"),
        &author,
        &author,
        subject,
        &tree,
        &parent.iter().collect::<Vec<_>>(),
    )?;
    Ok(())
}

fn no_pack_actions(actions: &[String]) -> Test {
    if !actions.is_empty() {
        return Err("unexpected pack activity".into());
    }
    Ok(())
}
mod comparison;
mod decision;
mod earlier;
mod sessions;
mod tape;

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "One interactive demonstration on a disposable order project with a real provider"]
async fn record_order_learning() -> Test {
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
        return Err("A terminal is required for the demonstration".into());
    }
    let destination =
        PathBuf::from(std::env::var_os("IEVOLVE_TEST_ORDER_RECORDS").ok_or("missing destination")?);
    if !destination.is_absolute()
        || !destination
            .parent()
            .ok_or("missing parent")?
            .canonicalize()?
            .starts_with(std::env::temp_dir().canonicalize()?)
    {
        return Err("Use a new directory under the temporary directory".into());
    }
    fs::create_dir(&destination)?;
    exercise(&destination, Protocol::HostChecks, true).await
}

struct Demo<'a> {
    owner: CloudAccess,
    project: PathBuf,
    server: MockServer,
    dir: &'a Path,
    live: bool,
    failure: std::sync::OnceLock<ievolve_core::CheckResult>,
}

impl Demo<'_> {
    async fn start(&self, names: &[String]) -> Test {
        if !self.live {
            tape::mount(&self.server, self.dir, names).await?;
        }
        Ok(())
    }
    async fn check(&self, names: &[String]) -> Test {
        tape::check(&self.server, self.dir, names, self.live, self.failure.get()).await
    }
    async fn session(&self, name: &str, previous: Option<&str>) -> Test<String> {
        let names = [format!("{name}.json")];
        self.start(&names).await?;
        let path = self.dir.join(&names[0]);
        eprintln!("Native task {name}");
        let previous_connections = self.owner.connections(&self.project)?.len();
        let (id, failure) = sessions::run(
            &self.owner,
            &self.project,
            previous,
            name,
            self.live.then_some(path.as_path()),
        )
        .await?;
        if let Some(check) = failure {
            self.failure
                .set(check)
                .map_err(|_| "repeated legacy failure")?;
        }
        if self.live {
            let connections = self.owner.connections(&self.project)?;
            let attempts = connections[previous_connections..]
                .iter()
                .filter(|e| e.kind == "openai" && e.outcome == "attempt")
                .count();
            eprintln!("{name} transport attempts={attempts}");
        }
        self.check(&names).await?;
        Ok(id)
    }

    async fn learn(&self, file: &str, round: crate::background::Round) -> Test {
        use ievolve_evolve::Progress;
        let owner = &self.owner;
        let project = &self.project;
        let queue = owner.background(project)?;
        let names = [file.to_owned()];
        self.start(&names).await?;
        let path = self.dir.join(file);
        let progress = owner
            .round(project, round, self.live.then_some(path.as_path()), || {
                false
            })
            .await?;
        eprintln!(
            "{file} {progress:?} total background charge {}",
            queue.status()?.spent_micros
        );
        assert_eq!(progress, Progress::Advanced);
        self.check(&names).await?;
        let reviews = owner.retrospectives(project)?;
        let [review] = reviews.as_slice() else {
            return Err("expected a single review".into());
        };
        assert!(
            !review.guess
                && review
                    .quotes
                    .iter()
                    .any(|q| q.quote.contains("messages/order_created.py")),
            "no supported order path"
        );
        let history = owner.pack_history(project)?;
        let [h] = history.as_slice() else {
            return Err("expected one candidate".into());
        };
        eprintln!(
            "History {:?} matches={} attempted={:?}",
            h.reason,
            h.changes.iter().filter(|c| c.applies).count(),
            h.attempts
        );
        assert!(h.reason.is_none() && h.changes.iter().any(|c| c.applies && !c.suspicious));
        let versions = owner.pack_versions(project)?;
        let [v] = versions.as_slice() else {
            return Err("expected the first proposal".into());
        };
        let source = owner.show_pack(project, &v.id, Some(v.version))?.source;
        assert!(source.policy.contains("messages/*.py"));
        assert!(source.checks.contains("python3 -B reader_check.py"));
        assert_eq!(v.effect_claim, "unproven");
        assert!(owner.project_store(project)?.active_packs()?.is_empty());
        Ok(())
    }
}

async fn exercise(dir: &Path, protocol: Protocol, live: bool) -> Test {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (owner, project) = setup(temp.path(), &server)?;
    use crate::background::Round;
    use ievolve_evolve::Control;
    #[cfg(not(feature = "live"))]
    assert!(!live);
    // Keep the original miss, repair and review. A fresh practice task after
    // a recording gap must not spend another request on any of these stages.
    let prefix = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/order-events");
    let original = ievolve_model::Recording::load(&prefix.join("add.json"))?;
    let initial = Demo {
        owner: owner.for_recording(&original),
        project,
        server,
        dir: &prefix,
        live: false,
        failure: Default::default(),
    };
    let first = initial.session("add", None).await?;
    assert_eq!(initial.session("repair", Some(&first)).await?, first);
    commit(
        &initial.project,
        "Keep the channel available to both readers",
    )?;
    {
        let queue = initial.owner.background(&initial.project)?;
        queue.control(Control::Enable)?;
        queue.control(Control::AllowCloud)?;
    }
    match protocol {
        Protocol::Historical => tasks::practice(&initial.owner, &initial.project)?,
        Protocol::HostChecks => tasks::training(&initial.owner, &initial.project)?,
    }
    initial.learn("review.json", Round::Retrospect).await?;
    if protocol == Protocol::Historical {
        initial.learn("practice.json", Round::Practice).await?;
        // The original practice stopped at its turn limit.
        assert_eq!(
            initial.owner.pack_history(&initial.project)?[0].attempts,
            [ievolve_store::practice::Verdict::Unavailable]
        );
        assert!(initial.owner.proposals(&initial.project)?.is_empty());
    }
    let Demo {
        owner,
        project,
        server,
        ..
    } = initial;
    #[cfg(feature = "live")]
    let owner = if live {
        super::example_provider(owner.with_toolset(Default::default()))?
    } else {
        owner
    };
    let demo = Demo {
        owner,
        project,
        server,
        dir,
        live,
        failure: Default::default(),
    };
    let project = &demo.project;
    let owner = &demo.owner;
    match protocol {
        Protocol::Historical => tasks::replacement(owner, project)?,
        Protocol::HostChecks => {
            // Never load the sealed cases before the draft and practice are complete.
            demo.learn("practice.json", Round::Practice).await?;
            let history = owner.pack_history(project)?;
            assert_eq!(history[0].attempts.len(), 1);
            if !live {
                assert_eq!(
                    history[0].attempts,
                    [ievolve_store::practice::Verdict::Unavailable]
                );
                assert!(owner.proposals(project)?.is_empty());
            }
            tasks::follow_up(owner, project)?;
        }
    }
    let names = comparison::filenames();
    demo.start(&names).await?;
    eprintln!(
        "Comparing four tasks in four arms, gpt-6-luna, effort none, maximum 2400000 microdollars."
    );
    comparison::compare(owner, project, dir, protocol, live).await?;
    demo.check(&names).await?;
    let second = temp.path().join("separate");
    fs::create_dir(&second)?;
    assert!(owner.pack_status(&second)?.is_empty());
    if protocol == Protocol::Historical {
        return decision::refused(owner, project, dir);
    }
    decision::approve(owner, project, dir, live)?;
    let writer = project.join("messages/refund_issued.py");
    let before = fs::read(&writer)?;
    let fresh = demo.session("fresh", None).await?;
    assert_ne!(first, fresh);
    decision::rollback(owner, project, dir, live)?;
    // Restore the exact starting file independently of the pack rollback.
    owner.undo(project, &fresh, 1)?;
    assert_eq!(fs::read(&writer)?, before);
    let reverted = demo.session("reverted", None).await?;
    assert_ne!(fresh, reverted);
    assert!(owner.project_store(project)?.active_packs()?.is_empty());
    Ok(())
}

#[tokio::test]
async fn reaching_the_turn_limit_records_completed_requests_without_awarding_a_pass() -> Test {
    stopped("read", "turn_limit").await
}

#[tokio::test]
async fn an_unknown_tool_retains_a_completed_turn_but_no_success_receipt() -> Test {
    stopped("not_registered", "unknown_tool").await
}

async fn stopped(tool: &str, reason: &str) -> Test {
    use serde_json::json;
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (owner, project) = setup(temp.path(), &server)?;
    let file = temp.path().join("limit.json");
    let call = json!({"type":"function_call","call_id":"one","name":tool,"arguments":"{\"path\":\"samples.jsonl\"}"});
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .respond_with(super::answer_with_calls(json!([call])))
        .expect(1)
        .mount(&server)
        .await;
    let result = owner
        .run_session(
            &project,
            None,
            "Read samples.jsonl",
            crate::Limits {
                turns: 1,
                ..crate::DEFAULT_LIMITS
            },
            Some(&file),
            |_| Ok(()),
        )
        .await;
    assert!(matches!(result,Err(e) if e.code==reason));
    assert_eq!(ievolve_model::Recording::load(&file)?.turns.len(), 1);
    assert!(owner.pack_versions(&project)?.is_empty());
    Ok(())
}
