use super::*;
use crate::{changes, terminal, verification};
use ievolve_store::redact::redact;
use ievolve_tools::{Change, Project};
use secrecy::SecretString;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    time::{SystemTime, UNIX_EPOCH},
};

fn refused() -> io::Error {
    io::Error::other("Unsafe, unsupported or stale proposal. Review the project again.")
}

pub(super) fn clean(text: &str) -> String {
    redact(text, &SecretString::from(""))
}
pub(super) fn snapshot(project: &Path) -> io::Result<Files> {
    let root = Project::open(project).map_err(io::Error::other)?;
    let policy = terminal::policy(project).map_err(io::Error::other)?;
    let mut files =
        terminal::stage(&root, &policy, &SecretString::from("")).map_err(io::Error::other)?;
    files.sort();
    Ok(files)
}

pub(super) fn overlay(
    original: &[(String, String)],
    changes: &[(String, String)],
) -> io::Result<Files> {
    let mut files: BTreeMap<_, _> = original.iter().cloned().collect();
    for (path, after) in changes {
        if path.eq_ignore_ascii_case(verification::CONFIG)
            || clean(path) != *path
            || clean(after) != *after
            || Change::validate_write(path, after).is_err()
            || files.get(path).is_some_and(|s| s.contains("[REDACTED]"))
        {
            return Err(refused());
        }
        files.insert(path.clone(), after.clone());
    }
    Ok(files.into_iter().collect())
}

pub(super) fn checks(project: &Path, extra: &[Check]) -> io::Result<Vec<Check>> {
    let invalid = || io::Error::other("Invalid project checks");
    let root = Project::open(project).map_err(|_| invalid())?;
    let configured: Vec<Check> = match root.current(verification::CONFIG).map_err(|_| invalid())? {
        None => vec![],
        Some(bytes) if bytes.len() <= 128 * 1024 => {
            serde_json::from_slice(&bytes).map_err(|_| invalid())?
        }
        _ => return Err(invalid()),
    };
    let checks = ievolve_supervisor::fresh_checks(&configured, extra).map_err(|_| invalid())?;
    if checks
        .iter()
        .any(|c| clean(&c.command) != c.command || clean(&c.requirement) != c.requirement)
    {
        return Err(invalid());
    }
    Ok(checks)
}

fn run_check(
    files: &Files,
    check: &Check,
    tools: &[String],
    deadline: Instant,
) -> io::Result<CheckResult> {
    let started_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_millis() as u64;
    let start = Instant::now();
    let (result, _) = ievolve_sandbox::run_cancellable(
        files.clone(),
        &check.command,
        false,
        deadline.saturating_duration_since(start),
        tools,
        || Instant::now() >= deadline,
    )?;
    let verdict =
        verification::check_verdict(result.status.map(i64::from), result.status == Some(0));
    Ok(CheckResult {
        check: check.clone(),
        started_ms,
        duration_ms: start.elapsed().as_millis() as u64,
        verdict,
        output: clean(&result.output),
    })
}

pub(super) struct Checks<'a> {
    pub required: &'a [Check],
    pub tools: &'a [String],
    pub deadline: Instant,
}

impl CloudAccess {
    pub(super) fn verify_agent(
        &self,
        project: &Path,
        original: Files,
        attempt: Attempt,
        usage: Usage,
        checks: Checks<'_>,
    ) -> io::Result<Proposal> {
        let mut results = Vec::new();
        let copy = overlay(&original, &attempt.changes)?;
        if attempt.stop == "end_turn"
            && !attempt.status.unsupported
            && attempt.status.status == Some(0)
        {
            for check in checks.required {
                if self.sandbox_tools(project).map_err(io::Error::other)? != checks.tools {
                    return Err(io::Error::other("Check tool folders changed"));
                }
                let Ok(result) = run_check(&copy, check, checks.tools, checks.deadline) else {
                    break;
                };
                results.push(result);
            }
        }
        let verdict = ievolve_supervisor::verdict(checks.required, &results);
        let id = self.save_agent_receipt(project, &usage, verdict)?;
        Ok(Proposal {
            id,
            project: project.into(),
            original,
            attempt,
            usage,
            results,
            verdict,
        })
    }

    // The session directory is an anonymous mount, already gone at this
    // point. Persist only a receipt. No prompts, filenames or session text.
    pub(super) fn save_agent_receipt(
        &self,
        project: &Path,
        usage: &Usage,
        verdict: Verdict,
    ) -> io::Result<String> {
        let root = self
            .consent
            .state_root(project, true)
            .map_err(io::Error::other)?;
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(io::Error::other)?;
        let id = hex::encode(bytes);
        let mut file = fs::File::create_new(root.join(format!("agent-{id}.json")))?;
        let data = serde_json::json!({"agent":"dsh","requests":usage.requests,"tokens":usage.total_tokens,"verdict":verdict});
        file.write_all(&serde_json::to_vec(&data)?)?;
        file.sync_all()?;
        Ok(id)
    }

    pub fn delete_agent_run(&self, project: &Path, id: &str) -> io::Result<()> {
        if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(refused());
        }
        let root = self
            .consent
            .state_root(project, false)
            .map_err(io::Error::other)?;
        let path = root.join(format!("agent-{id}.json"));
        let meta = fs::symlink_metadata(&path)?;
        if !meta.is_file() || meta.is_symlink() {
            return Err(refused());
        }
        fs::remove_file(path)
    }
}

impl Proposal {
    pub fn verdict(&self) -> Verdict {
        self.verdict
    }
    pub fn attempt(&self) -> &Attempt {
        &self.attempt
    }
    pub fn preview(&self) -> impl Iterator<Item = (&str, Option<&str>, &str)> {
        self.attempt.changes.iter().map(|(path, after)| {
            let before = self
                .original
                .iter()
                .find(|(p, _)| p == path)
                .map(|(_, text)| text.as_str());
            (path.as_str(), before, after.as_str())
        })
    }

    /// Call only on explicit acceptance of this exact, immutable preview.
    pub fn accept(self, access: &CloudAccess) -> io::Result<()> {
        if self.verdict != Verdict::Passed || self.attempt.changes.is_empty() {
            return Err(refused());
        }
        let state = access
            .consent
            .state_root(&self.project, false)
            .map_err(io::Error::other)?;
        let lock = changes::Files::open(&self.project, &state).map_err(io::Error::other)?;
        if snapshot(&self.project)? != self.original {
            return Err(refused());
        }
        let root = Project::open(&self.project).map_err(io::Error::other)?;
        for (path, before, _) in self.preview() {
            let current = root.current(path).map_err(|_| refused())?;
            if current.as_deref() != before.map(str::as_bytes) {
                return Err(refused());
            }
        }
        let workspace = lock.workspace().map_err(io::Error::other)?;
        for (path, before, after) in self.preview() {
            workspace
                .replace(Path::new(path), before.map(str::as_bytes), after.as_bytes())
                .map_err(io::Error::other)?;
        }
        Ok(())
    }
}
