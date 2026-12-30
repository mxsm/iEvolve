//! Derive one sibling pattern from verified paths and one explicit verifier receipt.
use super::*;
use ievolve_core::Check;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Scope {
    pub(super) pattern: String,
    command: String,
}

// Never copy a glob, shell expression or guidance from the review. A single
// literal path determines both the directory and the exact source suffix.
pub(crate) fn pattern(path: &str) -> Result<String, String> {
    if !literal(path)
        || !crate::pack::inputs::allowed(path)
        || !crate::pack::exercise::permitted(path)
    {
        return Err(INVALID.into());
    }
    let (dir, name) = path.rsplit_once('/').ok_or(INVALID)?;
    let (_, suffix) = name.rsplit_once('.').ok_or(INVALID)?;
    Ok(format!("{dir}/*.{suffix}"))
}

fn portable(command: &str) -> bool {
    safe(command)
        && command.len() <= 512
        && command.trim() == command
        && command
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b" -_./".contains(&c))
        && command.split_ascii_whitespace().all(|arg| {
            !arg.starts_with('/')
                && !arg.contains("..")
                && !arg.contains("//")
                && crate::pack::exercise::permitted(arg)
                && !ievolve_tools::sensitive_snapshot_file(Path::new(arg), arg.as_bytes())
        })
}

impl Scope {
    pub(super) fn key(&self) -> String {
        // Keep rejection and evaluation limits stable across wording changes.
        let mut hash = Sha256::new();
        hash.update(
            b"before_first_write\0require_evidence\0prior_example\0before_finish\0run_check\0",
        );
        hash.update(self.pattern.to_ascii_lowercase());
        hex::encode(hash.finalize())
    }

    pub(super) fn source(
        &self,
        review: i64,
        path: &str,
        revision: u32,
        version: u32,
    ) -> Result<Source, String> {
        if self.pattern != pattern(path)? || !portable(&self.command) {
            return Err(INVALID.into());
        }
        let id = pack_id(&self.key());
        let prompt = match revision {
            1 => {
                "Before editing, cite a saved input or regression example for existing behavior and identify what must remain compatible."
            }
            2 => {
                "Read one existing sample or regression test first. Cite the exact input and the behavior that the change must preserve."
            }
            _ => {
                "Before the first write, locate an older input in the project or its tests. Cite a literal excerpt and describe its existing behavior. If no example exists, report it as unavailable."
            }
        };
        let pattern = &self.pattern;
        let command = &self.command;
        Ok(Source {
            skill: format!(
                "---\nname: {id}\ndescription: Preserve existing behavior across related files.\n---\nReview #{review} identified a missed case. Look for existing inputs and preserve compatibility with them.\n"
            ),
            policy: format!(
                r#"schema = 1
id = "{id}"
version = {version}
title = "Check compatibility of related files"

[match]
paths = ["{pattern}"]

[[action]]
at = "before_first_write"
do = "require_evidence"
key = "prior_example"
prompt = "{prompt}"

[[action]]
at = "before_finish"
do = "run_check"
check = "regression"
on_missing = "report_unknown"

[budget]
extra_tokens = 4000
extra_seconds = 60
"#
            ),
            checks: format!("[checks]\nregression = \"{command}\"\n"),
            cases: vec![
                format!(
                    "paths = [\"{path}\"]\napplies = true\nreason = \"This reviewed file belongs to the affected directory and source type.\"\n"
                ),
                format!(
                    "paths = [\"other/{path}\"]\napplies = false\nreason = \"The same filename under another directory is outside the reviewed scope.\"\n"
                ),
            ],
        })
    }
}

pub(crate) fn for_check(
    review: &Review,
    check: &Check,
    revision: u32,
    version: u32,
    saved: Option<Source>,
) -> Result<Proposal, String> {
    // An untagged checks.toml can only preserve a POSIX command.
    if !check.shell.is_posix() {
        return Err(INVALID.into());
    }
    let paths = verified_paths(review)?;
    let path = paths.first().ok_or(INVALID)?;
    let scope = Scope {
        pattern: pattern(path)?,
        command: check.command.clone(),
    };
    for cited in &paths {
        if pattern(cited)? != scope.pattern {
            return Err(INVALID.into());
        }
    }
    let source = match saved {
        Some(saved) => saved,
        None => scope.source(review.id, path, revision, version)?,
    };
    let proposal = Proposal {
        review: review.id,
        key: scope.key(),
        path: (*path).into(),
        source,
        revision,
        version,
        related: Some(scope),
    };
    proposal.validate()?;
    Ok(proposal)
}
