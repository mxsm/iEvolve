//! Additional exclusions for the bulk snapshot staged in command working copies.
use ievolve_core::RunError;
use std::path::{Path, PathBuf};

/// Retain the project identity across commands, even between snapshots.
pub struct Project(pub(super) super::files::Directory);

impl Project {
    /// Canonical project root for checking overlaps with program folders.
    pub fn root(&self) -> &Path {
        self.0.path()
    }

    /// Re-read a permitted target using the original project identity and
    /// fresh ignore rules. Only the final component may be missing.
    pub fn current(&self, path: &str) -> Result<Option<Vec<u8>>, RunError> {
        let path = super::editing::target(path.to_owned())?;
        super::scan::current(&self.0, &path).map_err(|_| RunError {
            code: "project_file_unavailable".into(),
        })
    }

    pub fn open(project: &Path) -> Result<Self, RunError> {
        let invalid = || RunError {
            code: "invalid_project".into(),
        };
        let root = super::files::Directory::project(project).map_err(|_| invalid())?;
        if root
            .path()
            .iter()
            .any(|part| part.to_str().is_none_or(private_directory))
        {
            return Err(invalid());
        }
        Ok(Self(root))
    }

    /// Capture only permitted relative UTF-8 files. If rules cannot be inspected
    /// or the traversal reaches its resource limits, discard the whole snapshot.
    pub fn files(
        &self,
        include: impl Fn(&Path) -> bool,
    ) -> Result<Vec<(PathBuf, Vec<u8>)>, RunError> {
        self.measured_files(include, &mut Default::default())
    }

    /// Return diagnostics even if the full walk could not be completed.
    pub fn measured_files(
        &self,
        include: impl Fn(&Path) -> bool,
        stats: &mut super::ScanStats,
    ) -> Result<Vec<(PathBuf, Vec<u8>)>, RunError> {
        super::scan::stage(&self.0, &include, stats).map_err(|_| RunError {
            code: "project_snapshot_failed".into(),
        })
    }
}

// Also check the canonical project root: a caller can start in a directory
// that would have been pruned when scanning from its parent.
fn private_directory(name: &str) -> bool {
    const PRIVATE: &[&str] = &[
        ".ssh", ".aws", ".azure", ".gnupg", ".kube", ".docker", ".config", ".ievolve", ".private",
        "private", "secrets", ".secrets", ".env", ".git",
    ];
    PRIVATE.iter().any(|n| name.eq_ignore_ascii_case(n))
        || name
            .get(..5)
            .is_some_and(|s| s.eq_ignore_ascii_case(".env."))
}

// Prune before opening a file or entering a directory. The scanner already
// rejects aliases, Git metadata, environment files and ignored paths.
pub(super) fn excluded(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let name = lower.as_str();
    credential_name(name) || build_name(name) || binary_name(name)
}

pub(super) fn build_name(name: &str) -> bool {
    const BUILD: &[&str] = &[
        "target",
        "node_modules",
        "build",
        "dist",
        ".cache",
        "__pycache__",
        ".venv",
        ".next",
    ];
    BUILD.iter().any(|entry| name.eq_ignore_ascii_case(entry))
}

fn binary_name(name: &str) -> bool {
    const BINARY: &[&str] = &[
        "exe", "dll", "pdb", "so", "dylib", "bin", "o", "obj", "zip", "gz", "png", "jpg", "jpeg",
        "pdf",
    ];
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| BINARY.contains(&ext))
}

/// A local copy may contain binary assets and build files, but reject
/// credential paths and recognizable key material even in historical blobs.
pub fn sensitive_snapshot_file(relative: &Path, bytes: &[u8]) -> bool {
    relative.iter().any(|name| {
        name.to_str()
            .is_none_or(|s| credential_name(&s.to_ascii_lowercase()))
    }) || sensitive(&String::from_utf8_lossy(bytes))
}

fn credential_name(name: &str) -> bool {
    const NAMES: &[&str] = &[
        ".netrc",
        ".npmrc",
        ".pypirc",
        ".pgpass",
        ".htpasswd",
        ".git-credentials",
        ".gitconfig",
        ".gitmodules",
        "credentials",
        "credentials.json",
        "credentials.toml",
        "secrets.json",
        "secrets.toml",
        "service-account.json",
        "auth.json",
        "authorized_keys",
    ];
    const KEY_NAMES: &[&str] = &[
        "id_rsa",
        "id_dsa",
        "id_ecdsa",
        "id_ed25519",
        "private_key",
        "private-key",
    ];
    const EXTENSIONS: &[&str] = &[
        "key", "pem", "p12", "pfx", "ppk", "p8", "pkcs8", "der", "jks", "keystore", "kdbx", "gpg",
        "asc",
    ];
    private_directory(name)
        || NAMES.contains(&name)
        || KEY_NAMES.iter().any(|prefix| name.starts_with(prefix))
        || name
            .rsplit_once('.')
            .is_some_and(|(_, ext)| EXTENSIONS.contains(&ext))
}

pub(super) fn sensitive(text: &str) -> bool {
    text.contains("PRIVATE KEY-----")
        || text.contains("BEGIN PGP PRIVATE KEY BLOCK")
        || text.contains("PuTTY-User-Key-File-")
        || text.split("sk-").skip(1).any(|tail| {
            tail.bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                .count()
                >= 20
        })
}

#[test]
fn local_copies_block_credential_files_and_key_material_but_allow_ordinary_assets() {
    use super::sensitive_snapshot_file as private;
    for name in [
        "folder/.ssh/config",
        "credentials.json",
        "prod.KEY",
        "auth/id_rsa",
        ".npmrc",
    ] {
        assert!(private(Path::new(name), b"content"), "{name}");
    }
    for data in [
        "-----BEGIN RSA PRIVATE KEY-----",
        "sk-synthetic-test-placeholder-only",
    ] {
        assert!(private(Path::new("settings"), data.as_bytes()));
    }
    assert!(!private(Path::new("assets/image.png"), b"\x89PNG\xff"));
    assert!(!private(Path::new("dist/index.js"), b"const x = 1;"));
}
