use super::*;
use crate::{access::tests::FakeStore, pack::proposal, review::holdout::commits};
use ievolve_store::{
    consolidation::Quote,
    eval::{Class, Split, commit_key},
    retrospective::Review,
};

#[test]
fn holdout_removes_both_hits_only_in_its_own_project_even_after_removal()
-> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let vault = FakeStore::default();
    let project = temp.path().join("project");
    let other = temp.path().join("other");
    let ids = commits(&project, "next")?;
    assert_eq!(ids, commits(&other, "next")?);
    let [base, held, tip] = ids;
    let offer = Offer {
        id: 1,
        saved: true,
        effect_claim: "unproven".into(),
        proposal: proposal::build(&Review {
            id: 1,
            cause: "Missing regression test.".into(),
            guess: false,
            quotes: vec![Quote {
                id: 1,
                quote: "cart.js lacked coverage.".into(),
            }],
        })?,
    };
    let hits = |store: &Store, root: &Path| -> Result<_, StoreError> {
        Ok(replay(store, root, &offer)?
            .changes
            .into_iter()
            .filter(|row| row.applies)
            .map(|row| row.commit)
            .collect::<Vec<_>>())
    };
    let state = temp.path().join("state");
    let store = Store::open_in(&state, &vault)?;
    let expected = [tip, held.clone()];
    assert_eq!(hits(&store, &project)?, expected);
    let save = |store: &Store, split| {
        store.save_evaluation(
            split,
            Class::Positive,
            &commit_key(&held),
            &"a".repeat(64),
            b"fixture",
        )
    };
    let entry = save(&store, Split::Holdout)?;
    let report = replay(&store, &project, &offer)?;
    assert_eq!(report.reason, Some("no_matching_changes"));
    assert_eq!(report.changes.len(), 1);
    assert_eq!(report.changes[0].commit, base);
    store.remove_evaluation(entry.id)?;
    drop(store);
    let reopened = Store::open_in(&state, &vault)?;
    assert!(hits(&reopened, &project)?.is_empty());
    let independent = Store::open_in(&temp.path().join("other-state"), &vault)?;
    save(&independent, Split::Practice)?;
    assert_eq!(hits(&independent, &other)?, expected);
    rusqlite::Connection::open(state.join("state.db"))?
        .execute_batch("ALTER TABLE evaluation_split RENAME TO unavailable")?;
    assert!(replay(&reopened, &project, &offer).is_err());
    Ok(())
}
