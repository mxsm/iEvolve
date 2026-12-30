//! Public development fixtures. Gold labels stay out of all ranking calls.
use super::*;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, time::Instant};

const CORPUS: &str = "0f419f2269c61a86e6d5738f438ef12114246798ac47c14dba2f6621aa4fc50f";
const QUERIES: &str = "a35aafc354b23a1bca2b4447e945b798542c10e4aaa82c4084295d8fdc23eb55";

fn fixture(name: &str, digest: &str) -> Test<String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/memory")
        .join(name);
    let text = std::fs::read_to_string(path)?.replace("\r\n", "\n");
    assert_eq!(hex::encode(Sha256::digest(text.as_bytes())), digest);
    Ok(text)
}

#[test]
fn bilingual_recall_fixture() -> Test {
    let corpus = fixture("strsim.tsv", CORPUS)?;
    let probes = fixture("bilingual.tsv", QUERIES)?;
    let temp = tempfile::tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(temp.path(), &vault)?;
    let mut source = Vec::new();
    for row in corpus.lines().skip(1) {
        let fields = row.split('\t').collect::<Vec<_>>();
        let [topic, scope, cue, text, _] = fields.as_slice() else {
            return Err("invalid document".into());
        };
        let draft = Draft {
            topic: (*topic).into(),
            scope: (*scope).into(),
            cues: vec![(*cue).into()],
            text: (*text).into(),
        };
        let id = store.remember(draft.clone(), &"".into())?;
        source.push((id, draft));
    }
    assert_eq!(source.len(), 50);
    drop(store);
    let store = Store::open_in(temp.path(), &vault)?;
    let mut languages = [BTreeSet::new(), BTreeSet::new()];
    let mut negatives = [0; 3];
    let mut inputs = Vec::new();
    for line in probes.lines().skip(1) {
        let parts = line.split('\t').collect::<Vec<_>>();
        let [group, gold, text] = parts.as_slice() else {
            return Err("invalid probe".into());
        };
        let group = ["en", "zh", "path"]
            .iter()
            .position(|g| g == group)
            .ok_or("group")?;
        let gold = gold.parse::<usize>()?;
        assert!(!text.is_empty() && gold <= source.len());
        if gold == 0 {
            negatives[group] += 1;
        } else if group < 2 {
            assert!(languages[group].insert(gold));
        }
        inputs.push(*text);
    }
    assert_eq!(languages[0], languages[1]);
    assert_eq!(languages[0].len(), 50);
    assert_eq!(negatives, [12, 12, 6]);
    assert_eq!(inputs.len(), 142);

    let mut runs = serde_json::Map::new();
    for (name, mode) in [
        ("initial", Recall::Start),
        ("search", Recall::Search),
        ("cue", Recall::Match),
    ] {
        let query = |text| match mode {
            Recall::Start => store
                .initial_memory(text, Audience::Local, &[])
                .map(|m| m.entries),
            _ => store.recall(text, Audience::Local, mode, &[]),
        };
        let mut rows = Vec::new();
        let mut nanos = Vec::new();
        for text in &inputs {
            let expected = query(text)?;
            let start = Instant::now();
            let result = query(text)?;
            nanos.push(start.elapsed().as_nanos() as u64);
            assert_eq!(result, expected);
            let mut ids = vec![];
            for entry in result {
                let pos = source
                    .iter()
                    .position(|(id, draft)| *id == entry.id && *draft == entry.draft)
                    .ok_or("foreign or changed entry")?;
                ids.push(pos + 1);
            }
            ids.truncate(10);
            rows.push(ids);
        }
        runs.insert(name.into(), json!({"rows":rows,"ns":nanos}));
    }
    let output =
        json!({"version":1,"corpus":CORPUS,"queries":QUERIES,"audience":"local","runs":runs});
    println!("BILINGUAL_RANKS={output}");
    Ok(())
}

#[test]
fn bilingual_recall_excludes_billing_and_an_identically_named_foreign_entry() -> Test {
    let temp = tempfile::tempdir()?;
    let vault = Vault::default();
    let a = temp.path().join("one");
    let b = temp.path().join("two");
    let draft = |text: &str| Draft {
        topic: "Billing".into(),
        scope: "invoices".into(),
        cues: vec!["billing_total".into()],
        text: text.into(),
    };
    for (dir, text) in [
        (&a, "Preserve invoice cents"),
        (&b, "Keep foreign invoices separate"),
    ] {
        let store = Store::open_in(dir, &vault)?;
        store.allow_new_memory(true)?;
        assert_eq!(store.remember(draft(text), &"".into())?, 1);
    }
    let store = Store::open_in(&a, &vault)?;
    for audience in [Audience::Local, Audience::Cloud] {
        for text in ["What is in the menu files?", "菜单使用哪些颜色？"] {
            let start = store.initial_memory(text, audience, &[])?;
            assert!(start.entries.is_empty() && start.topics.is_empty());
            assert!(
                store
                    .recall("ui/menu.rs", audience, Recall::Match, &[])?
                    .is_empty()
            );
        }
        for mode in [Recall::Start, Recall::Match, Recall::Search] {
            let entries = store.recall("billing_total", audience, mode, &[])?;
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].draft.text, "Preserve invoice cents");
        }
    }
    store.memory_local(1)?;
    for mode in [Recall::Start, Recall::Match, Recall::Search] {
        assert!(
            store
                .recall("billing_total", Audience::Cloud, mode, &[])?
                .is_empty()
        );
    }
    Ok(())
}
