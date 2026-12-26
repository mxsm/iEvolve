//! The question is held out from indexing. Each row has exactly one gold entry.
use super::*;
use crate::tests::Vault;

#[test]
fn strsim_top_ten_recall() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/memory/strsim.tsv");
    let corpus = std::fs::read_to_string(path)?;
    let temp = tempfile::tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(temp.path(), &vault)?;
    let mut questions = vec![];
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
    Ok(())
}
