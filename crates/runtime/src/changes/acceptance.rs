//! A check uses two disposable views of one pinned revision. Nothing from a
//! check is published. Preserve the ordinary command and approval boundaries.
use super::*;
use crate::agents::judge::TestChanges;
use ievolve_core::Check;

type Text = Vec<(String, String)>;

pub(crate) struct Baseline {
    snapshot: Snapshot,
    files: Text,
}

pub(crate) struct Attempt {
    pub baseline: Snapshot,
    pub candidate: Snapshot,
    pub inputs_sha256: String,
    pub judges: Option<Box<ievolve_core::JudgingFiles>>,
    files: Text,
    original: Option<Text>,
}

pub(super) struct View<'a> {
    attempt: &'a Attempt,
    original: bool,
}

impl View<'_> {
    pub(super) fn label(&self) -> &'static str {
        if self.original {
            "\nAcceptance with original tests"
        } else if self.attempt.dual() {
            "\nAcceptance with proposed tests"
        } else {
            ""
        }
    }

    pub(super) fn select(self, mut current: Text, snapshot: Snapshot) -> Result<Text> {
        current.sort_unstable();
        if snapshot != self.attempt.candidate || current != self.attempt.files {
            return Err(error("workspace_changed"));
        }
        if self.original {
            self.attempt
                .original
                .clone()
                .ok_or_else(|| error("not_verified"))
        } else {
            Ok(current)
        }
    }
}

impl Attempt {
    pub fn dual(&self) -> bool {
        self.original.is_some()
    }
}

fn digest_text(digest: &mut Sha256, files: &Text) {
    digest.update((files.len() as u64).to_be_bytes());
    for (path, body) in files {
        for field in [path, body] {
            digest.update((field.len() as u64).to_be_bytes());
            digest.update(field.as_bytes());
        }
    }
}

pub(crate) fn tree(files: &Text) -> String {
    let mut digest = Sha256::new();
    digest_text(&mut digest, files);
    hex::encode(digest.finalize())
}

pub(crate) fn identity(
    original: &Text,
    proposed: &Text,
    checks: &[Check],
    tools: &(impl serde::Serialize + ?Sized),
) -> Result<String> {
    let mut digest = Sha256::new();
    digest.update(b"ievolve/acceptance/v1\0");
    digest.update(serde_json::to_vec(&(checks, tools)).map_err(|_| error("invalid_check"))?);
    digest_text(&mut digest, original);
    digest_text(&mut digest, proposed);
    Ok(hex::encode(digest.finalize()))
}

impl Changes {
    pub(super) fn validate_tools(&self) -> Result<()> {
        if let Some(store) = &self.egress
            && crate::SandboxToolGrant::load(store, &self.project)
                .map_err(|_| error("sandbox_tools_unavailable"))?
                .record
                != self.gate.commands.tools.record
        {
            return Err(error("sandbox_tools_changed"));
        }
        Ok(())
    }

    /// Capture the permitted working tree before the first agent action. For
    /// an interrupted proposal, restore only its still permitted paths from
    /// the checkpoint that preceded publication, never the user's Git HEAD.
    pub(crate) fn baseline(&self) -> Result<Baseline> {
        let commands = &self.gate.commands;
        let key = commands
            .log
            .vault
            .redaction_key()
            .map_err(|_| error("credential_unavailable"))?;
        let snapshot = self.version()?;
        let mut files = stage(&commands.root, &commands.policy, &key)?;
        files.sort_unstable();
        let workspace = self.files.lock().map_err(unavailable)?.workspace()?;
        let session = self.session()?;
        if session
            .latest_snapshot()
            .is_some_and(|s| s != snapshot.to_string())
        {
            return Err(error("workspace_changed"));
        }
        for path in session.unverified_proposal_paths() {
            let prior = session
                .proposal_checkpoint(&path)
                .ok_or_else(|| error("not_verified"))?;
            let index = files
                .binary_search_by(|(name, _)| name.cmp(&path))
                .map_err(|_| error("not_verified"))?;
            match workspace
                .read(prior.parse().map_err(unavailable)?, Path::new(&path))
                .map_err(unavailable)?
            {
                None => {
                    files.remove(index);
                }
                Some(body) => {
                    if ievolve_tools::sensitive_snapshot_file(Path::new(&path), &body) {
                        return Err(error("not_verified"));
                    }
                    let text = String::from_utf8(body).map_err(unavailable)?;
                    files[index].1 = redact(&text, &key);
                }
            }
        }
        drop(session);
        if self.version()? != snapshot {
            return Err(error("workspace_changed"));
        }
        Ok(Baseline { snapshot, files })
    }

    pub(crate) fn attempt(&self, baseline: &Baseline, checks: &[Check]) -> Result<Attempt> {
        let commands = &self.gate.commands;
        self.validate_tools()?;
        let candidate = self.version()?;
        let key = commands
            .log
            .vault
            .redaction_key()
            .map_err(|_| error("credential_unavailable"))?;
        let mut files = stage(&commands.root, &commands.policy, &key)?;
        files.sort_unstable();
        // The agent cannot delete files. A new exclusion must not silently
        // remove an old check, or cause an excluded file to be staged again.
        if baseline
            .files
            .iter()
            .any(|(path, _)| files.binary_search_by(|(name, _)| name.cmp(path)).is_err())
            || self.version()? != candidate
        {
            return Err(error("workspace_changed"));
        }
        let tests = TestChanges::find(&baseline.files, &files, checks);
        let original = tests.original_view(&baseline.files, &files);
        let inputs_sha256 = identity(&baseline.files, &files, checks, &commands.tools)?;
        Ok(Attempt {
            baseline: baseline.snapshot,
            candidate,
            inputs_sha256,
            judges: tests.evidence(),
            files,
            original,
        })
    }

    pub(crate) fn check_view(
        &self,
        call: &ToolCall,
        command: &str,
        attempt: &Attempt,
        original: bool,
    ) -> Result<ToolOutput> {
        self.command_in(call, command, false, Some(View { attempt, original }))
    }

    pub(crate) fn check_revision(&self, snapshot: Snapshot) -> Result<()> {
        self.validate_tools()?;
        if self.version()? != snapshot {
            return Err(error("workspace_changed"));
        }
        Ok(())
    }
}
