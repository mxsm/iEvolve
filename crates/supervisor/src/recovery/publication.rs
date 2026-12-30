//! A durable publication contains only expected paths and content digests.
//! The workspace owner performs I/O. Reconciliation never applies a change.
use super::*;
use ievolve_core::Publication;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublicationIntent {
    version: u8,
    id: String,
    pub(super) files: Vec<ProposalFile>,
    pub(super) completed: usize,
    revised: bool,
}

impl PublicationIntent {
    pub fn new(id: &str, changes: &[ProposalChange<'_>], revised: bool) -> Result<Self, RunError> {
        let files = changes
            .iter()
            .map(|&(path, before, after)| ProposalFile {
                #[cfg(windows)]
                path: path.replace('\\', "/"),
                #[cfg(not(windows))]
                path: path.to_owned(),
                digests: Digests {
                    before: before.map(digest),
                    after: digest(after),
                },
            })
            .collect();
        let plan = Self {
            version: 1,
            id: id.into(),
            files,
            completed: 0,
            revised,
        };
        plan.validate(id)?;
        Ok(plan)
    }

    pub fn validate(&self, id: &str) -> Result<(), RunError> {
        if self.version != 1
            || self.id != id
            || id.trim().is_empty()
            || self.completed > self.files.len()
        {
            return Err(failed());
        }
        validate_proposal(&self.files)
    }

    pub fn completed(&self) -> usize {
        self.completed
    }

    /// Only the next replacement in the approved order can be acknowledged.
    pub fn advance(&mut self, index: usize) -> Result<(), RunError> {
        if index != self.completed || index >= self.files.len() {
            return Err(failed());
        }
        self.completed += 1;
        Ok(())
    }

    /// At most one unacknowledged replacement can have reached disk. A
    /// reverted acknowledged file or a later matching edit is a conflict.
    pub fn inspect(
        &self,
        mut read: impl FnMut(&str) -> Result<Option<Vec<u8>>, RunError>,
    ) -> Publication {
        let mut status = Publication {
            revised: self.revised,
            ..Default::default()
        };
        for (index, file) in self.files.iter().enumerate() {
            let state = read(file.path()).map(|data| file.state(data.as_deref()));
            let list = match state {
                Ok(FileState::Applied) if index <= self.completed => &mut status.applied,
                Ok(FileState::Unchanged) if index >= self.completed => &mut status.pending,
                _ => &mut status.conflicts,
            };
            list.push(file.path.clone());
        }
        status.revised &= status.pending.is_empty() && status.conflicts.is_empty();
        status
    }
}

impl History {
    pub(crate) fn batch(&self) -> Option<&PublicationIntent> {
        match &self.pending.as_ref()?.intent {
            Intent::Batch(batch) => Some(batch),
            _ => None,
        }
    }

    pub(crate) fn validate_batch(&self, batch: &PublicationIntent) -> Result<(), RunError> {
        let pending = self.pending.as_ref().ok_or_else(failed)?;
        batch.validate(&pending.call.call_id)?;
        if batch.completed != 0 || batch.revised || pending.baseline.is_none() {
            return Err(failed());
        }
        match &pending.intent {
            Intent::Command if pending.call.name == "shell" => Ok(()),
            Intent::Proposal(files) if *files == batch.files => Ok(()),
            _ => Err(failed()),
        }
    }

    pub(crate) fn start_publication(&mut self, batch: PublicationIntent) -> Result<(), RunError> {
        self.pending.as_mut().ok_or_else(failed)?.intent = Intent::Batch(batch);
        Ok(())
    }

    pub(crate) fn validate_file(&self, id: &str, index: usize) -> Result<(), RunError> {
        let batch = self.batch().ok_or_else(failed)?;
        if batch.id == id && index == batch.completed && index < batch.files.len() {
            Ok(())
        } else {
            Err(failed())
        }
    }

    pub(crate) fn confirm_file(&mut self) -> Result<(), RunError> {
        let Intent::Batch(batch) = &mut self.pending.as_mut().ok_or_else(failed)?.intent else {
            return Err(failed());
        };
        batch.advance(batch.completed)
    }

    pub(crate) fn validate_reconciliation(
        &self,
        id: &str,
        status: &Publication,
        result: &ToolOutput,
    ) -> Result<(), RunError> {
        let batch = self.batch().ok_or_else(failed)?;
        let mut names: std::collections::HashMap<_, _> = batch
            .files
            .iter()
            .enumerate()
            .map(|(index, file)| (file.path(), index))
            .collect();
        if batch.id != id
            || status.revised
            || result.ok != (status.applied.len() == batch.files.len())
            || status.applied.len() > batch.completed + 1
            || !status.applied.iter().all(|name| {
                names
                    .remove(name.as_str())
                    .is_some_and(|i| i <= batch.completed)
            })
            || !status.pending.iter().all(|name| {
                names
                    .remove(name.as_str())
                    .is_some_and(|i| i >= batch.completed)
            })
            || !status
                .conflicts
                .iter()
                .all(|name| names.remove(name.as_str()).is_some())
            || !names.is_empty()
        {
            return Err(failed());
        }
        Ok(())
    }

    pub(crate) fn settle_publication(
        &mut self,
        status: Publication,
        result: ToolOutput,
    ) -> Result<(), RunError> {
        let pending = self.pending.take().ok_or_else(failed)?;
        if !status.conflicts.is_empty()
            || (!status.applied.is_empty() && !status.pending.is_empty())
        {
            self.uncertain.push(pending.call.clone());
        }
        self.unverified_proposals.extend(status.applied);
        self.unreported.push((pending.call, result));
        Ok(())
    }
}

impl Session {
    pub fn begin_publication(&mut self, batch: PublicationIntent) -> Result<(), RunError> {
        self.append(Record::PublicationStarted { batch })
    }

    pub fn file_published(&mut self, id: &str, index: usize) -> Result<(), RunError> {
        self.append(Record::FilePublished {
            id: id.into(),
            index,
        })
    }

    pub fn pending_publication(&self) -> Option<&PublicationIntent> {
        self.history.batch()
    }

    pub fn reconcile_publication(
        &mut self,
        id: &str,
        status: Publication,
        result: ToolOutput,
    ) -> Result<(), RunError> {
        self.append(Record::PublicationReconciled {
            id: id.into(),
            status,
            result,
        })
    }
}
