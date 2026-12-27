use super::{Audience, Entry, Recall, Result, Store, StoreError, entry, search};
use rusqlite::params;
use std::collections::{HashMap, HashSet};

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
    /// There is none if the user has not chosen one or it cannot be shared.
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
            found.push((id, self.read_memory(last, audience)?));
        }
        Ok(found)
    }

    pub fn directory(&self, session: &str, audience: Audience) -> Result<Vec<String>> {
        let topics = self.topics(audience)?;
        let tx = self.db.unchecked_transaction()?;
        let insert="INSERT OR IGNORE INTO memory_directory(session,entry)
            SELECT ?1,max(id) FROM memory WHERE topic=?2 AND status='active' AND (?3 OR sharing='allowed') GROUP BY topic";
        for topic in &topics {
            tx.execute(insert, params![session, topic, audience == Audience::Local])?;
        }
        tx.commit()?;
        Ok(topics)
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
            .prepare(
                "SELECT topic FROM memory WHERE status='active' AND (?1 OR sharing='allowed')
            GROUP BY topic ORDER BY max(pinned) DESC,max(id) DESC LIMIT 60",
            )?
            .query_map([audience == Audience::Local], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn read_memory(&self, id: i64, audience: Audience) -> Result<Option<Entry>> {
        let sql =
            "SELECT 1 FROM memory WHERE id=?1 AND status='active' AND (?2 OR sharing='allowed')";
        if !self.eligible(audience)?
            || !self
                .db
                .prepare_cached(sql)?
                .exists(params![id, audience == Audience::Local])?
        {
            return Ok(None);
        }
        entry(&self.db, id).map(Some)
    }

    pub fn recall(
        &self,
        query: &str,
        audience: Audience,
        mode: Recall,
        seen: &[i64],
    ) -> Result<Vec<Entry>> {
        if !self.eligible(audience)? {
            return Ok(vec![]);
        }
        let local = audience == Audience::Local;
        let mut scores = HashMap::new();
        if let Some(q) = search::query(query, " OR ") {
            let mut statement = self.db.prepare(
                "SELECT m.id,-rank FROM memory_search JOIN memory m ON memory_search.rowid=m.id
                WHERE memory_search MATCH ?1 AND m.status='active' AND (?2 OR m.sharing='allowed')",
            )?;
            let mut rows = statement.query(params![q, local])?;
            while let Some(row) = rows.next()? {
                scores.insert(row.get::<_, i64>(0)?, row.get::<_, f64>(1)?);
            }
        }
        if mode != Recall::Start && scores.is_empty() {
            return Ok(vec![]);
        }
        let mut ranked = vec![];
        let seen = seen.iter().copied().collect::<HashSet<_>>();
        let usage = "SELECT m.id,m.pinned,3600.0/max(3600,unixepoch()-m.created)
            +coalesce((SELECT sum(3600.0/max(3600,unixepoch()-used)) FROM memory_use WHERE entry=m.id),0.0)
            FROM memory m WHERE status='active' AND (?1 OR sharing='allowed')";
        let mut statement = self.db.prepare(usage)?;
        let mut rows = statement.query([local])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            if seen.contains(&id) || (mode != Recall::Start && !scores.contains_key(&id)) {
                continue;
            }
            let pinned = row.get::<_, bool>(1)? && mode == Recall::Start;
            let usage = row.get::<_, f64>(2)?.ln_1p();
            ranked.push((
                id,
                pinned,
                scores.get(&id).copied().unwrap_or_default(),
                usage,
            ));
        }
        // Give the best text match and the most recent use equal weight.
        let text_max = ranked.iter().map(|e| e.2).fold(f64::EPSILON, f64::max);
        let use_max = ranked.iter().map(|e| e.3).fold(f64::EPSILON, f64::max);
        let score = |r: &(i64, bool, f64, f64)| r.2 / text_max + r.3 / use_max;
        ranked.sort_unstable_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| score(b).total_cmp(&score(a)))
                .then(b.0.cmp(&a.0))
        });
        let limit = match mode {
            Recall::Start => 20,
            Recall::Match => 3,
            Recall::Search => 10,
        };
        ranked
            .into_iter()
            .take(limit)
            .map(|r| entry(&self.db, r.0))
            .collect()
    }

    pub fn record_use(&self, session: &str, run: u64, ids: &[i64]) -> Result<()> {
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

    pub fn used_memory(&self, session: &str) -> Result<Vec<(i64, i64)>> {
        Ok(self
            .db
            .prepare("SELECT run,entry FROM memory_use WHERE session=?1 ORDER BY run,entry")?
            .query_map([session], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }
}
