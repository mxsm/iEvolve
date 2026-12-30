//! Controller-only summary of authenticated comparison receipts.
use super::*;
pub use ievolve_evolve::verdict::{Behavior, Benefit, Category, Decision};

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::approval_fixture;

#[derive(Serialize)]
pub struct Report {
    pub pairs: Pairing,
    pub id: i64,
    pub pack: String,
    pub version: u32,
    pub content_sha: String,
    pub model: String,
    pub effort: String,
    pub executor: String,
    pub created_at: i64,
    pub date: String,
    pub arms: Vec<Arm>,
    pub budget: u64,
    pub remaining: u64,
    pub receipts: Vec<Receipt>,
    pub decision: Decision,
}

const NO_REPORT: &str = "No authenticated comparison is available for this pack and project.";

impl CloudAccess {
    /// Only the user-facing controller can request per-task results.
    pub fn evaluation_report(
        &self,
        project: &Path,
        pack: &str,
        id: Option<i64>,
    ) -> Result<Report, String> {
        let root = self
            .consent
            .state_root(project, false)
            .map_err(|_| NO_REPORT)?;
        let (version, saved) = ievolve_store::eval::comparison(&root, &*self.credentials, pack, id)
            .map_err(|_| NO_REPORT)?;
        Report::from_saved(&version, &saved)
    }
}

impl Report {
    pub(crate) fn from_saved(version: &Version, saved: &Saved) -> Result<Self, String> {
        let batch = Batch::decode(saved, version)?;
        let date = time::OffsetDateTime::from_unix_timestamp(saved.created_at)
            .map_err(|_| NO_REPORT)?
            .date()
            .to_string();
        Ok(Report {
            pairs: Pairing::for_schedule(&batch.schedule),
            id: saved.id,
            pack: batch.pack,
            version: batch.version,
            content_sha: batch.content_sha,
            model: batch.model,
            effort: batch.effort,
            executor: batch.executor,
            created_at: saved.created_at,
            date,
            arms: batch.schedule.arms().to_vec(),
            budget: batch.schedule.budget(),
            remaining: batch.schedule.remaining(),
            receipts: batch.schedule.receipts(),
            decision: ievolve_evolve::verdict::decide(&batch.schedule),
        })
    }
}

impl CloudAccess {
    /// Revision may see one closed category from the latest comparison.
    /// Never forward a Report, task identity, pair count or receipt to a model.
    pub fn evaluation_revision_hint(
        &self,
        project: &Path,
        pack: &str,
    ) -> Result<Option<Category>, String> {
        Ok(self
            .evaluation_report(project, pack, None)?
            .decision
            .revision_hint())
    }
}
