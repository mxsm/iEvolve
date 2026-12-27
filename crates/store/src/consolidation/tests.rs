use super::*;
use crate::{evidence::Kind, queue::Control, tests::Vault};

type Test = Result<(), Box<dyn std::error::Error>>;
fn draft(text: &str) -> Draft {
    Draft {
        topic: "Orders".into(),
        text: text.into(),
        scope: "project".into(),
        cues: vec!["currency".into()],
    }
}

fn example(store: &Store) -> Result<(Job, Proposal), StoreError> {
    let key = SecretString::from("");
    store.set_collection(true)?;
    store.queue_control(Control::Enable)?;
    let session = store.create_session()?;
    let id = store
        .collect(
            &session,
            1,
            Kind::Correction,
            "Keep amounts in cents.",
            &key,
        )?
        .ok_or(StoreError::Missing)?;
    let job = store
        .schedule_consolidation(true)?
        .ok_or(StoreError::Missing)?;
    Ok((
        job,
        Proposal {
            action: Action::Add,
            draft: draft("Keep amounts in cents."),
            targets: vec![],
            quotes: vec![Quote {
                id,
                quote: "amounts in cents".into(),
            }],
        },
    ))
}

#[test]
fn deleting_a_visible_source_invalidates_copies_even_in_other_topics() -> Test {
    let tmp = tempfile::tempdir()?;
    let store = Store::open_in(tmp.path(), &Vault::default())?;
    let (job, mut p) = example(&store)?;
    let key = SecretString::from("");
    let copied = "Keep all backups offline.";
    let source = store.remember(
        Draft {
            topic: "Backups".into(),
            ..draft(copied)
        },
        &key,
    )?;
    p.draft.text = copied.into();
    assert!(store.save_page(store.page(&job, false)?, vec![p], &key)?);
    assert_eq!(store.candidate_count()?, 1);
    store.forget(&store.deletion(source)?, false)?;
    assert_eq!(store.candidate_count()?, 0);
    Ok(())
}

#[test]
fn candidates_commit_once_with_verbatim_sources_and_no_active_memory() -> Test {
    let tmp = tempfile::tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(tmp.path(), &vault)?;
    let (job, proposal) = example(&store)?;
    let page = store.page(&job, false)?;
    assert!(page.prompt()?.contains("Keep amounts in cents."));
    drop(page);
    drop(store);
    let store = Store::open_in(tmp.path(), &vault)?;
    assert_eq!(store.schedule_consolidation(true)?, Some(job.clone()));
    assert!(store.candidates()?.is_empty());
    let mut fake = proposal.clone();
    fake.quotes[0].id += 1;
    let mut paraphrase = proposal.clone();
    paraphrase.quotes[0].quote = "amounts are in cents".into();
    let mut leak = proposal.clone();
    leak.draft.text = "sensitive-value".into();
    let mut disguised = proposal.clone();
    disguised.draft.cues.push(format!("sk-{}", "x".repeat(26)));
    let mut different = proposal.clone();
    different.draft.topic = "Another".into();
    let stale = store.page(&job, false)?;
    let batch = vec![
        fake,
        paraphrase,
        leak,
        disguised,
        proposal.clone(),
        different,
    ];
    assert!(store.save_page(
        store.page(&job, false)?,
        batch,
        &SecretString::from("sensitive-value")
    )?);
    assert!(!store.save_page(stale, vec![proposal.clone()], &"".into())?);
    let saved = store.candidates()?;
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].proposal, proposal);
    assert!(store.entries()?.is_empty());
    assert!(store.schedule_consolidation(true)?.is_none());
    Ok(())
}

#[test]
fn editing_a_topic_or_turning_off_collection_blocks_publication() -> Test {
    let tmp = tempfile::tempdir()?;
    let store = Store::open_in(tmp.path(), &Vault::default())?;
    let (job, p) = example(&store)?;
    let page = store.page(&job, false)?;
    let key = SecretString::from("");
    store.remember(draft("Use whole units."), &key)?;
    assert!(!store.save_page(page, vec![p.clone()], &key)?);
    assert_eq!(store.schedule_consolidation(true)?, Some(job.clone()));
    let page = store.page(&job, false)?;
    store.set_collection(false)?;
    assert!(!store.save_page(page, vec![p], &key)?);
    assert!(store.candidates()?.is_empty());
    assert_eq!(store.entries()?.len(), 1);
    Ok(())
}

#[test]
fn a_crash_between_suggestions_rolls_back_candidates_and_progress() -> Test {
    let tmp = tempfile::tempdir()?;
    let store = Store::open_in(tmp.path(), &Vault::default())?;
    let (job, p) = example(&store)?;
    let mut other = p.clone();
    other.draft.text = "Retain cents for order totals.".into();
    store.candidates()?;
    store.db.execute_batch("CREATE TEMP TRIGGER interrupt BEFORE INSERT ON consolidation_candidate WHEN (SELECT count(*) FROM consolidation_candidate)>0 BEGIN SELECT RAISE(ABORT,'interrupted'); END;")?;
    assert!(
        store
            .save_page(store.page(&job, false)?, vec![p, other], &"".into())
            .is_err()
    );
    assert!(store.candidates()?.is_empty());
    assert_eq!(store.next_job()?, Some(job));
    Ok(())
}

#[test]
fn every_change_kind_stays_pending_and_local_entries_are_not_sent_to_cloud() -> Test {
    let tmp = tempfile::tempdir()?;
    let store = Store::open_in(tmp.path(), &Vault::default())?;
    let (job, p) = example(&store)?;
    let key = SecretString::from("");
    let a = store.remember(draft("Local rule A."), &key)?;
    let b = store.remember(
        Draft {
            cues: vec!["other".into()],
            ..draft("Local rule B.")
        },
        &key,
    )?;
    store.memory_local(a)?;
    let before = store.entries()?;
    let cloud = store.page(&job, true)?;
    assert!(!cloud.prompt()?.contains("Local rule A."));
    let page = store.page(&job, false)?;
    assert!(page.prompt()?.contains("Local rule A."));
    let mut plans = vec![p.clone()];
    for (action, targets) in [
        (Action::Merge, vec![a, b]),
        (Action::Link, vec![a, b]),
        (Action::Cue, vec![a]),
        (Action::Outdated, vec![a]),
        (Action::Link, vec![a, a]),
        (Action::Merge, vec![a, 9000]),
    ] {
        plans.push(Proposal {
            action,
            targets,
            ..p.clone()
        });
    }
    assert!(store.save_page(page, plans, &key)?);
    assert_eq!(store.candidates()?.len(), 5);
    assert_eq!(store.entries()?, before);
    // Removing a source cannot strand a copy of its words in a pending draft.
    store
        .db
        .execute("DELETE FROM evidence WHERE id=?1", [p.quotes[0].id])?;
    assert!(store.candidates()?.is_empty());
    Ok(())
}

#[test]
fn withdraw_old_candidates_and_allow_unrelated_topic_edits() -> Test {
    let tmp = tempfile::tempdir()?;
    let store = Store::open_in(tmp.path(), &Vault::default())?;
    assert_eq!(store.candidate_count()?, 0);
    let (job, p) = example(&store)?;
    let key = SecretString::from("");
    let other = store.remember(
        Draft {
            topic: "Backups".into(),
            ..draft("Save daily.")
        },
        &key,
    )?;
    let page = store.page(&job, false)?;
    store.memory_local(other)?;
    assert!(store.save_page(page, vec![p], &key)?);
    assert_eq!(store.candidate_count()?, 1);
    store.db.execute(
        "UPDATE consolidation_candidate SET created=unixepoch()-2592000",
        [],
    )?;
    assert_eq!(store.candidate_count()?, 0);
    assert!(store.candidates()?.is_empty());
    Ok(())
}

#[test]
fn equal_job_and_evidence_numbers_never_transfer_across_catalogs() -> Test {
    let a = tempfile::tempdir()?;
    let b = tempfile::tempdir()?;
    let vault = Vault::default();
    let first = Store::open_in(a.path(), &vault)?;
    let other = Store::open_in(b.path(), &vault)?;
    let (job, p) = example(&first)?;
    assert_eq!(job, example(&other)?.0);
    assert!(!other.save_page(first.page(&job, false)?, vec![p], &"".into())?);
    assert!(other.candidates()?.is_empty());
    assert_eq!(other.next_job()?, Some(job));
    Ok(())
}

#[test]
fn disabling_memory_stops_sending_entries_even_when_previously_shared() -> Test {
    let tmp = tempfile::tempdir()?;
    let store = Store::open_in(tmp.path(), &Vault::default())?;
    let (job, _) = example(&store)?;
    store.allow_new_memory(true)?;
    store.remember(draft("Use old units."), &"".into())?;
    assert!(store.page(&job, true)?.prompt()?.contains("Use old units."));
    store.set_recall(false)?;
    for cloud in [true, false] {
        assert!(
            !store
                .page(&job, cloud)?
                .prompt()?
                .contains("Use old units.")
        );
    }
    Ok(())
}
