//! Replay exclusions apply even if this build cannot import evaluation tasks.
use crate::{Store, StoreError, blob::digest};

/// Fingerprint a full, canonical commit ID for admission and replay.
pub fn commit_key(id: &str) -> String {
    digest(format!("commit/v1/{id}").as_bytes())
}

impl Store {
    pub fn is_holdout_session(&self, session: &str) -> Result<bool, StoreError> {
        Ok(self
            .db
            .prepare_cached("SELECT 1 FROM session WHERE id=?1 AND evaluation_split='holdout'")?
            .exists([session])?)
    }

    pub fn is_holdout_commit(&self, id: &str) -> Result<bool, StoreError> {
        self.holdout_digest(&commit_key(id))
    }

    pub(crate) fn holdout_digest(&self, fingerprint: &str) -> Result<bool, StoreError> {
        Ok(self
            .db
            .prepare_cached("SELECT 1 FROM evaluation_split WHERE digest=?1 AND split='holdout'")?
            .exists([fingerprint])?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{blob::digest, memory::Audience, tests::Vault};

    #[test]
    fn holdout_edits_never_reuse_a_snapshot_through_an_earlier_writer() -> Result<(), StoreError> {
        let root = tempfile::tempdir()?;
        let store = Store::open_in(root.path(), &Vault::default())?;
        store.set_collection(true)?;
        let first = store.create_session()?;
        let held = store.create_session()?;
        store.save_agent_files(
            &first,
            1,
            1,
            &"1".repeat(40),
            &["shared.rs".into(), "public.rs".into()],
        )?;
        store.save_agent_files(
            &held,
            1,
            2,
            &"2".repeat(40),
            &["shared.rs".into(), "secret.rs".into()],
        )?;
        store.db.execute(
            "UPDATE session SET evaluation_split='holdout' WHERE id=?1",
            [&held],
        )?;
        let watched = store.agent_files()?;
        assert_eq!(watched.len(), 1);
        assert_eq!(watched[0].path, "public.rs");
        // A sequence number orders events within one session only. When two
        // writes land in the same second, the earlier session can rank higher.
        store.db.execute("UPDATE agent_file SET changed=1", [])?;
        store.db.execute(
            "UPDATE agent_file SET sequence=100 WHERE session=?1",
            [&first],
        )?;
        assert_eq!(store.agent_files()?.len(), 1);
        assert_eq!(
            store.collect(&held, 2, crate::evidence::Kind::Edit, "later", &"".into())?,
            None
        );
        store.save_agent_files(&first, 2, 3, &"3".repeat(40), &["shared.rs".into()])?;
        assert_eq!(store.agent_files()?.len(), 2);
        Ok(())
    }

    #[test]
    fn holdout_history_is_excluded_even_in_builds_without_learning() -> Result<(), StoreError> {
        let root = tempfile::tempdir()?;
        let vault = Vault::default();
        let store = Store::open_in(root.path(), &vault)?;
        let session = store.create_session()?;
        let other = store.create_session()?;
        let commit = "1".repeat(40);
        store.db.execute(
            "INSERT INTO evaluation_split VALUES(?1,'holdout')",
            [digest(format!("commit/v1/{commit}").as_bytes())],
        )?;
        assert!(store.is_holdout_commit(&commit)?);
        assert!(!store.is_holdout_commit(&"2".repeat(40))?);
        store.db.execute(
            "UPDATE session SET evaluation_split='holdout' WHERE id=?1",
            [&session],
        )?;
        drop(store);

        let store = Store::open_in(root.path(), &vault)?;
        assert!(store.is_holdout_session(&session)?);
        assert!(!store.is_holdout_session(&other)?);
        for audience in [Audience::Local, Audience::Cloud] {
            assert!(!store.history_allowed(&session, audience)?);
            assert!(store.history_allowed(&other, audience)?);
        }
        Ok(())
    }
}
