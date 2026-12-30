use super::{
    Audience, Draft, Entry, Recall, Result, Store, StoreError, details::USABLE, entry, search,
};
use rusqlite::params;
use std::collections::{HashMap, HashSet};

#[cfg(test)]
mod scale;

/// Topics and full entries have independent budgets. Keep the source ID
/// with each title until the controller knows which ones it will include.
pub struct InitialMemory {
    pub entries: Vec<Entry>,
    pub topics: Vec<(i64, String)>,
}

struct Candidate {
    id: i64,
    topic: String,
    priority: u8,
    relevance: f64,
    usage: f64,
}

impl Store {
    pub fn offer_memory_tools(&self, audience: Audience) -> Result<bool> {
        Ok(self.eligible(audience)? && self.db.query_row(
            "SELECT tools OR EXISTS (SELECT 1 FROM memory WHERE (?1 OR sharing='allowed')) FROM memory_settings",
            [audience==Audience::Local],|r|r.get(0))?)
    }

    pub fn accessed_memory(&self, session: &str) -> Result<bool> {
        Ok(self.db.prepare_cached("SELECT 1 FROM memory_use WHERE session=?1 UNION ALL SELECT 1 FROM memory_directory WHERE session=?1")?.exists([session])?)
    }

    /// Revalidate the whole session, including tool results and topic names,
    /// because a response or a later summary can quote an earlier entry. A
    /// corrected entry stays allowed. Its text was sent with permission, and
    /// `current_versions` tells the session what applies now.
    pub fn history_allowed(&self, session: &str, audience: Audience) -> Result<bool> {
        if self.is_holdout_session(session)? {
            return Ok(false);
        }
        if !self.accessed_memory(session)? {
            return Ok(true);
        }
        let denied="SELECT 1 FROM memory WHERE id IN (
            SELECT entry FROM memory_use WHERE session=?1 UNION SELECT entry FROM memory_directory WHERE session=?1
            ) AND ?2 AND sharing<>'allowed'";
        Ok(self.eligible(audience)?
            && !self
                .db
                .prepare_cached(denied)?
                .exists(params![session, audience == Audience::Cloud])?)
    }

    /// Each entry that a session has loaded, with the version that applies now.
    /// There is none if the user has not chosen one, it cannot be shared, or
    /// it is no longer a current fact.
    pub fn current_versions(
        &self,
        session: &str,
        audience: Audience,
    ) -> Result<Vec<(i64, Option<Entry>)>> {
        let loaded = self
            .db
            .prepare_cached(
                "SELECT entry FROM memory_use WHERE session=?1 GROUP BY entry ORDER BY max(run) DESC,entry",
            )?
            .query_map([session], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<i64>>>()?;
        let mut next = self
            .db
            .prepare_cached("SELECT replaced_by FROM memory WHERE id=?1")?;
        let mut found = vec![];
        for id in loaded {
            let mut last = id;
            while let Some(newer) = next.query_row([last], |r| r.get(0))? {
                last = newer;
            }
            found.push((id, self.usable_memory(last, audience)?));
        }
        Ok(found)
    }

    pub fn record_directory(
        &self,
        session: &str,
        audience: Audience,
        topics: &[(i64, String)],
    ) -> Result<()> {
        if topics.is_empty() {
            return Ok(());
        }
        if !self.eligible(audience)? {
            return Err(StoreError::InvalidMemory);
        }
        let tx = self.db.unchecked_transaction()?;
        let valid = format!(
            "SELECT 1 FROM memory WHERE id=?1 AND topic=?2 AND {USABLE}
                AND place IS NULL AND (?3 OR sharing='allowed')"
        );
        for (id, topic) in topics {
            if !tx.prepare_cached(&valid)?.exists(params![
                id,
                topic,
                audience == Audience::Local
            ])? {
                return Err(StoreError::InvalidMemory);
            }
            tx.execute(
                "INSERT OR IGNORE INTO memory_directory(session,entry) VALUES (?1,?2)",
                params![session, id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    fn eligible(&self, audience: Audience) -> Result<bool> {
        Ok(self.recall_enabled()? && (audience == Audience::Local || self.sharing_enabled()?))
    }

    pub fn topics(&self, audience: Audience) -> Result<Vec<String>> {
        if !self.eligible(audience)? {
            return Ok(Vec::new());
        }
        Ok(self
            .db
            .prepare(&format!(
                "SELECT topic FROM memory WHERE {USABLE} AND (?1 OR sharing='allowed')
            GROUP BY topic ORDER BY max(pinned) DESC,max(id) DESC LIMIT 60"
            ))?
            .query_map([audience == Audience::Local], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// An active entry with its state, which can be out of date.
    pub fn read_memory(&self, id: i64, audience: Audience) -> Result<Option<Entry>> {
        self.shared_memory(id, audience, "status='active'")
    }

    /// An entry that applies now.
    pub fn usable_memory(&self, id: i64, audience: Audience) -> Result<Option<Entry>> {
        self.shared_memory(id, audience, USABLE)
    }

    fn shared_memory(&self, id: i64, audience: Audience, scope: &str) -> Result<Option<Entry>> {
        let sql =
            format!("SELECT 1 FROM memory WHERE id=?1 AND {scope} AND (?2 OR sharing='allowed')");
        if !self.eligible(audience)?
            || !self
                .db
                .prepare_cached(&sql)?
                .exists(params![id, audience == Audience::Local])?
        {
            return Ok(None);
        }
        entry(&self.db, id).map(Some)
    }

    /// Only a search returns entries that expired, need checking or wait for
    /// a date. A to-do for a path waits for that path.
    pub fn recall(
        &self,
        query: &str,
        audience: Audience,
        mode: Recall,
        seen: &[i64],
    ) -> Result<Vec<Entry>> {
        let limit = match mode {
            Recall::Start => 20,
            Recall::Match => 3,
            Recall::Search => 10,
        };
        self.ranked(query, audience, mode, seen)?
            .iter()
            .take(limit)
            .map(|r| entry(&self.db, r.id))
            .collect()
    }

    pub fn initial_memory(
        &self,
        query: &str,
        audience: Audience,
        seen: &[i64],
    ) -> Result<InitialMemory> {
        let ranked = self.ranked(query, audience, Recall::Start, seen)?;
        let entries = ranked
            .iter()
            .take(20)
            .map(|r| entry(&self.db, r.id))
            .collect::<Result<_>>()?;
        let mut names = HashSet::new();
        let topics = ranked
            .into_iter()
            .filter(|r| names.insert(r.topic.clone()))
            .take(60)
            .map(|r| (r.id, r.topic))
            .collect();
        Ok(InitialMemory { entries, topics })
    }

    fn ranked(
        &self,
        query: &str,
        audience: Audience,
        mode: Recall,
        seen: &[i64],
    ) -> Result<Vec<Candidate>> {
        if !self.eligible(audience)? {
            return Ok(vec![]);
        }
        let local = audience == Audience::Local;
        let mut scores = HashMap::new();
        let text = match mode {
            Recall::Match => {
                scores = self.cue_matches(query, local)?;
                None
            }
            Recall::Start => search::task_query(query),
            Recall::Search => search::query(query, " OR "),
        };
        if let Some(q) = text {
            let mut statement = self.db.prepare(
                "SELECT m.id,-rank FROM memory_search JOIN memory m ON memory_search.rowid=m.id
                WHERE memory_search MATCH ?1 AND m.status='active' AND (?2 OR m.sharing='allowed')",
            )?;
            let mut rows = statement.query(params![q, local])?;
            while let Some(row) = rows.next()? {
                scores.insert(row.get::<_, i64>(0)?, row.get::<_, f64>(1)?);
            }
        }
        self.rank_scores(local, mode, seen, &scores)
    }

    fn rank_scores(
        &self,
        local: bool,
        mode: Recall,
        seen: &[i64],
        scores: &HashMap<i64, f64>,
    ) -> Result<Vec<Candidate>> {
        let scope = match mode {
            Recall::Start => format!("{USABLE} AND place IS NULL"),
            Recall::Match => USABLE.into(),
            Recall::Search => "status='active'".into(),
        };
        if mode != Recall::Start && scores.is_empty() {
            return Ok(vec![]);
        }
        let mut ranked = vec![];
        let seen = seen.iter().copied().collect::<HashSet<_>>();
        let usage = format!("SELECT m.id,m.pinned,3600.0/max(3600,unixepoch()-m.created)
            +coalesce((SELECT sum(3600.0/max(3600,unixepoch()-cited)) FROM memory_use WHERE entry=m.id AND cited IS NOT NULL),0.0),
            m.topic, m.due IS NOT NULL, m.scope
            FROM memory m WHERE {scope} AND (?1 OR sharing='allowed')");
        let mut statement = self.db.prepare(&usage)?;
        let mut rows = statement.query([local])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let priority = if mode != Recall::Start {
                0
            } else if row.get::<_, bool>(1)? {
                2
            } else {
                u8::from(
                    row.get::<_, bool>(4)?
                        || super::attribution::project_scope(&row.get::<_, String>(5)?),
                )
            };
            if seen.contains(&id) || (priority == 0 && !scores.contains_key(&id)) {
                continue;
            }
            ranked.push(Candidate {
                id,
                priority,
                topic: row.get(3)?,
                relevance: scores.get(&id).copied().unwrap_or_default(),
                usage: row.get::<_, f64>(2)?.ln_1p(),
            });
        }
        // Recency and citations can rank eligible entries but cannot admit one.
        let text_max = ranked
            .iter()
            .map(|e| e.relevance)
            .fold(f64::EPSILON, f64::max);
        let use_max = ranked.iter().map(|e| e.usage).fold(f64::EPSILON, f64::max);
        let score = |r: &Candidate| r.relevance / text_max + r.usage / use_max;
        ranked.sort_unstable_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then_with(|| score(b).total_cmp(&score(a)))
                .then(b.id.cmp(&a.id))
        });
        Ok(ranked)
    }

    /// Entries with a cue that appears in this path, name, command or output.
    /// A longer cue is more specific and scores higher.
    fn cue_matches(&self, text: &str, local: bool) -> Result<HashMap<i64, f64>> {
        let text = search::phrase(text);
        // Stream the columns used by Draft::plain and the path trigger.
        // Leave evidence, proof and version history for the final three
        // entries. A fresh statement sees current grants and corrections.
        let mut statement = self.db.prepare_cached(&format!(
            "SELECT id,topic,text,scope,cues,CASE WHEN due IS NULL THEN place END
             FROM memory WHERE {USABLE} AND (?1 OR sharing='allowed')"
        ))?;
        let mut rows = statement.query([local])?;
        let mut found = HashMap::new();
        while let Some(row) = rows.next()? {
            let id = row.get(0)?;
            let draft = Draft {
                topic: row.get(1)?,
                text: row.get(2)?,
                scope: row.get(3)?,
                cues: serde_json::from_str(&row.get::<_, String>(4)?)
                    .map_err(|_| rusqlite::Error::InvalidQuery)?,
            };
            let place: Option<String> = row.get(5)?;
            let mut cues: Vec<&str> = if draft.plain() {
                search::code_names(&draft.text)
            } else {
                draft.cues.iter().map(String::as_str).collect()
            };
            if let Some(path) = &place {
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

    /// A task description can quote anything in the parent context, including
    /// directory titles. Erasing such a source must also erase the child log.
    pub fn inherit_memory(&self, parent: &str, child: &str) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO memory_use(session,run,entry)
             SELECT ?2,1,u.entry FROM memory_use u LEFT JOIN memory_selection s USING(session,run,entry)
             WHERE u.session=?1 AND (s.entry IS NULL OR s.delivered)",
            params![parent, child],
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO memory_directory(session,entry)
             SELECT ?2,entry FROM memory_directory WHERE session=?1
             UNION SELECT ?2,u.entry FROM memory_use u JOIN memory_selection s USING(session,run,entry)
             WHERE u.session=?1 AND NOT s.delivered",
            params![parent, child],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Record that a session received these entries.
    pub fn record_load(&self, session: &str, run: u64, ids: &[i64]) -> Result<()> {
        let run = i64::try_from(run).map_err(|_| StoreError::InvalidMemory)?;
        let tx = self.db.unchecked_transaction()?;
        for id in ids {
            tx.execute(
                "INSERT INTO memory_use(session,run,entry) VALUES(?1,?2,?3)
                ON CONFLICT(session,run,entry) DO NOTHING",
                params![session, run, id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Record that the agent referred to these entries. Repeating one within a
    /// run does not count again.
    pub fn record_citation(&self, session: &str, run: u64, ids: &[i64]) -> Result<()> {
        let run = i64::try_from(run).map_err(|_| StoreError::InvalidMemory)?;
        let tx = self.db.unchecked_transaction()?;
        for id in ids {
            tx.execute(
                "INSERT INTO memory_use(session,run,entry,cited)
                 SELECT ?1,?2,?3,unixepoch() WHERE NOT EXISTS(
                   SELECT 1 FROM memory_selection WHERE session=?1 AND run=?2 AND entry=?3 AND NOT delivered
                 )
                 ON CONFLICT(session,run,entry) DO UPDATE SET cited=excluded.cited WHERE cited IS NULL",
                params![session, run, id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Run, entry and whether the agent referred to it.
    pub fn loaded_memory(&self, session: &str) -> Result<Vec<(i64, i64, bool)>> {
        Ok(self
            .db
            .prepare(
                "SELECT u.run,u.entry,u.cited IS NOT NULL FROM memory_use u
                LEFT JOIN memory_selection s USING(session,run,entry)
                WHERE u.session=?1 AND (s.entry IS NULL OR s.delivered) ORDER BY u.run,u.entry",
            )?
            .query_map([session], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }
}
