//! Only a controller decision applies an evidence-backed proposal.
use super::{Draft, Result, Store, StoreError};
use secrecy::SecretString;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Confirm,
    Edit(Draft),
    Ignore,
}

use super::{Connection, Details, Entry, OptionalExtension, index, params, retire, rivals};
use crate::consolidation::{Action, Proposal};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

// Retain identifiers and a check of the resulting state, never another copy
// of the memory text. The originals stay in the normal version history.
#[derive(Default, Serialize, Deserialize)]
struct Undo {
    made: Vec<i64>,
    retired: Vec<i64>,
    targets: Vec<i64>,
    /// Lowercase. Missing in records of batches that had a single topic.
    #[serde(default)]
    topics: BTreeSet<String>,
    after: String,
}

fn json<T: Serialize>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|_| StoreError::Corrupt)
}

fn decode<T: serde::de::DeserializeOwned>(value: String) -> Result<T> {
    serde_json::from_str(&value).map_err(|_| StoreError::Corrupt)
}

fn related<'a>(entries: &'a [Entry], topics: &BTreeSet<String>, targets: &[i64]) -> Vec<&'a Entry> {
    entries
        .iter()
        .filter(|e| topics.contains(&e.draft.topic.to_lowercase()) || targets.contains(&e.id))
        .collect()
}

fn snapshot(entries: &[Entry], proposal: &Proposal) -> Result<String> {
    let topic = [proposal.draft.topic.to_lowercase()].into();
    json(&related(entries, &topic, &proposal.targets))
}

impl Undo {
    fn load(db: &Connection, batch: i64, entries: &[Entry]) -> Result<Option<Self>> {
        let row = db
            .query_row(
                "SELECT state FROM consolidation_undo WHERE batch=?1",
                [batch],
                |r| r.get(0),
            )
            .optional()?;
        let Some(row) = row else { return Ok(None) };
        let mut undo: Self = decode(row)?;
        if undo.topics.is_empty() {
            let anchor = undo
                .made
                .first()
                .or(undo.targets.first())
                .ok_or(StoreError::Corrupt)?;
            let first = entries
                .iter()
                .find(|e| e.id == *anchor)
                .ok_or(StoreError::InvalidMemory)?;
            undo.topics.insert(first.draft.topic.to_lowercase());
        }
        if undo.stamp(db, entries)? != undo.after {
            return Err(StoreError::InvalidMemory);
        }
        Ok(Some(undo))
    }

    fn stamp(&self, db: &Connection, entries: &[Entry]) -> Result<String> {
        let mut data = serde_json::to_vec(&(&self.made, &self.retired, &self.targets))
            .map_err(|_| StoreError::Corrupt)?;
        // Include exact check times, hidden replacement pointers and links,
        // which the human-readable Entry view does not carry.
        let mut extra = db.prepare(
            "SELECT json_array(confirmed_at,checked,doubt,reminded,replaced_by,
                (SELECT json_group_array(json_array(a,b,batch)) FROM
                (SELECT a,b,batch FROM consolidation_link WHERE a=?1 OR b=?1 ORDER BY a,b)))
             FROM memory WHERE id=?1",
        )?;
        for entry in related(entries, &self.topics, &self.targets) {
            // Undo leaves historical versions. Unrelated, retired versions must
            // not block the next undo. Keep every ID this batch touched.
            if entry.status == "retired"
                && !self.made.contains(&entry.id)
                && !self.targets.contains(&entry.id)
                && !self.retired.contains(&entry.id)
            {
                continue;
            }
            let raw: String = extra.query_row([entry.id], |r| r.get(0))?;
            serde_json::to_writer(&mut data, &(entry, raw)).map_err(|_| StoreError::Corrupt)?;
        }
        Ok(crate::blob::digest(&data))
    }
}

impl Store {
    fn init_review(&self) -> Result<()> {
        self.init_candidates()?;
        self.db.execute_batch(
            "CREATE TABLE IF NOT EXISTS consolidation_undo(
                batch INTEGER PRIMARY KEY REFERENCES queue_job(id),
                state TEXT NOT NULL CHECK(json_valid(state))
             ) STRICT;
             CREATE TABLE IF NOT EXISTS consolidation_link(
                a INTEGER NOT NULL REFERENCES memory(id) ON DELETE CASCADE,
                b INTEGER NOT NULL REFERENCES memory(id) ON DELETE CASCADE,
                batch INTEGER NOT NULL REFERENCES queue_job(id),
                CHECK(a<b), PRIMARY KEY(a,b)
             ) STRICT;
             CREATE TABLE IF NOT EXISTS consolidation_parent(
                entry INTEGER NOT NULL REFERENCES memory(id) ON DELETE CASCADE,
                original INTEGER NOT NULL REFERENCES memory(id) ON DELETE CASCADE,
                PRIMARY KEY(entry,original)
             ) STRICT;",
        )?;
        Ok(())
    }

    /// Controller-only navigation. A link never grants model access to its other end.
    pub fn memory_links(&self, id: i64) -> Result<Vec<i64>> {
        if !self
            .db
            .prepare(
                "SELECT 1 FROM sqlite_master WHERE type='table' AND name='consolidation_link'",
            )?
            .exists([])?
        {
            return Ok(vec![]);
        }
        Ok(self
            .db
            .prepare(
                "SELECT CASE WHEN a=?1 THEN b ELSE a END FROM consolidation_link
             JOIN memory x ON x.id=a JOIN memory y ON y.id=b
             WHERE (a=?1 OR b=?1) AND x.status='active' AND y.status='active' ORDER BY 1",
            )?
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Consume a proposal once. Confirm and Edit apply the named operation;
    /// Ignore only withdraws the suggestion, even if its targets have changed.
    pub fn review_candidate(
        &self,
        id: i64,
        decision: Decision,
        key: &SecretString,
    ) -> Result<Option<i64>> {
        self.init_review()?;
        let tx = self.db.unchecked_transaction()?;
        let (batch, raw, expected): (i64, String, String) = tx
            .query_row(
                "DELETE FROM consolidation_candidate WHERE id=?1 RETURNING batch,proposal,snapshot",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?
            .ok_or(StoreError::InvalidMemory)?;
        if decision == Decision::Ignore {
            tx.commit()?;
            return Ok(None);
        }

        let mut proposal: Proposal = decode(raw)?;
        let before = self.entries()?;
        if snapshot(&before, &proposal)? != expected {
            return Err(StoreError::InvalidMemory);
        }
        if let Decision::Edit(draft) = decision {
            if draft.topic != proposal.draft.topic
                || !matches!(proposal.action, Action::Add | Action::Merge)
            {
                return Err(StoreError::InvalidMemory);
            }
            proposal.draft = draft;
        }
        if proposal.draft.clone().prepare(key)? != proposal.draft {
            return Err(StoreError::InvalidMemory);
        }
        let mut undo = Undo::load(&tx, batch, &before)?.unwrap_or_default();
        undo.topics.insert(proposal.draft.topic.to_lowercase());
        let affected = apply(&tx, batch, &before, &mut undo, proposal, key)?;
        let after = self.entries()?;
        undo.after = undo.stamp(&tx, &after)?;
        tx.execute(
            "INSERT INTO consolidation_undo(batch,state) VALUES(?1,?2)
                    ON CONFLICT(batch) DO UPDATE SET state=excluded.state",
            params![batch, json(&undo)?],
        )?;

        // Rebase only siblings that still matched just before this decision.
        // Changes by the user or another batch must still make them stale.
        let remaining = tx
            .prepare("SELECT id,proposal FROM consolidation_candidate WHERE batch=?1")?
            .query_map([batch], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (other, raw) in remaining {
            let plan: Proposal = decode(raw)?;
            tx.execute(
                "UPDATE consolidation_candidate SET snapshot=?1 WHERE id=?2 AND snapshot=?3",
                params![snapshot(&after, &plan)?, other, snapshot(&before, &plan)?],
            )?;
        }
        tx.commit()?;
        Ok(Some(affected))
    }

    /// Retain versions already seen by sessions, but never recall them again.
    /// Restore only originals that still match the batch's last checkpoint.
    pub fn undo_batch(&self, batch: i64) -> Result<()> {
        self.init_review()?;
        let tx = self.db.unchecked_transaction()?;
        let undo = Undo::load(&tx, batch, &self.entries()?)?.ok_or(StoreError::InvalidMemory)?;
        for id in undo.made {
            tx.execute(
                "UPDATE memory SET status='retired',replaced_by=NULL WHERE id=?1",
                [id],
            )?;
        }
        for id in undo.retired {
            if tx.execute(
                "UPDATE memory SET status='active',replaced_by=NULL
                           WHERE id=?1 AND status='retired'",
                [id],
            )? != 1
            {
                return Err(StoreError::InvalidMemory);
            }
        }
        tx.execute("DELETE FROM consolidation_link WHERE batch=?1", [batch])?;
        tx.execute(
            "DELETE FROM consolidation_candidate WHERE batch=?1",
            [batch],
        )?;
        tx.execute("DELETE FROM consolidation_undo WHERE batch=?1", [batch])?;
        tx.commit()?;
        Ok(())
    }
}

fn apply(
    db: &Connection,
    batch: i64,
    before: &[Entry],
    undo: &mut Undo,
    proposal: Proposal,
    key: &SecretString,
) -> Result<i64> {
    let targets = proposal
        .targets
        .iter()
        .map(|id| {
            before
                .iter()
                .find(|e| e.id == *id && e.status == "active")
                .ok_or(StoreError::InvalidMemory)
        })
        .collect::<Result<Vec<_>>>()?;
    undo.targets.extend(&proposal.targets);
    let mut draft = proposal.draft;
    let mut details = Details::default();
    match (proposal.action, targets.as_slice()) {
        (Action::Outdated, [old]) => {
            db.execute("UPDATE memory SET status='retired' WHERE id=?1", [old.id])?;
            undo.retired.push(old.id);
            return Ok(old.id);
        }
        (Action::Link, [first, second]) => {
            if db.execute(
                "INSERT INTO consolidation_link(a,b,batch)
                       VALUES(min(?1,?2),max(?1,?2),?3) ON CONFLICT DO NOTHING",
                [first.id, second.id, batch],
            )? != 1
            {
                return Err(StoreError::InvalidMemory);
            }
            return Ok(first.id);
        }
        (Action::Cue, [old]) => {
            if draft.cues.is_empty() {
                return Err(StoreError::InvalidMemory);
            }
            let mut updated = old.draft.clone();
            for cue in draft.cues {
                if !updated.cues.contains(&cue) {
                    updated.cues.push(cue);
                }
            }
            if updated == old.draft || updated.clone().prepare(key)? != updated {
                return Err(StoreError::InvalidMemory);
            }
            draft = updated;
            details = old.details.clone();
        }
        (Action::Merge, [first, second])
            if first.id != second.id
                && first.details == second.details
                && first.state.is_none()
                && second.state.is_none() =>
        {
            details = first.details.clone();
        }
        (Action::Add, []) => {}
        _ => return Err(StoreError::InvalidMemory),
    }
    // A version change must not silently disconnect a prior association.
    // The user can undo the link first and review a fresh proposal.
    for old in &targets {
        if db
            .prepare_cached("SELECT 1 FROM consolidation_link WHERE a=?1 OR b=?1")?
            .exists([old.id])?
        {
            return Err(StoreError::InvalidMemory);
        }
        if proposal.action == Action::Merge
            && !rivals(db, &old.draft, &old.details, old.id)?.is_empty()
        {
            return Err(StoreError::InvalidMemory);
        }
    }
    // A merge is not a conflict decision. Keep both originals until the user
    // has resolved any disagreement about either source or the combined rule.
    let others = rivals(db, &draft, &details, 0)?;
    if proposal.action == Action::Merge && !others.is_empty() {
        return Err(StoreError::InvalidMemory);
    }
    let conflict = others
        .iter()
        .any(|r| r.status == "active" && !proposal.targets.contains(&r.id));

    let mut evidence = std::collections::BTreeSet::new();
    for quote in proposal.quotes {
        evidence.insert(quote.id);
    }
    if evidence.is_empty() {
        return Err(StoreError::InvalidMemory);
    }
    let mut outside = targets.iter().any(|e| e.source == "outside");
    for id in &evidence {
        outside|=db.query_row(
            "SELECT source='outside' FROM evidence JOIN consolidation_input ON evidence.id=consolidation_input.evidence
             WHERE job=?1 AND evidence.id=?2",[batch,*id],|r|r.get::<_,bool>(0)
        ).optional()?.ok_or(StoreError::InvalidMemory)?;
    }
    for target in &targets {
        evidence.extend(&target.evidence);
    }

    // Use the same candidate-first database guard as any evidence entry.
    let source = if outside { "outside" } else { "evidence" };
    let replaces = proposal.targets.first().filter(|_| !conflict);
    db.execute("INSERT INTO memory(topic,text,scope,cues,subject,source,confirmed,status,sharing,replaces,pinned)
                VALUES(?1,?2,?3,?4,?5,?6,0,'candidate','local',?7,?8)",
        params![draft.topic,draft.text,draft.scope,json(&draft.cues)?,draft.subject(),source,replaces,targets.iter().any(|t|t.pinned)])?;
    let id = db.last_insert_rowid();
    details.save(db, id)?;
    if let (Action::Cue, [old]) = (proposal.action, targets.as_slice()) {
        db.execute(
            "UPDATE memory SET (checked,doubt,reminded)=
                   (SELECT checked,doubt,reminded FROM memory WHERE id=?1) WHERE id=?2",
            [old.id, id],
        )?;
    }
    for proof in evidence {
        db.execute(
            "INSERT INTO evidence_link(memory_id,evidence_id) VALUES(?1,?2)",
            [id, proof],
        )?;
    }
    index(db, id, &draft, &details)?;
    db.execute(
        "UPDATE memory SET confirmed=1,confirmed_at=unixepoch(),status=?2 WHERE id=?1",
        params![id, if conflict { "conflict" } else { "active" }],
    )?;
    for old in targets {
        if proposal.action == Action::Merge {
            db.execute(
                "INSERT INTO consolidation_parent(entry,original) VALUES(?1,?2)",
                [id, old.id],
            )?;
        }
        if !conflict {
            retire(db, old.id, id)?;
            undo.retired.push(old.id);
        }
    }
    undo.made.push(id);
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        consolidation::{Action, Proposal, Quote},
        evidence::Kind,
        memory::{Audience, Recall},
        queue::Control,
        tests::Vault,
    };
    use tempfile::tempdir;

    type Test = std::result::Result<(), Box<dyn std::error::Error>>;

    fn draft(text: &str) -> Draft {
        Draft {
            topic: "Orders".into(),
            text: text.into(),
            scope: "project".into(),
            cues: vec![text.into()],
        }
    }

    fn offer(store: &Store, changes: Vec<(Action, Vec<i64>, Draft)>) -> Result<(i64, Vec<i64>)> {
        store.set_collection(true)?;
        store.queue_control(Control::Enable)?;
        let key = SecretString::from("");
        let id = store
            .collect(
                &store.create_session()?,
                1,
                Kind::Correction,
                "Keep cents.",
                &key,
            )?
            .ok_or(StoreError::Missing)?;
        let job = store
            .schedule_consolidation(true)?
            .ok_or(StoreError::Missing)?;
        let proposals = changes
            .into_iter()
            .map(|(action, targets, draft)| Proposal {
                action,
                targets,
                draft,
                quotes: vec![Quote {
                    id,
                    quote: "cents".into(),
                }],
            })
            .collect();
        assert!(store.save_page(store.page(&job, false)?, proposals, &key)?);
        Ok((
            job.id,
            store
                .candidates()?
                .into_iter()
                .filter(|c| c.batch == job.id)
                .map(|c| c.id)
                .collect(),
        ))
    }

    #[test]
    fn review_decisions_are_explicit_local_and_do_not_settle_a_conflict() -> Test {
        let root = tempdir()?;
        let store = Store::open_in(root.path(), &Vault::default())?;
        let key = SecretString::from("");
        store.allow_new_memory(true)?;
        let old = store.remember(draft("cents"), &key)?;
        let (batch, ids) = offer(
            &store,
            vec![
                (Action::Add, vec![], draft("ignored")),
                (Action::Add, vec![], draft("suggested")),
                (
                    Action::Add,
                    vec![],
                    Draft {
                        text: "dollars".into(),
                        ..draft("cents")
                    },
                ),
            ],
        )?;
        assert_eq!(
            store.review_candidate(ids[0], Decision::Ignore, &key)?,
            None
        );
        assert!(
            store
                .review_candidate(ids[0], Decision::Confirm, &key)
                .is_err()
        );
        assert_eq!(store.entries()?.len(), 1);
        let edited = store
            .review_candidate(ids[1], Decision::Edit(draft("rounding")), &key)?
            .ok_or("edit")?;
        let current = store.read_memory(edited, Audience::Local)?.ok_or("local")?;
        assert_eq!(current.draft, draft("rounding"));
        assert_eq!(current.evidence.len(), 1);
        assert!(store.read_memory(edited, Audience::Cloud)?.is_none());
        let rival = store
            .review_candidate(ids[2], Decision::Confirm, &key)?
            .ok_or("rival")?;
        assert_eq!(store.rivals(old)?[0].status, "conflict");
        assert!(store.read_memory(old, Audience::Local)?.is_some());
        assert!(store.read_memory(rival, Audience::Local)?.is_none());
        store.confirm_memory(rival)?;
        assert!(store.undo_batch(batch).is_err());
        assert!(store.read_memory(rival, Audience::Local)?.is_some());
        Ok(())
    }

    #[test]
    fn one_undo_restores_all_prior_entries_links_and_search_after_restart() -> Test {
        let root = tempdir()?;
        let vault = Vault::default();
        let store = Store::open_in(root.path(), &vault)?;
        let key = SecretString::from("");
        let mut ids = Vec::new();
        for name in ["one", "two", "three", "four", "five", "six"] {
            ids.push(store.remember(draft(name), &key)?);
        }
        let before = store.entries()?;
        let (batch, candidates) = offer(
            &store,
            vec![
                (Action::Merge, ids[..2].to_vec(), draft("merged")),
                (Action::Cue, vec![ids[2]], draft("additional")),
                (Action::Outdated, vec![ids[3]], draft("stale")),
                (Action::Link, ids[4..].to_vec(), draft("related")),
                (Action::Add, vec![], draft("added")),
            ],
        )?;
        assert_eq!(candidates.len(), 5);
        let mut applied = Vec::new();
        for id in candidates {
            applied.push(
                store
                    .review_candidate(id, Decision::Confirm, &key)?
                    .ok_or("confirmed")?,
            );
        }
        drop(store);
        let store = Store::open_in(root.path(), &vault)?;
        assert!(store.candidates()?.is_empty());
        for old in &ids[..4] {
            assert!(store.read_memory(*old, Audience::Local)?.is_none());
        }
        let cue = store
            .read_memory(applied[1], Audience::Local)?
            .ok_or("cue")?;
        assert_eq!(cue.draft.text, "three");
        assert_eq!(cue.draft.cues, ["three", "additional"]);
        assert_eq!(store.memory_links(ids[4])?, [ids[5]]);
        assert_eq!(store.memory_links(ids[5])?, [ids[4]]);
        assert_eq!(
            store
                .recall("merged", Audience::Local, Recall::Search, &[])?
                .len(),
            1
        );
        store.undo_batch(batch)?;
        assert!(store.memory_links(ids[4])?.is_empty());
        assert!(
            store
                .recall("merged", Audience::Local, Recall::Search, &[])?
                .is_empty()
        );
        let active = store
            .entries()?
            .into_iter()
            .filter(|e| e.status == "active")
            .collect::<Vec<_>>();
        assert_eq!(active, before);
        assert!(store.undo_batch(batch).is_err());
        Ok(())
    }

    #[test]
    fn stale_reviews_and_partial_undo_cannot_overwrite_edits_or_revive_deleted_entries() -> Test {
        let root = tempdir()?;
        let store = Store::open_in(root.path(), &Vault::default())?;
        let key = SecretString::from("");
        let id = store.remember(draft("retained"), &key)?;
        let (_, stale) = offer(
            &store,
            vec![(Action::Outdated, vec![id], draft("outdated"))],
        )?;
        store.pin_memory(id, true)?;
        assert!(
            store
                .review_candidate(stale[0], Decision::Confirm, &key)
                .is_err()
        );
        let (batch, candidates) = offer(
            &store,
            vec![
                (Action::Outdated, vec![id], draft("old")),
                (Action::Add, vec![], draft("new")),
            ],
        )?;
        store.review_candidate(candidates[0], Decision::Confirm, &key)?;
        let new = store
            .review_candidate(candidates[1], Decision::Confirm, &key)?
            .ok_or("new")?;
        store.pin_memory(new, true)?;
        let changed = store.entries()?;
        assert!(store.undo_batch(batch).is_err());
        assert_eq!(store.entries()?, changed);
        store.forget(&store.deletion(new)?, false)?;
        assert!(store.undo_batch(batch).is_err());
        assert!(store.read_memory(id, Audience::Local)?.is_none());
        assert!(!store.entries()?.iter().any(|e| e.id == new));
        Ok(())
    }

    #[test]
    fn undo_covers_every_topic_of_a_batch_and_reads_older_records() -> Test {
        let key = SecretString::from("");
        let other = |text: &str| Draft {
            topic: "Releases".into(),
            ..draft(text)
        };
        for (edited, single) in [(false, false), (true, false), (false, true)] {
            let root = tempdir()?;
            let store = Store::open_in(root.path(), &Vault::default())?;
            let old = store.remember(draft("old"), &key)?;
            let mut changes = vec![(Action::Outdated, vec![old], draft("old"))];
            if !single {
                changes.push((Action::Add, vec![], other("sign tags")));
            }
            let (batch, ids) = offer(&store, changes)?;
            let mut last = 0;
            for id in ids {
                last = store
                    .review_candidate(id, Decision::Confirm, &key)?
                    .ok_or("applied")?;
            }
            if edited {
                // The second topic of the batch changed after the decision.
                store.pin_memory(last, true)?;
                assert!(store.undo_batch(batch).is_err());
                assert!(store.read_memory(old, Audience::Local)?.is_none());
                continue;
            }
            if single {
                // Records from before batches could span topics have no list.
                store.db.execute(
                    "UPDATE consolidation_undo SET state=json_remove(state,'$.topics')",
                    [],
                )?;
            }
            store.undo_batch(batch)?;
            assert!(store.read_memory(old, Audience::Local)?.is_some());
            assert!(single || store.read_memory(last, Audience::Local)?.is_none());
        }
        Ok(())
    }

    #[test]
    fn a_merge_cannot_make_a_conflict_decision_for_the_user() -> Test {
        let root = tempdir()?;
        let store = Store::open_in(root.path(), &Vault::default())?;
        let key = SecretString::from("");
        let a = store.remember(draft("cents"), &key)?;
        let b = store.remember(draft("shipping"), &key)?;
        let c = store.remember(draft("returns"), &key)?;
        let opposing = Draft {
            text: "dollars".into(),
            ..draft("cents")
        };
        let rival = store.remember(opposing.clone(), &key)?;
        let (batch, ids) = offer(
            &store,
            vec![
                (Action::Merge, vec![a, b], draft("summary")),
                (Action::Merge, vec![b, c], opposing),
            ],
        )?;
        let before = store.entries()?;
        for id in ids {
            assert!(matches!(
                store.review_candidate(id, Decision::Confirm, &key),
                Err(StoreError::InvalidMemory)
            ));
        }
        assert_eq!(store.entries()?, before);
        assert!(store.undo_batch(batch).is_err());
        store.keep_memory(rival)?;
        let (_, ids) = offer(
            &store,
            vec![(Action::Merge, vec![a, rival], draft("units"))],
        )?;
        let before = store.entries()?;
        assert!(matches!(
            store.review_candidate(ids[0], Decision::Confirm, &key),
            Err(StoreError::InvalidMemory)
        ));
        assert_eq!(store.entries()?, before);
        Ok(())
    }

    #[test]
    fn undoing_a_later_independent_batch_leaves_the_earlier_checkpoint_valid() -> Test {
        let root = tempdir()?;
        let store = Store::open_in(root.path(), &Vault::default())?;
        let key = SecretString::from("");
        let original = store.remember(draft("first"), &key)?;
        let (first, ids) = offer(
            &store,
            vec![(Action::Outdated, vec![original], draft("old"))],
        )?;
        store.review_candidate(ids[0], Decision::Confirm, &key)?;
        let (second, ids) = offer(&store, vec![(Action::Add, vec![], draft("independent"))])?;
        let new = store
            .review_candidate(ids[0], Decision::Confirm, &key)?
            .ok_or("new")?;
        store.undo_batch(second)?;
        store.undo_batch(first)?;
        assert!(store.read_memory(original, Audience::Local)?.is_some());
        assert!(store.read_memory(new, Audience::Local)?.is_none());
        Ok(())
    }

    #[test]
    fn cue_and_merge_cannot_detach_either_end_of_a_link() -> Test {
        let root = tempdir()?;
        let store = Store::open_in(root.path(), &Vault::default())?;
        let key = SecretString::from("");
        let a = store.remember(draft("one"), &key)?;
        let b = store.remember(draft("two"), &key)?;
        let c = store.remember(draft("three"), &key)?;
        let (batch, ids) = offer(
            &store,
            vec![
                (Action::Link, vec![a, b], draft("related")),
                (Action::Cue, vec![b], draft("extra")),
                (Action::Merge, vec![c, a], draft("summary")),
            ],
        )?;
        store.review_candidate(ids[0], Decision::Confirm, &key)?;
        let before = store.entries()?;
        for id in &ids[1..] {
            assert!(matches!(
                store.review_candidate(*id, Decision::Confirm, &key),
                Err(StoreError::InvalidMemory)
            ));
        }
        assert_eq!(store.entries()?, before);
        assert_eq!(store.memory_links(a)?, [b]);
        assert_eq!(store.memory_links(b)?, [a]);
        store.undo_batch(batch)?;
        assert!(store.memory_links(a)?.is_empty());
        Ok(())
    }

    #[test]
    fn adding_a_cue_must_not_redact_or_rewrite_prior_words() -> Test {
        let root = tempdir()?;
        let store = Store::open_in(root.path(), &Vault::default())?;
        let old = store.remember(draft("old-needle"), &SecretString::from(""))?;
        let (_, ids) = offer(&store, vec![(Action::Cue, vec![old], draft("extra"))])?;
        let before = store.entries()?;
        assert!(matches!(
            store.review_candidate(ids[0], Decision::Confirm, &SecretString::from("old-needle")),
            Err(StoreError::InvalidMemory)
        ));
        assert_eq!(store.entries()?, before);
        assert_eq!(store.candidates()?.len(), 1);
        Ok(())
    }

    #[test]
    fn undo_rejects_a_changed_list_of_affected_ids() -> Test {
        let root = tempdir()?;
        let store = Store::open_in(root.path(), &Vault::default())?;
        let key = SecretString::from("");
        let other = store.remember(draft("untouched"), &key)?;
        let (batch, ids) = offer(&store, vec![(Action::Add, vec![], draft("another"))])?;
        store.review_candidate(ids[0], Decision::Confirm, &key)?;
        let before = store.entries()?;
        store.db.execute(
            "UPDATE consolidation_undo SET state=json_set(state,'$.made[0]',?1) WHERE batch=?2",
            [other, batch],
        )?;
        assert!(matches!(
            store.undo_batch(batch),
            Err(StoreError::InvalidMemory)
        ));
        assert_eq!(store.entries()?, before);
        Ok(())
    }

    #[test]
    fn deleting_either_parent_or_the_merge_previews_the_whole_family_even_after_undo() -> Test {
        let root = tempdir()?;
        let store = Store::open_in(root.path(), &Vault::default())?;
        let key = SecretString::from("");
        let a = store.remember(draft("one"), &key)?;
        let b = store.remember(draft("two"), &key)?;
        let (batch, ids) = offer(&store, vec![(Action::Merge, vec![a, b], draft("merged"))])?;
        let merged = store
            .review_candidate(ids[0], Decision::Confirm, &key)?
            .ok_or("merge")?;
        let family = [a, b, merged];
        for id in family {
            assert_eq!(store.deletion(id)?.entries, family);
        }
        store.undo_batch(batch)?;
        for id in family {
            assert_eq!(store.deletion(id)?.entries, family);
        }
        Ok(())
    }
}
