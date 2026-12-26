use crate::{Project, RunError, scan};
use std::path::{Component, Path};

fn unavailable() -> RunError {
    RunError {
        code: "project_file_unavailable".into(),
    }
}

// canonicalize() returns a verbatim disk prefix on Windows, while the
// caller's working directory may use the ordinary spelling of the same drive.
fn disk_path(path: &Path) -> &Path {
    #[cfg(windows)]
    if let Some(native) = path.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        return Path::new(native);
    }
    path
}

/// Load one UTF-8 instruction file per level, from project to current.
/// A relative current directory is interpreted relative to the project.
pub fn instructions(project: &Path, current: &Path) -> Result<Vec<(String, String)>, RunError> {
    // Never canonicalize current: doing so would hide intervening links.
    let relative = if current.is_absolute() {
        let root = std::path::absolute(project).map_err(|_| unavailable())?;
        disk_path(current)
            .strip_prefix(disk_path(&root))
            .map_err(|_| unavailable())?
    } else {
        current
    };
    let mut levels = vec![""];
    for component in relative.components() {
        match component {
            Component::CurDir => continue,
            Component::Normal(name) if levels.len() < scan::MAX_DEPTH => {
                let name = name.to_str().ok_or_else(unavailable)?;
                if name.len() > scan::MAX_PATH || !scan::allowed_name(name) {
                    return Err(unavailable());
                }
                levels.push(name);
            }
            _ => return Err(unavailable()),
        }
    }

    let root = Project::open(project)?;
    let mut prefix = String::new();
    let mut remaining = scan::MAX_FILE;
    let mut files = Vec::new();
    for level in levels {
        if !level.is_empty() {
            prefix.push_str(level);
            prefix.push('/');
        }
        for name in ["AGENTS.md", "CLAUDE.md"] {
            let path = format!("{prefix}{name}");
            // Only confirmed absence enables fallback. Retain the scanner's
            // checks for ignored, inaccessible, linked and sensitive files.
            if let Some(bytes) = root.current(&path).map_err(|_| unavailable())? {
                remaining = remaining.checked_sub(bytes.len()).ok_or_else(unavailable)?;
                files.push((path, String::from_utf8(bytes).map_err(|_| unavailable())?));
                break;
            }
        }
    }
    Ok(files)
}
