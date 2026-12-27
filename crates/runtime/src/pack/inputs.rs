//! Project-relative facts for matching approved packs.
use crate::changes::slashes;
use ievolve_core::{Effect, RunError, ToolCall};
use ievolve_store::redact::redact;
use ievolve_tools::{Change, Project, sensitive_snapshot_file};
use ievolve_workspace::review::{self, ReviewDiff, Target};
use std::{collections::BTreeMap, path::Path};

/// Sorted and deduplicated so a different observation order cannot change the hash.
pub(crate) type Inputs = BTreeMap<String, Vec<u8>>;

const MAX_TEXT: usize = 1024 * 1024;
const MAX_READS: usize = 64;
const MAX_HINTS: usize = 128;

pub(crate) fn safe(text: &str) -> bool {
    !text.contains('\0')
        && !text.contains("[REDACTED]")
        && !sensitive_snapshot_file(Path::new(""), text.as_bytes())
        && redact(text, &"".into()) == text
}

pub(crate) fn allowed(name: &str) -> bool {
    // Apply the tools' portable component, credential and reserved-name rules
    // even to hints for files that do not exist yet.
    name.len() <= 1024 && Change::validate_write(name, "").is_ok() && safe(name)
}

fn hint(mut word: &str) -> Option<String> {
    // Accept a literal file:line[:column] without accepting drive prefixes
    // or URL schemes as path separators.
    for _ in 0..2 {
        let Some((name, position)) = word.rsplit_once(':') else {
            break;
        };
        if position.is_empty() || !position.bytes().all(|b| b.is_ascii_digit()) {
            break;
        }
        word = name;
    }
    if word.len() > 1026 || word.starts_with(['-', '~', '$']) || word.contains(['=', '@', '`']) {
        return None;
    }
    let word = slashes(word);
    let extension = word
        .rsplit_once('.')
        .is_some_and(|(stem, ext)| !stem.is_empty() && ext.contains(char::is_alphabetic));
    if !word.contains('/')
        && !extension
        && !matches!(
            word.as_str(),
            "README" | "Makefile" | "Dockerfile" | "LICENSE"
        )
    {
        return None;
    }
    let path = word.strip_prefix("./").unwrap_or(&word);
    allowed(path).then(|| path.to_owned())
}

fn hints(mut text: &str) -> Inputs {
    let mut inputs = Inputs::new();
    let separator = |c: char| c.is_whitespace() || ",;，；。、“”".contains(c);
    while !text.is_empty() && inputs.len() < MAX_HINTS {
        text = text.trim_start_matches(separator).trim_start_matches('(');
        let Some(c) = text.chars().next() else { break };
        // Keep whole tokens. Splitting on slashes or colons would turn part
        // of an absolute path or URL into a plausible project-relative name.
        let (word, rest) = if matches!(c, '`' | '"' | '\'') {
            let Some((quoted, rest)) = text[1..].split_once(c) else {
                break;
            };
            (quoted, rest)
        } else {
            let (token, rest) = text.split_once(separator).unwrap_or((text, ""));
            (token.trim_end_matches(['.', ')']), rest)
        };
        text = rest;
        if let Some(path) = hint(word) {
            inputs.entry(path).or_default();
        }
    }
    inputs
}

fn missing(path: &Path) -> bool {
    path.symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

// A project without Git history can still contain nested checkouts. Inspect
// markers only. Project::current performs the pinned open for any file bytes.
fn local(project: &Path, name: &str) -> bool {
    for (end, _) in name.match_indices('/') {
        let dir = project.join(&name[..end]);
        let meta = match dir.symlink_metadata() {
            Ok(meta) if meta.is_dir() => meta,
            Err(e) => return e.kind() == std::io::ErrorKind::NotFound,
            _ => return false,
        };
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return false;
            }
        }
        if meta.is_symlink() || !missing(&dir.join(".git")) {
            return false;
        }
    }
    true
}

/// Apply the same ignore files, gitlink exclusions and nested repository
/// boundaries to explicit names as to Git patches. A failed review never
/// authorizes falling back to a less restrictive reader.
fn working(project: &Path, inputs: &mut Inputs) -> Option<ReviewDiff> {
    if missing(&project.join(".git")) {
        inputs.retain(|name, _| local(project, name));
        return Some(ReviewDiff::default());
    }
    let names = inputs
        .keys()
        .map(|name| (name.clone(), String::new()))
        .collect();
    let permitted = |path: &Path, data: &[u8]| {
        path.to_str().is_some_and(|name| allowed(&slashes(name)))
            && std::str::from_utf8(data).is_ok_and(safe)
    };
    let mut diff = review::read_with_context(project, Target::Working, permitted, names).ok()?;
    *inputs = diff
        .context
        .drain(..)
        .map(|(name, _)| (name, vec![]))
        .collect();
    Some(diff)
}

pub(crate) fn start(project: &Path, goal: &str) -> Result<Inputs, RunError> {
    let _root = Project::open(project)?;
    let mut inputs = hints(goal);
    if let Some(diff) = working(project, &mut inputs) {
        for patch in diff.patches {
            inputs.insert(patch.path, patch.text.into_bytes());
        }
        for path in diff.omitted {
            inputs.entry(path).or_default();
        }
    }
    Ok(inputs)
}

/// A failed command can inform a question without becoming a file that
/// matches a glob. Keep only simple arguments with safe relative spellings.
pub(crate) fn failure(command: &str) -> (Inputs, Option<String>) {
    if command.len() > 4096 || command.trim().is_empty() || !safe(command) {
        return (Inputs::new(), None);
    }
    for flag in command
        .split_whitespace()
        .filter(|arg| arg.starts_with('-'))
    {
        if flag.split(['-', '_', '=']).any(|part| {
            matches!(
                part.to_ascii_lowercase().as_str(),
                "password"
                    | "passwd"
                    | "secret"
                    | "token"
                    | "key"
                    | "apikey"
                    | "auth"
                    | "credentials"
            )
        }) {
            return (Inputs::new(), None);
        }
    }
    let simple = command
        .chars()
        .all(|c| c.is_alphanumeric() || " -_./".contains(c))
        && command
            .split_whitespace()
            .all(|word| word == "." || allowed(word.strip_prefix("./").unwrap_or(word)));
    (hints(command), simple.then(|| command.to_owned()))
}

pub(crate) fn tool(call: &ToolCall, effects: &[Effect]) -> Inputs {
    let mut inputs = Inputs::new();
    for effect in effects {
        if let Effect::Read(path) | Effect::Write(path) = effect
            && let Some(name) = path.to_str().map(slashes)
            && allowed(&name)
        {
            inputs.entry(name).or_default();
        }
    }
    let raw = call.arguments.get();
    match call.name.as_str() {
        "write" | "edit" => {
            let (path, text) = match (call.name.as_str(), serde_json::from_str(raw)) {
                ("write", Ok(Change::Write { path, content })) => (path, content),
                (
                    "edit",
                    Ok(Change::Edit {
                        path, new_string, ..
                    }),
                ) => (path, new_string),
                _ => return inputs,
            };
            let path = slashes(&path);
            if effects
                .iter()
                .any(|e| matches!(e, Effect::Write(p) if p == Path::new(&path)))
                && let Some(value) = inputs.get_mut(&path)
                && text.len() <= MAX_TEXT
                && safe(&text)
            {
                *value = text.into_bytes();
            }
        }
        "shell" | "run_check" => {
            // The command has no declared file effects. Use literal paths as
            // hints only, never as permission to open anything.
            if let Ok(args) = serde_json::from_str::<serde_json::Value>(raw)
                && let Some(command) = args["command"].as_str()
            {
                inputs.extend(failure(command).0);
            }
        }
        _ => {}
    }
    inputs
}

pub(crate) fn finish(project: &Path, paths: &[String]) -> Result<Inputs, RunError> {
    let mut inputs: Inputs = paths
        .iter()
        .map(|p| slashes(p))
        .filter(|p| allowed(p))
        .map(|p| (p, vec![]))
        .collect();
    if inputs.is_empty() {
        return Ok(inputs);
    }
    let root = Project::open(project)?;
    if working(project, &mut inputs).is_none() {
        return Ok(inputs);
    }
    // The snapshot comparison supplies the complete list, including files
    // removed by commands. Limit content reads without losing path matches.
    let mut remaining = MAX_TEXT;
    for (path, value) in inputs.iter_mut().take(MAX_READS) {
        if remaining == 0 {
            break;
        }
        if let Ok(Some(bytes)) = root.current(path)
            && bytes.len() <= remaining
            && std::str::from_utf8(&bytes).is_ok_and(safe)
        {
            remaining -= bytes.len();
            *value = bytes;
        }
    }
    Ok(inputs)
}

#[cfg(test)]
mod tests;
