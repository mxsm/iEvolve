//! Copy the caller's filtered text snapshot into a private workspace. No project path
//! or host filesystem mount is given to the command.
use super::unavailable;
use std::{
    fs::{self, File},
    io::{self, Read},
    path::Path,
};

pub(super) const MAX_FILES: usize = 2048;
pub(super) const MAX_BYTES: usize = 32 * 1024 * 1024;
pub(super) const MAX_NAMES: usize = 256 * 1024;

/// The same limits and measurements used to admit command inputs.
/// Record only aggregate counts, even when a path is rejected.
#[derive(Clone, Copy, Debug, Default)]
pub struct SnapshotStats {
    pub files: usize,
    pub bytes: usize,
    pub path_bytes: usize,
    pub longest_path_bytes: usize,
    pub blocked_by: Option<&'static str>,
}

const MAX_PATH: usize = 1024;
const MAX_DEPTH: usize = 32;
const MAX_PART: usize = 255;

impl SnapshotStats {
    pub fn limits() -> serde_json::Value {
        serde_json::json!({
            "files": MAX_FILES,
            "bytes": MAX_BYTES,
            "path_bytes": MAX_NAMES,
            "single_path_bytes": MAX_PATH,
            "depth": MAX_DEPTH,
            "component_bytes": MAX_PART,
        })
    }

    /// Both native verification backends require portable names.
    pub fn inspect(files: &[(String, String)]) -> Self {
        let mut stats = Self::measure(files);
        if stats.blocked_by.is_none() && super::writable::portable_names(files).is_err() {
            stats.blocked_by = Some("nonportable_names");
        }
        stats
    }

    fn measure(files: &[(String, String)]) -> Self {
        let mut stats = Self {
            files: files.len(),
            ..Self::default()
        };
        if stats.files > MAX_FILES {
            stats.blocked_by = Some("files");
        }
        let mut seen = std::collections::HashSet::new();
        for (name, text) in files {
            stats.bytes = stats.bytes.saturating_add(text.len());
            stats.path_bytes = stats.path_bytes.saturating_add(name.len());
            stats.longest_path_bytes = stats.longest_path_bytes.max(name.len());
            if stats.blocked_by.is_some() {
                continue;
            }
            stats.blocked_by = if stats.bytes > MAX_BYTES {
                Some("bytes")
            } else if stats.path_bytes > MAX_NAMES {
                Some("path_bytes")
            } else if name.len() > MAX_PATH {
                Some("single_path_bytes")
            } else if name.split('/').count() > MAX_DEPTH {
                Some("depth")
            } else if name.split('/').any(|part| part.len() > MAX_PART) {
                Some("component_bytes")
            } else if text.contains('\0')
                || !seen.insert(name)
                || name.contains([':', '\\'])
                || name.chars().any(char::is_control)
                || name
                    .split('/')
                    .any(|part| part.is_empty() || part.ends_with([' ', '.']))
            {
                Some("invalid_input")
            } else {
                None
            };
        }
        stats
    }
}

pub(super) fn validate(files: &[(String, String)]) -> io::Result<()> {
    if SnapshotStats::measure(files).blocked_by.is_some() {
        return Err(unavailable());
    }
    Ok(())
}

#[derive(Default)]
struct Snapshot {
    files: Vec<(String, String)>,
    bytes: usize,
    names: usize,
    #[cfg(windows)]
    generated: Option<std::collections::HashSet<String>>,
}

#[cfg(windows)]
pub(super) fn collect_results(
    root: &Path,
    before: &[(String, String)],
) -> io::Result<Vec<(String, String)>> {
    let mut snapshot = Snapshot {
        generated: Some(
            before
                .iter()
                .flat_map(|(name, _)| {
                    name.match_indices('/')
                        .map(|(i, _)| name[..i].to_lowercase())
                })
                .collect(),
        ),
        ..Default::default()
    };
    snapshot.collect(root, "", 0)?;
    Ok(snapshot.files)
}

pub(super) fn collect(root: &Path) -> io::Result<Vec<(String, String)>> {
    let mut snapshot = Snapshot::default();
    snapshot.collect(root, "", 0)?;
    Ok(snapshot.files)
}

impl Snapshot {
    fn collect(&mut self, dir: &Path, prefix: &str, depth: usize) -> io::Result<()> {
        if depth >= 32 {
            return Err(unavailable());
        }
        let pin = checked(dir, true)?;
        #[cfg(unix)]
        let dir = {
            use std::os::fd::AsRawFd;
            format!("/proc/self/fd/{}", pin.as_raw_fd())
        };
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name().into_string().map_err(|_| unavailable())?;
            if name.contains([':', '\\', '/'])
                || name.ends_with([' ', '.'])
                || name.chars().any(char::is_control)
            {
                return Err(unavailable());
            }
            let path = format!("{prefix}{name}");
            #[cfg(windows)]
            if self.generated.is_some() && super::writable::reserved(&name) {
                return Err(unavailable());
            }
            self.names += path.len();
            if self.names > MAX_NAMES || path.len() > 1024 {
                return Err(unavailable());
            }
            if entry.file_type()?.is_dir() {
                #[cfg(windows)]
                if let Some(provided) = &self.generated {
                    // Build output is never a candidate. Do not descend into
                    // new cache directories, even to follow a directory link.
                    if matches!(
                        name.to_ascii_lowercase().as_str(),
                        "target"
                            | "node_modules"
                            | ".cache"
                            | "__pycache__"
                            | ".venv"
                            | ".next"
                            | ".pytest_cache"
                            | ".mypy_cache"
                            | ".ruff_cache"
                    ) && !provided.contains(&path.to_lowercase())
                    {
                        continue;
                    }
                }
                self.collect(&entry.path(), &format!("{path}/"), depth + 1)?;
            } else {
                if self.files.len() >= MAX_FILES || !entry.file_type()?.is_file() {
                    return Err(unavailable());
                }
                let file = checked(&entry.path(), false)?;
                let mut text = String::new();
                file.take((MAX_BYTES + 1 - self.bytes) as u64)
                    .read_to_string(&mut text)?;
                self.bytes += text.len();
                if self.bytes > MAX_BYTES || text.contains('\0') {
                    return Err(unavailable());
                }
                self.files.push((path, text));
            }
        }
        drop(pin);
        Ok(())
    }
}

#[cfg(windows)]
fn checked(path: &Path, directory: bool) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    // Deny rename and replacement while descending through this directory.
    let file = File::options()
        .read(true)
        .share_mode(1)
        .custom_flags(OPEN_REPARSE_POINT | if directory { BACKUP_SEMANTICS } else { 0 })
        .open(path)?;
    let info = winapi_util::file::information(&file)?;
    if info.file_attributes() & 0x400 != 0
        || file.metadata()?.is_dir() != directory
        || (!directory && (!file.metadata()?.is_file() || info.number_of_links() != 1))
    {
        return Err(unavailable());
    }
    Ok(file)
}

#[cfg(unix)]
fn checked(path: &Path, directory: bool) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags, open};
    use std::os::unix::fs::MetadataExt;
    let mut flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    if directory {
        flags |= OFlags::DIRECTORY;
    }
    let file = File::from(open(path, flags, Mode::empty())?);
    let meta = file.metadata()?;
    if !directory && (!meta.is_file() || meta.nlink() != 1) {
        return Err(unavailable());
    }
    Ok(file)
}

#[test]
fn preflight_and_admission_share_inclusive_file_and_path_budgets() {
    // 2048 names of 128 ASCII bytes exactly exhaust both budgets.
    let mut files: Vec<_> = (0..2048)
        .map(|n| (format!("{n:0128}"), String::new()))
        .collect();
    assert!(validate(&files).is_ok());
    assert_eq!(SnapshotStats::inspect(&files).blocked_by, None);
    files.push(("extra".into(), String::new()));
    assert_eq!(SnapshotStats::inspect(&files).blocked_by, Some("files"));
    assert!(validate(&files).is_err());
    files.pop();
    files[0].0.push('文');
    let stats = SnapshotStats::inspect(&files);
    assert_eq!(stats.path_bytes, MAX_NAMES + 3);
    assert_eq!(stats.blocked_by, Some("path_bytes"));
    assert!(validate(&files).is_err());
    for (path, reason) in [
        ("long/".repeat(16) + &"x".repeat(256), "component_bytes"),
        ("file/".repeat(32) + "a", "depth"),
        (("a".repeat(205) + "/").repeat(5) + "x", "single_path_bytes"),
    ] {
        assert_eq!(
            SnapshotStats::inspect(&[(path, String::new())]).blocked_by,
            Some(reason)
        );
    }
}
