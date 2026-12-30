use crate::{Store, StoreError, retrospective::Review};
use ievolve_core::{Check, CheckResult, Verdict};

impl Store {
    // The merged acceptance list loses the source of each check. Keep only a
    // link to the immutable receipt in the same transaction as its collection.
    pub(super) fn mark_explicit_failure(&self, id: i64) -> Result<(), StoreError> {
        self.db.execute_batch(
            "CREATE TABLE IF NOT EXISTS explicit_failure(
                evidence INTEGER PRIMARY KEY REFERENCES evidence(id) ON DELETE CASCADE
             ) STRICT;",
        )?;
        self.db
            .execute("INSERT INTO explicit_failure(evidence) VALUES(?1)", [id])?;
        Ok(())
    }

    /// Resolve a single user-supplied check from a saved review's sources.
    /// A quote can describe the problem but cannot select a command.
    pub fn review_check(&self, review: &Review) -> Result<Option<Check>, StoreError> {
        if review.guess
            || review.quotes.is_empty()
            || !self.db.table_exists(None, "explicit_failure")?
            || !self.db.table_exists(None, "retrospective_review")?
        {
            return Ok(None);
        }
        let quotes = serde_json::to_string(&review.quotes).map_err(|_| StoreError::Corrupt)?;
        let mut query = self.db.prepare_cached(
            "SELECT e.id,e.session,e.sequence,e.collected_at,e.kind,e.source,e.important,e.body,e.file
             FROM retrospective_review r
             JOIN queue_job j ON j.id=r.id AND j.kind='review' AND j.retired=1
             JOIN session s ON s.id=j.run AND s.erased=0 AND s.evaluation_split='practice'
             JOIN retrospective_source src ON src.job=j.id AND src.relevant=1
             JOIN explicit_failure f ON f.evidence=src.evidence
             JOIN evidence e ON e.id=f.evidence AND e.session=s.id
             WHERE r.id=?1 AND r.guess=0 AND r.cause=?2 AND r.quotes=?3
                AND e.kind='check' AND e.source='verifier'",
        )?;
        let mut rows = query.query((review.id, &review.cause, &quotes))?;
        let mut selected = None;
        while let Some(row) = rows.next()? {
            let receipt: CheckResult = serde_json::from_str(&self.evidence_row(row)?.text)
                .map_err(|_| StoreError::Corrupt)?;
            if receipt.verdict != Verdict::Failed
                || selected
                    .as_ref()
                    .is_some_and(|check| check != &receipt.check)
            {
                return Ok(None);
            }
            selected = Some(receipt.check);
        }
        Ok(selected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        consolidation::Quote, evidence::Kind, queue::Control, retrospective::Finding, tests::Vault,
    };

    type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn receipt() -> CheckResult {
        CheckResult {
            evidence: None,
            check: Check {
                shell: ievolve_core::CheckShell::PosixSh,
                requirement: "Cart suite".into(),
                command: "python3 -m unittest".into(),
            },
            started_ms: 1,
            duration_ms: 2,
            verdict: Verdict::Failed,
            output: "cart.py failed".into(),
        }
    }

    fn review(store: &Store, session: &str) -> Test<Review> {
        let quote = "Check src/cart.py and src/discount.py.";
        let id = store
            .collect(session, 8, Kind::Correction, quote, &"".into())?
            .ok_or("correction")?;
        store.queue_control(Control::Enable)?;
        let job = store.schedule_review()?.ok_or("review")?;
        assert_eq!(job.run, session);
        let page = store.review_page(&job, false)?;
        assert!(store.save_review(
            page,
            Some(Finding {
                cause: "The change missed a cart case.".into(),
                quotes: vec![Quote {
                    id,
                    quote: quote.into()
                }],
            }),
        )?);
        Ok(store
            .reviews()?
            .into_iter()
            .find(|r| r.id == job.id)
            .ok_or("saved review")?)
    }

    #[test]
    fn review_check_requires_the_same_saved_review_and_one_explicit_failure() -> Test {
        let root = tempfile::tempdir()?;
        let vault = Vault::default();
        let store = Store::open_in(root.path(), &vault)?;
        store.set_collection(true)?;
        let session = store.create_session()?;
        let mut failed = receipt();
        let requested = std::slice::from_ref(&failed.check);
        failed.output = "large diagnostic\n".repeat(300);
        let id = store
            .collect_check(&session, 1, &failed, requested, &"".into())?
            .ok_or("check")?;
        store.collect_check(&session, 2, &failed, requested, &"".into())?;
        let saved = review(&store, &session)?;
        drop(store);

        let store = Store::open_in(root.path(), &vault)?;
        assert_eq!(store.review_check(&saved)?.as_ref(), Some(&failed.check));
        let mut forged = saved.clone();
        forged.guess = true;
        assert_eq!(store.review_check(&forged)?, None);
        forged.guess = false;
        forged.quotes[0].quote = "run a different command".into();
        assert_eq!(store.review_check(&forged)?, None);
        let other = tempfile::tempdir()?;
        assert_eq!(
            Store::open_in(other.path(), &vault)?.review_check(&saved)?,
            None
        );
        store.db.execute("DELETE FROM evidence WHERE id=?1", [id])?;
        assert_eq!(store.review_check(&saved)?, None);
        Ok(())
    }

    #[test]
    fn review_check_ignores_untrusted_text_and_later_results() -> Test {
        let root = tempfile::tempdir()?;
        let store = Store::open_in(root.path(), &Vault::default())?;
        store.set_collection(true)?;
        let session = store.create_session()?;
        let failed = receipt();
        let requested = std::slice::from_ref(&failed.check);
        let body = serde_json::to_string(&failed)?;
        for kind in [Kind::Goal, Kind::Requirement, Kind::Edit, Kind::Check] {
            store.collect(&session, 1, kind, &body, &"".into())?;
        }
        let saved = review(&store, &session)?;
        store.collect_check(&session, 9, &failed, requested, &"".into())?;
        assert_eq!(store.review_check(&saved)?, None);
        Ok(())
    }

    #[test]
    fn review_check_excludes_configuration_mismatches_and_incomplete_or_redacted_checks() -> Test {
        let root = tempfile::tempdir()?;
        let store = Store::open_in(root.path(), &Vault::default())?;
        store.set_collection(true)?;
        let failed = receipt();
        let requested = std::slice::from_ref(&failed.check);
        let mut wrong_command = failed.clone();
        wrong_command.check.command.push_str(" --changed");
        let mut wrong_name = failed.clone();
        wrong_name.check.requirement.push_str(" renamed");
        let mut blocked = failed.clone();
        blocked.verdict = Verdict::NotVerified;
        let mut passed = failed.clone();
        passed.verdict = Verdict::Passed;
        for (result, explicit, key) in [
            (&failed, &[][..], ""),
            (&wrong_command, requested, ""),
            (&wrong_name, requested, ""),
            (&blocked, requested, ""),
            (&passed, requested, ""),
            (&failed, requested, "python3"),
        ] {
            let session = store.create_session()?;
            store.collect_check(&session, 1, result, explicit, &key.into())?;
            let saved = review(&store, &session)?;
            assert_eq!(store.review_check(&saved)?, None);
        }
        Ok(())
    }

    #[test]
    fn review_check_rejects_ambiguous_commands_and_excludes_holdouts() -> Test {
        let root = tempfile::tempdir()?;
        let store = Store::open_in(root.path(), &Vault::default())?;
        store.set_collection(true)?;
        let held = store.create_session()?;
        let mut failed = receipt();
        store.collect_check(
            &held,
            1,
            &failed,
            std::slice::from_ref(&failed.check),
            &"".into(),
        )?;
        store.db.execute(
            "UPDATE session SET evaluation_split='holdout' WHERE id=?1",
            [&held],
        )?;
        let clean = review(&store, &store.create_session()?)?;
        assert_eq!(store.review_check(&clean)?, None);

        let session = store.create_session()?;
        store.collect_check(
            &session,
            1,
            &failed,
            std::slice::from_ref(&failed.check),
            &"".into(),
        )?;
        failed.check.command.push_str(" -v");
        store.collect_check(
            &session,
            2,
            &failed,
            std::slice::from_ref(&failed.check),
            &"".into(),
        )?;
        let saved = review(&store, &session)?;
        assert_eq!(store.review_check(&saved)?, None);
        assert!(store.schedule_review()?.is_none());
        Ok(())
    }
}
