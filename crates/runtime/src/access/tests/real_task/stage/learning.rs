//! Reproduce the uncovered regression, then replay one local review and one practice attempt.
use super::super::super::practice::{recorded, snapshot as contents};
use super::*;
use crate::pack::{
    offers,
    practice::{self, Trial},
};
use ievolve_evolve::Control;
use ievolve_store::practice::Verdict as Practice;

const CORRECTION: &str = "src/lib.rs passed the adjacent swap test but missed the block swap because one index decrease can hide two transpositions.";
const BLOCK: &str = r#"extern crate strsim;
#[test]
fn two_crossing_pairs() {
    let score = strsim::jaro("abcdxy", "cdabxy");
    assert!((score - 8.0 / 9.0).abs() < 1e-12, "got {}", score);
}
"#;

#[derive(serde::Deserialize)]
struct Revision {
    commit: String,
    blob: String,
    edits: Vec<(usize, usize, Vec<String>)>,
}

// Reverse edits (one-based start, removed line count, old lines) keep the
// three earlier versions small. Check the exact upstream blob after each one.
pub(super) fn history() -> Result<Vec<String>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/replays/strsim-stage/source-history.json");
    let revisions: Vec<Revision> = serde_json::from_slice(&fs::read(path)?)?;
    assert_eq!(revisions.len(), 3);
    let mut lines = baseline(SOURCE)?
        .split('\n')
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let mut versions = Vec::new();
    for rev in revisions {
        for (first, remove, old) in rev.edits {
            let at = first - 1;
            lines.splice(at..at + remove, old);
        }
        let source = lines.join("\n");
        assert_eq!(
            git2::Oid::hash_object(git2::ObjectType::Blob, source.as_bytes())?.to_string(),
            rev.blob,
            "source at {}",
            rev.commit
        );
        versions.push(source);
    }
    Ok(versions)
}

#[test]
fn history_and_model_inputs_are_pinned() -> Result {
    history()?;
    for name in ["retrospective", "practice"] {
        let run = trace(name)?;
        assert_eq!(run.turns.len(), 1);
        let req = &run.turns[0].request;
        assert!(req.tools.is_empty());
        assert_eq!(req.model, crate::LOCAL_MODEL);
        let prompt = goal(&run)?;
        for forbidden in [
            "other/src/lib.rs",
            "private evaluation canary",
            "fn two_crossing_pairs",
            "pub fn jaro",
        ] {
            assert!(!prompt.contains(forbidden));
        }
    }
    Ok(())
}

async fn missed_case() -> Result<Task> {
    let task = Task::open().await?;
    let project = &task.project;
    let id = task.replay().await?;
    let repo = git2::Repository::open(project)?;
    snapshot(&repo, project, &fs::read(project.join(SOURCE))?, true)?;

    // Add the failing test only to a disposable copy. Never change the
    // completed task's checks, its pass verdict or any upstream files.
    let mut files = Vec::new();
    for name in UPSTREAM.into_iter().chain([SWAPS]) {
        files.push((name.into(), fs::read_to_string(project.join(name))?));
    }
    files.push(("tests/block_swap.rs".into(), BLOCK.into()));
    let (out, _) = ievolve_commands::run_cancellable(
        files,
        TESTS,
        false,
        Duration::from_secs(125),
        &[std::env::var("IEVOLVE_TEST_RUST_TOOLCHAIN")?],
        || false,
    )?;
    assert_eq!(out.status, Some(101), "{}", out.output);
    assert!(
        out.output.contains("---- two_crossing_pairs stdout ----")
            && out.output.contains("got 0.9444444444444444"),
        "{}",
        out.output
    );
    assert_eq!(out.output.matches("test result: FAILED").count(), 1);
    let passed: Vec<_> = out
        .output
        .lines()
        .filter_map(|line| {
            line.strip_prefix("test result: ok. ")?
                .split_whitespace()
                .next()
        })
        .collect();
    assert_eq!(passed, ["88", "8", "1", "11"]);
    assert!(out.output.contains("0 passed; 1 failed; 0 ignored"));
    assert!(!project.join("tests/block_swap.rs").exists());
    fs::create_dir(project.join("holdout"))?;
    fs::write(
        project.join("holdout/final.txt"),
        "private evaluation canary",
    )?;
    task.access.set(project, false)?;
    task.access.set_collection(project, true)?;
    task.access.background(project)?.control(Control::Enable)?;
    task.access
        .record_steering(project, &id, CORRECTION, false)?;
    Ok(task)
}

fn check_offer(task: &Task) -> Result {
    let access = &task.access;
    let project = &task.project;
    let reports = access.retrospectives(project)?;
    assert_eq!(reports.len(), 1);
    assert!(!reports[0].guess);
    assert!(
        reports[0]
            .quotes
            .iter()
            .any(|q| q.id == 1 && CORRECTION.contains(&q.quote) && q.quote.contains(SOURCE))
    );
    let proposed = offers::checked(&access.project_store(project)?)?;
    assert_eq!(proposed.len(), 1);
    let proposal = &proposed[0].proposal;
    assert_eq!(proposal.review, reports[0].id);
    assert_eq!(proposal.path, SOURCE);
    let expected = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/replays/strsim-stage/proposal.json"
    ));
    assert_eq!(
        serde_json::to_value(&proposal.source)?,
        serde_json::from_str::<serde_json::Value>(expected)?
    );
    // validate() actually runs both examples through the trigger evaluator.
    let pack = proposal.validate()?;
    assert_eq!(pack.check_count(), 0);
    assert_eq!(pack.cases().len(), 2);
    assert!(
        pack.cases()
            .iter()
            .any(|c| c.applies && c.paths == [SOURCE])
    );
    assert!(
        pack.cases()
            .iter()
            .any(|c| !c.applies && c.paths == ["other/src/lib.rs"])
    );
    let replay = access.pack_history(project)?;
    assert_eq!(replay.len(), 1);
    assert_eq!(replay[0].reason, None);
    assert_eq!(replay[0].practice, None);
    let repo = git2::Repository::open(project)?;
    let mut walk = repo.revwalk()?;
    walk.push_head()?;
    let ids = walk.collect::<std::result::Result<Vec<_>, _>>()?;
    assert_eq!(ids.len(), 5);
    assert_eq!(replay[0].changes.len(), 5);
    for (i, (hit, id)) in replay[0].changes.iter().zip(ids).enumerate() {
        assert_eq!(hit.commit, id.to_string());
        assert_eq!(hit.applies, i != 0);
        // Even the formatting change escapes the conservative cosmetic filter.
        assert!(!hit.suspicious);
    }
    assert!(access.proposals(project)?.is_empty());
    Ok(())
}

fn outcome(task: &Task) -> Result<Practice> {
    let project = &task.project;
    let access = &task.access;
    let verdict = access.pack_history(project)?[0]
        .practice
        .ok_or("no result")?;
    assert_eq!(
        access.proposals(project)?.len(),
        usize::from(verdict == Practice::Passed)
    );
    let store = access.project_store(project)?;
    // Only a wrong answer gets another attempt, with a revised wording.
    let next = practice::schedule(&store, project)?;
    assert_eq!(next.is_some(), verdict == Practice::EvidenceMismatch);
    if let Some(job) = next {
        let trial = Trial::load(&store, project, &job)?;
        let prompt = trial.prompt().ok_or("no practice prompt")?;
        assert!(prompt.starts_with("Before finishing a change to src/lib.rs, name one test"));
    }
    assert!(store.entries()?.is_empty());
    drop(store);
    assert_eq!(access.background(project)?.status()?.spent_micros, 0);
    let other = task._tmp.path().join("other");
    fs::create_dir(&other)?;
    assert!(access.retrospectives(&other)?.is_empty());
    assert!(access.pack_history(&other)?.is_empty());
    Ok(verdict)
}

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "Needs a dedicated local model and a fresh example recording path"]
async fn record_stage_learning() -> Result {
    use ievolve_evolve::Progress;
    let path =
        PathBuf::from(std::env::var_os("IEVOLVE_TEST_STAGE_RECORD").ok_or("recording path")?);
    let task = missed_case().await?;
    let project = &task.project;
    let before = contents(project)?;
    assert_eq!(
        task.access.retrospect(project, Some(&path)).await?,
        Progress::Advanced
    );
    check_offer(&task)?;
    assert_eq!(
        task.access
            .practice(project, Some(&path.with_extension("practice.json")))
            .await?,
        Progress::Advanced
    );
    eprintln!("Practice result {:?}", outcome(&task)?);
    assert_eq!(contents(project)?, before);
    Ok(())
}

#[tokio::test]
#[ignore = "Needs the local command runner and Rust toolchain"]
async fn scripted_control_isolated_from_the_recordings() -> Result {
    let task = missed_case().await?;
    let project = &task.project;
    let before = contents(project)?;
    let store = task.access.project_store(project)?;
    let job = store.schedule_review()?.ok_or("review")?;
    let page = store.review_page(&job, false)?;
    assert!(page.prompt()?.contains(CORRECTION));
    let answer =
        serde_json::json!({"cause":"Adjacent swaps only.","quotes":[{"id":1,"quote":CORRECTION}]});
    assert!(store.save_review(page, crate::background::finding(&answer.to_string()))?);
    offers::prepare(&store)?;
    drop(store);
    check_offer(&task)?;
    let store = task.access.project_store(project)?;
    let job = practice::schedule(&store, project)?.ok_or("practice")?;
    let trial = Trial::load(&store, project, &job)?;
    assert!(
        trial
            .prompt()
            .ok_or("no practice prompt")?
            .contains("restores_final_line_")
    );
    assert!(Trial::begin(&store, &job, &trial.binding())?);
    assert!(trial.save(&store, r#"{"approve":true}"#)?);
    drop(store);
    assert_eq!(outcome(&task)?, Practice::EvidenceMismatch);
    assert_eq!(contents(project)?, before);
    Ok(())
}

async fn send(run: &ievolve_model::Recording) -> Result<String> {
    replay(run, &recorded(run)?).await
}

async fn replay(run: &ievolve_model::Recording, request: &ModelRequest) -> Result<String> {
    use crate::background::model;
    let replay = ievolve_model::Replay::new(run.clone())?;
    let (message, usage) = model::complete(&replay, request).await?;
    assert!(usage.input > 0 && usage.output > 0);
    assert_eq!(replay.remaining()?, 0);
    Ok(model::output(&message)?)
}

async fn replay_reply(name: &str, prompt: String) -> Result<String> {
    let request = ModelRequest {
        model: crate::LOCAL_MODEL.into(),
        effort: "none".into(),
        tools: [].into(),
        items: vec![ievolve_model::encode(NewInput::User(prompt))?],
        max_output_tokens: 1024,
    };
    replay(&trace(name)?, &request).await
}

#[tokio::test]
#[ignore = "Needs the local command runner, process helper and IEVOLVE_TEST_RUST_TOOLCHAIN"]
async fn replay_missed_block_swap() -> Result {
    let task = missed_case().await?;
    let project = &task.project;
    let before = contents(project)?;
    let store = task.access.project_store(project)?;
    let job = store.schedule_review()?.ok_or("review")?;
    let page = store.review_page(&job, false)?;
    let answer = replay_reply("retrospective", page.prompt()?).await?;
    assert!(store.save_review(page, crate::background::finding(&answer))?);
    offers::prepare(&store)?;
    drop(store);
    check_offer(&task)?;

    let store = task.access.project_store(project)?;
    let job = practice::schedule(&store, project)?.ok_or("practice")?;
    let trial = Trial::load(&store, project, &job)?;
    assert!(trial.prompt().is_some());
    assert!(Trial::begin(&store, &job, &trial.binding())?);
    let answer = send(&trace("practice")?).await?;
    // The real answer chose the right example but changed the required fields.
    let fields: serde_json::Value = serde_json::from_str(&answer)?;
    assert_eq!(
        fields["failed_before"],
        "restores_final_line_1_df16217de0c1"
    );
    assert_eq!(fields["passed_after"], fields["failed_before"]);
    assert!(fields.get("test").is_none());
    assert!(trial.save(&store, &answer)?);
    drop(store);
    assert_eq!(outcome(&task)?, Practice::EvidenceMismatch);
    assert_eq!(contents(project)?, before);
    Ok(())
}
