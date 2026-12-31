//! Publication is serialized by the parent kernel. The child can only edit its own copy.
use super::*;
use draft::Draft;

impl Changes {
    pub(crate) fn prepare_draft(&self, call: &ToolCall) -> Result<Option<Arc<Draft>>> {
        let commands = &self.gate.commands;
        commands.ensure_running()?;
        if !self.publish || !self.gate.commands_enabled() || Instant::now() >= self.deadline {
            return Ok(None);
        }
        let key = commands.checked_key(call)?;
        let staged = stage(&commands.root, &commands.policy, &key)?;
        Draft::new(staged, key).map(Some)
    }

    pub(crate) fn publish_proposal(
        &self,
        call: &ToolCall,
        changes: Vec<Replacement>,
        conclusion: String,
    ) -> Result<ToolOutput> {
        let commands = &self.gate.commands;
        commands.ensure_running()?;
        let key = commands.checked_key(call)?;
        if !self.publish || !self.gate.commands_enabled() {
            return Ok(failure("Workspace writes are disabled."));
        }
        if changes.is_empty() {
            return Ok(failure("No edits were proposed."));
        }
        let mut claimed = self.delegated.lock().map_err(unavailable)?;
        let mut names = BTreeSet::new();
        for change in &changes {
            let name = comparison_key(&change.path);
            let text = std::str::from_utf8(&change.after).map_err(unavailable)?;
            if Change::validate_write(&change.path, text).is_err()
                || redact(text, &key) != text
                || redact(&change.path, &key) != change.path
            {
                return Ok(failure("Sensitive or invalid proposal refused."));
            }
            if claimed.contains(&name)
                || !names.insert(name)
                || !commands
                    .root
                    .current(&change.path)
                    .is_ok_and(|current| current == change.before)
                || !self.reads.lock().map_err(unavailable)?.matches(
                    &change.path,
                    change.before.as_deref(),
                    false,
                )
            {
                return Ok(failure(&format!(
                    "Proposal conflict at {:?}. Inspect the file before continuing.",
                    change.path
                )));
            }
        }
        // No recovery intent may claim an outside edit made during approval.
        if !self.approve_batch(&changes, &key)? {
            commands.ensure_running()?;
            if commands.control.pause_pending() {
                return Ok(failure(
                    "Paused after the child ran. No proposal files published.",
                ));
            }
            return Ok(failure(
                "Proposal refused or stale. Inspect current files before continuing.",
            ));
        }
        let files = changes
            .iter()
            .map(|c| (c.path.as_str(), c.before.as_deref(), c.after.as_slice()))
            .collect::<Vec<_>>();
        self.snapshot(&[])?;
        self.session()?.proposal_started(call, &files)?;
        let count = self.apply_approved(call, &changes)?;
        let applied = &changes[..count];
        claimed.extend(applied.iter().map(|change| comparison_key(&change.path)));
        if count != changes.len() {
            let message = format!(
                "Proposal stopped after applying {count} of {} files. Inspect the current files before continuing.",
                changes.len()
            );
            let outcome = self.finish(call, failure(&message), applied)?;
            commands.ensure_running()?;
            return Ok(outcome);
        }
        let mut output = format!("Proposal applied. Parent checks pending.\n{conclusion}");
        for change in &changes {
            let details = change.describe();
            if output.len() + details.len() > 8192 {
                output.push_str("\nFurther changes omitted. Read the current files for details.");
                break;
            }
            output.push('\n');
            output.push_str(&details);
        }
        self.finish(
            call,
            ToolOutput {
                ok: true,
                output,
                image: None,
            },
            &changes,
        )
    }
}
