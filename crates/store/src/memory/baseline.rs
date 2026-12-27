//! The question is held out from indexing. Each row has exactly one gold entry.
use super::*;
use crate::tests::Vault;

#[test]
fn strsim_top_ten_recall() -> std::result::Result<(), Box<dyn std::error::Error>> {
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
    let mut missed = vec![];
    for (id, question) in &questions {
        let result = store.recall(question, Audience::Local, Recall::Search, &[])?;
        assert!(result.len() <= 10);
        if !result.iter().any(|e| e.id == *id) {
            missed.push(*id);
        }
    }
    eprintln!(
        "Hits in top 10 = {}/50, missed rows = {missed:?}",
        50 - missed.len()
    );
    assert!(missed.is_empty());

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
    Ok(())
}
