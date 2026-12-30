//! The question is held out from indexing. Each row has exactly one gold entry.
use super::*;
use crate::tests::Vault;

mod bilingual;

type Test<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

// Preserve the original fixture row even when a confirmation replaces its entry ID.
fn rankings(store: &Store, questions: &[(i64, &str)]) -> Test<Vec<Vec<usize>>> {
    let mut ranked = Vec::new();
    let mut missed = vec![];
    for (row, (_, question)) in questions.iter().enumerate() {
        let result = store.recall(question, Audience::Local, Recall::Search, &[])?;
        assert!(result.len() <= 10);
        let rows = result
            .iter()
            .map(|entry| {
                questions
                    .iter()
                    .position(|(id, _)| *id == entry.id)
                    .map(|index| index + 1)
                    .ok_or("unexpected memory entry")
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        if !rows.contains(&(row + 1)) {
            missed.push(row + 1);
        }
        ranked.push(rows);
    }
    eprintln!(
        "Hits in top 10 = {}/50, missed rows = {missed:?}",
        50 - missed.len()
    );
    assert!(missed.is_empty());
    Ok(ranked)
}

#[cfg(feature = "learning")]
const EXTRA: &str = "pair_order_check";

#[cfg(feature = "learning")]
fn suggest_cue(store: &Store, target: i64) -> Test {
    use crate::{
        consolidation::{Action, Proposal, Quote},
        evidence::Kind,
        queue::Control,
    };
    let key = SecretString::from("");
    let mut draft = store
        .usable_memory(target, Audience::Local)?
        .ok_or("missing target")?
        .draft;
    draft.cues.push(EXTRA.into());
    store.set_collection(true)?;
    store.queue_control(Control::Enable)?;
    let session = store.create_session()?;
    let id = store
        .collect(
            &session,
            1,
            Kind::Correction,
            "Keep reversed regression cases in pair_order_check.",
            &key,
        )?
        .ok_or("missing fixture evidence")?;
    let job = store
        .schedule_consolidation(true)?
        .ok_or("missing consolidation job")?;
    let suggestion = Proposal {
        action: Action::Cue,
        draft,
        targets: vec![target],
        quotes: vec![Quote {
            id,
            quote: EXTRA.into(),
        }],
    };
    assert!(store.save_page(store.page(&job, false)?, vec![suggestion], &key)?);
    Ok(())
}

#[test]
fn strsim_top_ten_recall() -> Test {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/memory/strsim.tsv");
    let corpus = std::fs::read_to_string(&path)?;
    let temp = tempfile::tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(temp.path(), &vault)?;
    let mut questions = vec![];
    let mut cues = vec![];
    for row in corpus.lines().skip(1) {
        let fields = row.split('\t').collect::<Vec<_>>();
        let [topic, scope, cue, text, question] = fields.as_slice() else {
            return Err("invalid benchmark row".into());
        };
        let id = store.remember(
            Draft {
                topic: topic.to_string(),
                text: text.to_string(),
                scope: scope.to_string(),
                cues: vec![cue.to_string()],
            },
            &"".into(),
        )?;
        questions.push((id, *question));
        cues.push((id, *cue));
    }
    assert_eq!(questions.len(), 50);
    drop(store);
    let store = Store::open_in(temp.path(), &vault)?;
    let original = rankings(&store, &questions)?;

    // During a session a cue brings back its entry, and other text brings
    // back nothing.
    let during = |text: &str| store.recall(text, Audience::Local, Recall::Match, &[]);
    for (id, cue) in &cues {
        let found = during(&format!("error: the check of {cue} failed at line 3"))?;
        assert!(
            found.len() <= 3 && found.iter().any(|e| e.id == *id),
            "{cue}"
        );
    }
    let unrelated = std::fs::read_to_string(path.with_file_name("unrelated.txt"))?;
    let mut wrong = 0;
    for line in unrelated.lines() {
        for entry in during(line)? {
            eprintln!("Unrelated line {line:?} recalled {:?}", entry.draft.cues);
            wrong += 1;
        }
    }
    eprintln!(
        "During a session, {}/50 cues matched and {} unrelated lines recalled {wrong} entries",
        cues.len(),
        unrelated.lines().count()
    );
    assert_eq!(wrong, 0);
    assert_eq!(unrelated.lines().count(), 12);

    #[cfg(feature = "learning")]
    {
        suggest_cue(&store, questions[49].0)?;
        drop(store);
        let store = Store::open_in(temp.path(), &vault)?;
        assert_eq!(rankings(&store, &questions)?, original);
        assert!(
            store
                .recall(EXTRA, Audience::Local, Recall::Match, &[])?
                .is_empty()
        );
        let saved = store.candidates()?;
        let [candidate] = saved.as_slice() else {
            return Err("expected one pending cue".into());
        };
        let new = store
            .review_candidate(candidate.id, Decision::Confirm, &"".into())?
            .ok_or("missing confirmed entry")?;
        questions[49].0 = new;
        drop(store);
        let store = Store::open_in(temp.path(), &vault)?;
        assert!(
            store
                .recall(EXTRA, Audience::Local, Recall::Match, &[])?
                .iter()
                .any(|e| e.id == new)
        );
        rankings(&store, &questions)?;
    }

    // Emit only original, one-based fixture row numbers for the optional comparison.
    println!("STRSIM_RANKS={}", serde_json::to_string(&original)?);
    Ok(())
}
