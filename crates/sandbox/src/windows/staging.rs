use super::lease::{CACHE, CopyRoot};
use super::{Files, check, unavailable};
use crate::{snapshot, writable};
use std::{
    collections::BTreeMap,
    env,
    ffi::OsStr,
    fs,
    io::{self, Write},
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf, Prefix},
};

pub(super) fn text(p: &Path) -> io::Result<String> {
    p.to_str().map(str::to_owned).ok_or_else(unavailable)
}

fn fixed_drive(normalized: &str) -> io::Result<&str> {
    let path = Path::new(normalized);
    if !path.is_absolute()
        || !matches!(path.components().next(), Some(Component::Prefix(pre)) if matches!(pre.kind(),Prefix::Disk(_)))
    {
        return Err(unavailable());
    }
    let drive = &normalized[..3];
    if winsafe::GetDriveType(Some(drive)) != winsafe::co::DRIVE::FIXED {
        return Err(unavailable());
    }
    Ok(drive)
}

// Only local drive paths. Reject device names, streams, short aliases and
// junctions instead of letting the policy and the program resolve them differently.
pub(super) fn absolute(name: &OsStr) -> io::Result<PathBuf> {
    let normalized = text(Path::new(name))?.replace('/', r"\");
    let drive = Some(fixed_drive(&normalized)?);
    if normalized[2..].contains([':', ';', '"'])
        || normalized.chars().any(char::is_control)
        || normalized[3..]
            .split('\\')
            .any(|c| c.is_empty() || c.ends_with([' ', '.']) || c.contains('~'))
    {
        return Err(unavailable());
    }
    let mut format = String::new();
    winsafe::GetVolumeInformation(drive, None, None, None, None, Some(&mut format))
        .map_err(|_| unavailable())?;
    if !format.eq_ignore_ascii_case("NTFS") {
        return Err(unavailable());
    }
    let p = PathBuf::from(&normalized);
    for item in p.ancestors().filter(|a| a.parent().is_some()) {
        let meta = fs::symlink_metadata(item)?;
        if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 {
            return Err(unavailable());
        }
    }
    // An NTFS short name need not contain a tilde.
    let long = winsafe::GetLongPathName(&normalized).map_err(|_| unavailable())?;
    if long.to_lowercase() != normalized.to_lowercase() {
        return Err(unavailable());
    }
    Ok(p)
}

// Windows can shorten individual components of TEMP and TMP. Compare both
// spellings of the protected directory. Never substitute a different grant.
fn protected(root: &Path, location: &OsStr, subtree: bool) -> io::Result<bool> {
    let path = text(Path::new(location))?.replace('/', r"\");
    let path = path.strip_prefix(r"\\?\").unwrap_or(&path);
    let lower = path.to_lowercase();
    let directory = Path::new(&lower);
    let overlaps = |p: &Path| p.starts_with(root) || subtree && root.starts_with(p);
    if overlaps(directory) {
        return Ok(true);
    }
    // A local drive alias cannot refer to a different drive. Do not contact
    // a network share when inspecting the host's environment.
    if root.components().next() != directory.components().next() {
        return Ok(false);
    }
    fixed_drive(path)?;
    let expanded = winsafe::GetLongPathName(path).map_err(|_| unavailable())?;
    Ok(overlaps(Path::new(&expanded.to_lowercase())))
}

pub(super) fn tool(value: &str) -> io::Result<PathBuf> {
    let root = absolute(OsStr::new(value))?;
    if root.components().count() < 4 {
        return Err(unavailable());
    }
    // bin is added separately to PATH. Never follow a redirected search path.
    match fs::symlink_metadata(root.join("bin")) {
        Ok(m) if m.file_attributes() & 0x400 != 0 => return Err(unavailable()),
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let lower = value.replace('/', r"\").to_lowercase();
    for key in [
        "USERPROFILE",
        "SystemRoot",
        "LOCALAPPDATA",
        "APPDATA",
        "TEMP",
        "TMP",
    ] {
        if let Some(path) = env::var_os(key)
            && protected(
                Path::new(&lower),
                &path,
                matches!(key, "APPDATA" | "SystemRoot"),
            )?
        {
            return Err(unavailable());
        }
    }
    let private = [
        CACHE,
        ".ssh",
        ".aws",
        ".azure",
        ".gnupg",
        ".ievolve",
        ".env",
        ".netrc",
        ".npmrc",
        ".git",
        "credentials",
        "credentials.toml",
        ".kube",
        ".docker",
        ".codex",
        ".claude",
        ".config",
        ".git-credentials",
        ".pypirc",
    ];
    if lower.split('\\').any(|c| private.contains(&c))
        || private
            .iter()
            .any(|n| root.join(n).try_exists().unwrap_or(true))
    {
        return Err(unavailable());
    }
    Ok(root)
}

pub(super) fn tools(roots: &[String]) -> io::Result<Vec<PathBuf>> {
    if roots.len() > crate::MAX_TOOLS {
        return Err(unavailable());
    }
    roots.iter().map(|s| tool(s)).collect()
}

/// Bind the reviewed root and keep every component stable while it is
/// approved or used. Contents may change inside a trusted installation.
#[derive(Default)]
pub struct ToolPins {
    handles: Vec<fs::File>,
    identities: Vec<String>,
}

impl ToolPins {
    pub fn open(folders: &[String]) -> io::Result<Self> {
        let mut pins = Self::default();
        for root in tools(folders)? {
            let mut path = PathBuf::new();
            for part in root.components() {
                path.push(part);
                if matches!(part, Component::Normal(_)) {
                    pins.handles.push(super::lease::pin(&path)?);
                }
            }
            let handle = pins.handles.last().ok_or_else(unavailable)?;
            pins.identities.push(super::lease::identity(handle)?);
        }
        Ok(pins)
    }

    pub fn identities(&self) -> &[String] {
        &self.identities
    }
}

pub(crate) struct Stage {
    pub(super) work: PathBuf,
    pub(super) scratch: PathBuf,
    root: CopyRoot,
}

impl Stage {
    pub(super) fn new(files: &Files, cancelled: &impl Fn() -> bool) -> io::Result<Self> {
        // Do not let a project-specific TMP/TEMP move the copy into the
        // original checkout or a shared, remote or reparse-point directory.
        let local = env::var_os("LOCALAPPDATA").ok_or_else(unavailable)?;
        Self::prepare(Path::new(&local), files, cancelled)
    }

    pub(super) fn prepare(
        local: &Path,
        files: &Files,
        cancelled: &impl Fn() -> bool,
    ) -> io::Result<Self> {
        writable::validate(files)?;
        check(cancelled)?;
        let local = absolute(local.as_os_str())?;
        let home = absolute(&env::var_os("USERPROFILE").ok_or_else(unavailable)?)?;
        if !local.starts_with(&home) || local == home {
            return Err(unavailable());
        }
        let root = CopyRoot::new(&local)?;
        let base = absolute(root.path().as_os_str())?;
        let work = base.join("work");
        let scratch = base.join("scratch");
        for (name, body) in files {
            check(cancelled)?;
            let file = work.join(name);
            fs::create_dir_all(file.parent().ok_or_else(unavailable)?)?;
            fs::File::create_new(&file)?.write_all(body.as_bytes())?;
        }
        Ok(Self {
            root,
            work,
            scratch,
        })
    }

    pub(super) fn denied(&self) -> io::Result<Vec<String>> {
        // An explicit denial of an ancestor of work breaks PowerShell's
        // directory traversal. Deny sensitive siblings and never grant the
        // whole profile, including as a read-only tool.
        let home = absolute(&env::var_os("USERPROFILE").ok_or_else(unavailable)?)?;
        let mut denied = Vec::new();
        let fixture = self.root.path().join("fixture");
        for base in [home.as_path(), &fixture] {
            for name in [
                ".ssh",
                ".aws",
                ".azure",
                ".gnupg",
                ".config",
                ".ievolve",
                ".codex",
                ".claude",
                ".kube",
                ".docker",
                ".git-credentials",
                ".env",
                ".netrc",
                ".npmrc",
                ".pypirc",
                ".cargo/credentials",
                ".cargo/credentials.toml",
                "Desktop",
                "Documents",
                "Downloads",
                "AppData/Roaming",
                "AppData/Local/ievolve",
                "AppData/Local/Microsoft/Credentials",
            ] {
                let path = base.join(name.replace('/', r"\"));
                if path.try_exists()? {
                    denied.push(text(&path)?);
                }
            }
        }
        let cwd = env::current_dir()?;
        if cwd.parent().is_some() && !self.root.path().starts_with(&cwd) {
            denied.push(text(&cwd)?);
        }
        Ok(denied)
    }

    pub(super) fn changes(
        &self,
        files: &Files,
        remaining: std::time::Duration,
        cancelled: &impl Fn() -> bool,
    ) -> io::Result<Files> {
        let mut before = BTreeMap::from_iter(files.iter().map(|(k, v)| (k.as_str(), v)));
        let mut now = snapshot::collect_results(&self.work, files)?;
        writable::validate(&now)?;
        super::verify_streams(self, &now, remaining, cancelled)?;
        now.retain(|(k, v)| before.remove(k.as_str()) != Some(v));
        if !before.is_empty() {
            return Err(unavailable());
        }
        now.sort_unstable();
        Ok(now)
    }

    pub(crate) fn close(self) -> io::Result<()> {
        self.root.close()
    }
}
