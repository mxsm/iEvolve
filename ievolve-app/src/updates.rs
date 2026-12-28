//! The renderer never supplies the package, path, process or command.
use ievolve_runtime::desktop::VerifiedInstaller;
use std::io;

#[cfg(not(windows))]
pub fn schedule(_: &str, _: VerifiedInstaller) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(windows)]
pub fn schedule(identifier: &str, installer: VerifiedInstaller) -> io::Result<()> {
    let exe = std::env::current_exe()?;
    let root = exe.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let _child = launch(root, identifier, &installer, std::process::id())?;
    Ok(())
}

#[cfg(windows)]
fn launch(
    root: &std::path::Path,
    identifier: &str,
    installer: &VerifiedInstaller,
    parent: u32,
) -> io::Result<std::process::Child> {
    use sha2::{Digest, Sha256};
    use std::{fs, io::Write, os::windows::process::CommandExt, process::Command};
    if fs::read(root.join("ievolve.install"))? != identifier.as_bytes() || identifier.is_empty() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let staged = tempfile::Builder::new()
        .prefix("ievolve-update-")
        .tempdir()?;
    let file = staged.path().join("ievolve-setup.exe");
    fs::File::create_new(&file)?.write_all(installer.bytes())?;
    let digest = hex::encode(Sha256::digest(installer.bytes()));
    let system =
        std::path::PathBuf::from(std::env::var_os("SystemRoot").ok_or(io::ErrorKind::NotFound)?)
            .join("System32");
    let child = Command::new(system.join(r"WindowsPowerShell\v1.0\powershell.exe"))
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            include_str!("../packaging/apply.ps1"),
        ])
        .creation_flags(0x08000000)
        .current_dir(&system)
        .env("IEVOLVE_UPDATE_STAGE", staged.path())
        .env("IEVOLVE_UPDATE_INSTALL", root)
        .env("IEVOLVE_UPDATE_ID", identifier)
        .env("IEVOLVE_UPDATE_HASH", digest)
        .env("IEVOLVE_UPDATE_PARENT", parent.to_string())
        .spawn()?;
    let _ = staged.keep();
    Ok(child)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};
    type Test = Result<(), Box<dyn std::error::Error>>;

    #[test]
    #[ignore = "run by test:installer -- --signed with a disposable signed NSIS build"]
    fn signed_installation_and_recovery() -> Test {
        let base =
            PathBuf::from(std::env::var_os("IEVOLVE_UPDATE_TEST").ok_or("missing test root")?);
        assert_eq!(
            base.canonicalize()?.parent(),
            Some(std::env::temp_dir().canonicalize()?.as_path())
        );
        assert!(
            base.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("ievolve-install-"))
        );
        let root = base.join("installed");
        assert_eq!(
            root.canonicalize()?.parent(),
            Some(base.canonicalize()?.as_path())
        );
        let id = fs::read_to_string(root.join("ievolve.install"))?;
        assert!(
            id.starts_with("io.github.mxsm.ievolve.check")
                && id.len() == "io.github.mxsm.ievolve.check".len() + 24
        );
        let signed = base.join("signed");
        let key = fs::read_to_string(signed.join("update.pub"))?;
        let descriptor = fs::read(signed.join("desktop-windows-x64.json"))?;
        let bytes = fs::read(signed.join("ievolve-setup.exe"))?;
        let previous = fs::read(root.join("ievolve-app.exe"))?;
        let mut corrupt = bytes.clone();
        corrupt[8] ^= 1;
        assert!(VerifiedInstaller::verify(&key, &descriptor, &corrupt).is_err());
        let mut edited = descriptor.clone();
        edited[20] ^= 1;
        assert!(VerifiedInstaller::verify(&key, &edited, &bytes).is_err());
        let package = VerifiedInstaller::verify(&key, &descriptor, &bytes)?;
        assert!(launch(&root, "wrong", &package, 0).is_err());
        // Refuse an in-use installation before replacing any part of it.
        use std::os::windows::fs::OpenOptionsExt;
        let held = fs::File::options()
            .read(true)
            .share_mode(1)
            .open(root.join("ievolve-host.exe"))?;
        assert_eq!(launch(&root, &id, &package, 0)?.wait()?.code(), Some(32));
        drop(held);
        assert_eq!(fs::read(root.join("ievolve-app.exe"))?, previous);
        assert!(
            std::process::Command::new(root.join("ievolve.exe"))
                .arg("--version")
                .output()?
                .status
                .success()
        );
        assert!(launch(&root, &id, &package, 0)?.wait()?.success());
        assert!(
            std::process::Command::new(root.join("ievolve.exe"))
                .arg("--version")
                .output()?
                .status
                .success()
        );
        Ok(())
    }
}
