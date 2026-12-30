//! Deterministic SQL-count regression and an opt-in timing experiment.
use super::*;
use crate::memory::{Details, Kind, When};
use crate::tests::Vault;
use rusqlite::trace::{TraceEvent, TraceEventCodes};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};

type Test<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
const HIT: &str = "src/area_00001.rs src/area_00002.rs src/area_00003.rs";
const MISS: &str = "unrelated/ui/menus.tsx";

// Skip interactive conflict detection during setup. These rows have unique
// subjects. Match does not use the full-text index. No writes are timed.
fn populate(store: &Store, count: i64) -> Test {
    let tx = store.db.unchecked_transaction()?;
    let mut insert = tx.prepare(
        "INSERT INTO memory(topic,text,scope,cues,subject,source,confirmed,status,
            sharing,confirmed_at,kind,place) VALUES
         (?1,?2,'source',?3,?4,'user',1,'active','allowed',unixepoch(),?5,?6)",
    )?;
    for n in 1..=count {
        let path = format!("src/area_{n:05}.rs");
        let (text, cues, kind, place) = match n % 4 {
            1 => (format!("Keep {path} compatible"), vec![], None, None),
            2 => (
                format!("Recheck area {n}"),
                vec!["recheck_area"],
                Some("todo"),
                Some(&path),
            ),
            _ => (format!("Retain rule {n}"), vec![path.as_str()], None, None),
        };
        insert.execute(params![
            format!("Area {n}"),
            text,
            serde_json::to_string(&cues)?,
            path,
            kind,
            place
        ])?;
    }
    drop(insert);
    tx.commit()?;
    Ok(())
}

// The per-ID implementation before #524, retained only as the control.
// Both paths use the same eligibility, ranking and final hydration code.
impl Store {
    fn legacy_matches(&self, text: &str, local: bool) -> Result<HashMap<i64, f64>> {
        let text = search::phrase(text);
        let ids = self
            .db
            .prepare_cached(&format!(
                "SELECT id FROM memory WHERE {USABLE} AND (?1 OR sharing='allowed')"
            ))?
            .query_map([local], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<i64>>>()?;
        let mut found = HashMap::new();
        for id in ids {
            let Entry { draft, details, .. } = entry(&self.db, id)?;
            let mut cues: Vec<&str> = if draft.plain() {
                search::code_names(&draft.text)
            } else {
                draft.cues.iter().map(String::as_str).collect()
            };
            if let Some(When::Path(path)) = &details.when {
                cues.push(path);
            }
            let longest = cues
                .into_iter()
                .filter_map(search::cue)
                .filter(|cue| text.contains(cue.as_str()))
                .map(|cue| cue.len())
                .max();
            if let Some(size) = longest {
                found.insert(id, size as f64);
            }
        }
        Ok(found)
    }
}

#[derive(Clone, Copy, Debug)]
enum Lookup {
    Legacy,
    Stream,
}

impl Lookup {
    fn get(
        self,
        store: &Store,
        query: &str,
        audience: Audience,
        seen: &[i64],
    ) -> Result<Vec<Entry>> {
        if matches!(self, Self::Stream) {
            return store.recall(query, audience, Recall::Match, seen);
        }
        if !store.eligible(audience)? {
            return Ok(vec![]);
        }
        let local = audience == Audience::Local;
        let scores = store.legacy_matches(query, local)?;
        store
            .rank_scores(local, Recall::Match, seen, &scores)?
            .iter()
            .take(3)
            .map(|r| entry(&store.db, r.id))
            .collect()
    }
}

fn statements(store: &mut Store, query: &str, lookup: Lookup) -> Test<usize> {
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    store.db.trace_v2(
        TraceEventCodes::SQLITE_TRACE_STMT,
        Some(move |_: TraceEvent<'_>| {
            seen.fetch_add(1, Ordering::Relaxed);
        }),
    )?;
    let result = lookup.get(store, query, Audience::Local, &[]);
    store
        .db
        .trace_v2::<fn(TraceEvent<'_>)>(TraceEventCodes::empty(), None)?;
    result?;
    Ok(count.load(Ordering::Relaxed))
}

#[test]
#[ignore = "release-mode latency measurement, no timing thresholds"]
fn measure_recall_cues() -> Test {
    const WARMUP: usize = 5;
    const SAMPLES: usize = 41;
    for count in [100, 1_000, 10_000] {
        let dir = tempfile::tempdir()?;
        let vault = Vault::default();
        let mut store = Store::open_in(dir.path(), &vault)?;
        populate(&store, count)?;
        for (name, query, ids) in [("hit", HIT, vec![3, 2, 1]), ("miss", MISS, vec![])] {
            let lookups = [Lookup::Legacy, Lookup::Stream];
            let mut times = [Vec::new(), Vec::new()];
            for i in 0..WARMUP + SAMPLES {
                let mut outputs = Vec::new();
                for j in [i % 2, 1 - i % 2] {
                    let start = Instant::now();
                    let actual = lookups[j].get(&store, query, Audience::Local, &[])?;
                    let micros = start.elapsed().as_micros();
                    assert_eq!(actual.iter().map(|e| e.id).collect::<Vec<_>>(), ids);
                    if i >= WARMUP {
                        times[j].push(micros);
                    }
                    outputs.push(actual);
                }
                assert_eq!(outputs[0], outputs[1]);
            }
            for (lookup, mut samples) in lookups.into_iter().zip(times) {
                let sql = statements(&mut store, query, lookup)?;
                samples.sort_unstable();
                let median = samples[SAMPLES / 2];
                let p95 = samples[(SAMPLES * 95).div_ceil(100) - 1];
                eprintln!(
                    "recall kind={lookup:?} n={count} query={name} sql={sql} samples={SAMPLES} p50_us={median} p95_us={p95}"
                );
            }
        }
    }
    Ok(())
}

fn compare(store: &Store, text: &str, audience: Audience, seen: &[i64]) -> Test<Vec<i64>> {
    let expected = Lookup::Legacy.get(store, text, audience, seen)?;
    let actual = Lookup::Stream.get(store, text, audience, seen)?;
    assert_eq!(actual, expected, "mismatch for {text:?}, {audience:?}");
    Ok(actual.into_iter().map(|entry| entry.id).collect())
}

#[test]
fn recall_statement_count_is_independent_of_candidate_count() -> Test {
    for count in [20, 400] {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open_in(dir.path(), &Vault::default())?;
        populate(&store, count)?;
        for (query, bound) in [(MISS, 2), (HIT, 9), ("recheck_area", 9)] {
            let statements = statements(&mut store, query, Lookup::Stream)?;
            assert!(
                (1..=bound).contains(&statements),
                "{query} used {statements} statements"
            );
        }
        assert_eq!(compare(&store, HIT, Audience::Local, &[])?, [3, 2, 1]);
        assert!(compare(&store, MISS, Audience::Local, &[])?.is_empty());
        let session = store.create_session()?;
        store.record_citation(&session, 1, &[2])?;
        assert_eq!(
            compare(&store, "recheck_area", Audience::Local, &[])?,
            [2, count - 2, count - 6]
        );
        assert_eq!(
            compare(&store, "recheckArea", Audience::Local, &[2, count - 2])?,
            [count - 6, count - 10, count - 14]
        );
    }
    Ok(())
}

#[test]
fn recall_cues_follow_corrections_revocation_and_deletion_in_identical_projects() -> Test {
    let first = tempfile::tempdir()?;
    let twin = tempfile::tempdir()?;
    let vault = Vault::default();
    let key = "".into();
    let draft = |path: &str| Draft {
        topic: "Code".into(),
        scope: "handler".into(),
        text: format!("Review {path}"),
        cues: vec![path.into()],
    };
    let old = "src/检查_old.rs";
    let new = "src/更正_new.rs";
    let seed = |dir: &tempfile::TempDir| -> Test<i64> {
        let store = Store::open_in(dir.path(), &vault)?;
        store.allow_new_memory(true)?;
        let id = store.remember(draft(old), &key)?;
        assert_eq!(compare(&store, old, Audience::Cloud, &[])?, [id]);
        Ok(id)
    };
    let id = seed(&first)?;
    assert_eq!(id, seed(&twin)?);
    let corrected = {
        let store = Store::open_in(first.path(), &vault)?;
        let next = store.correct_memory(id, draft(new), &key)?;
        assert!(compare(&store, old, Audience::Local, &[])?.is_empty());
        assert_eq!(compare(&store, new, Audience::Cloud, &[])?, [next]);
        store.allow_new_memory(false)?;
        assert!(compare(&store, new, Audience::Cloud, &[])?.is_empty());
        store.allow_new_memory(true)?;
        store.memory_local(next)?;
        assert!(compare(&store, new, Audience::Cloud, &[])?.is_empty());
        next
    };
    {
        let store = Store::open_in(first.path(), &vault)?;
        assert!(compare(&store, new, Audience::Cloud, &[])?.is_empty());
        assert_eq!(compare(&store, new, Audience::Local, &[])?, [corrected]);
        store.forget(&store.deletion(corrected)?, false)?;
        assert!(compare(&store, new, Audience::Local, &[])?.is_empty());
    }
    let store = Store::open_in(first.path(), &vault)?;
    assert!(compare(&store, &format!("{old} {new}"), Audience::Local, &[])?.is_empty());
    let other = Store::open_in(twin.path(), &vault)?;
    assert_eq!(compare(&other, old, Audience::Cloud, &[])?, [id]);
    assert!(compare(&other, new, Audience::Local, &[])?.is_empty());
    Ok(())
}

#[test]
fn recall_keeps_legacy_plain_text_due_dates_and_current_path_rules() -> Test {
    let dir = tempfile::tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let key = "".into();
    let local = Audience::Local;
    let legacy = store.remember(
        Draft {
            topic: "General".into(),
            scope: "project".into(),
            text: "Maintain readV1 compatibility".into(),
            cues: vec!["Maintain".into()],
        },
        &key,
    )?;
    assert!(compare(&store, "Maintain", local, &[])?.is_empty());
    assert_eq!(compare(&store, "read_v1", local, &[])?, [legacy]);
    let id = store.remember(
        Draft {
            topic: "Review".into(),
            scope: "pages".into(),
            text: "Review the menu".into(),
            cues: vec!["review_menu".into()],
        },
        &key,
    )?;
    let todo = |when| Details {
        kind: Some(Kind::Todo),
        when: Some(when),
        ..Details::default()
    };
    let path = "src/菜单.rs";
    store.set_details(id, todo(When::Date("2999-01-01".into())), &key)?;
    assert!(compare(&store, "review_menu", local, &[])?.is_empty());
    store.set_details(id, todo(When::Path(path.into())), &key)?;
    assert_eq!(compare(&store, path, local, &[])?, [id]);
    store.set_gone(id, true)?;
    assert!(compare(&store, path, local, &[])?.is_empty());
    store.set_gone(id, false)?;
    let mut expired = todo(When::Path(path.into()));
    expired.until = Some("2000-01-01".into());
    store.set_details(id, expired, &key)?;
    assert!(compare(&store, path, local, &[])?.is_empty());
    store.set_recall(false)?;
    assert!(compare(&store, "readV1", local, &[])?.is_empty());
    Ok(())
}
