use std::{fs::File, io::Read, path::Path};

use secrecy::{ExposeSecret, ExposeSecretMut, SecretBox, SecretString};
use thiserror::Error;

const MAX_KEY_BYTES: usize = 4096;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CredentialError {
    #[error("system credential store unavailable")]
    Unavailable,
    #[error("credential missing, import the key first")]
    Missing,
    #[error("cannot read the key file")]
    Read,
    #[error("expected a single API key without whitespace")]
    Invalid,
}

pub trait Credentials: Send + Sync {
    fn save(&self, name: &str, secret: &SecretString) -> Result<(), CredentialError>;
    fn get(&self, name: &str) -> Result<SecretString, CredentialError>;
}

pub struct SystemCredentials;

// The v1 backend uses Credential Manager on Windows and Secret Service on Linux.
// Do not fall back to configuration files if the service cannot be reached.
fn entry(name: &str) -> Result<keyring::Entry, CredentialError> {
    if !cfg!(any(windows, target_os = "linux")) {
        return Err(CredentialError::Unavailable);
    }
    keyring::Entry::new("ievolve", name).map_err(store_error)
}

fn store_error(error: keyring::Error) -> CredentialError {
    match error {
        keyring::Error::NoEntry => CredentialError::Missing,
        _ => CredentialError::Unavailable,
    }
}

impl Credentials for SystemCredentials {
    fn save(&self, name: &str, secret: &SecretString) -> Result<(), CredentialError> {
        entry(name)?
            .set_password(secret.expose_secret())
            .map_err(store_error)
    }

    fn get(&self, name: &str) -> Result<SecretString, CredentialError> {
        entry(name)?
            .get_password()
            .map(SecretString::from)
            .map_err(store_error)
    }
}

/// Accept one visible ASCII token with an optional UTF-8 BOM and line ending.
/// The provider verifies the token itself before the caller stores it.
pub fn read_key(path: &Path) -> Result<SecretString, CredentialError> {
    if !path.is_file() {
        return Err(CredentialError::Read);
    }
    let file = File::open(path).map_err(|_| CredentialError::Read)?;
    // Leave room for a BOM, CRLF and one byte to detect truncation. The
    // preallocated buffer is wiped even when reading or validation fails.
    const LIMIT: usize = MAX_KEY_BYTES + 3 + 2 + 1;
    let mut bytes = SecretBox::new(Box::new(Vec::with_capacity(LIMIT)));
    file.take(LIMIT as u64)
        .read_to_end(bytes.expose_secret_mut())
        .map_err(|_| CredentialError::Read)?;
    let text = std::str::from_utf8(bytes.expose_secret()).map_err(|_| CredentialError::Invalid)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let token = text
        .strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .unwrap_or(text);
    if token.is_empty()
        || token.len() > MAX_KEY_BYTES
        || !token.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(CredentialError::Invalid);
    }
    Ok(SecretString::from(token))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn reads_one_line_without_modifying_the_source() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("fixture");
        for text in ["example", "example\n", "example\r\n", "\u{feff}example\r\n"] {
            fs::write(&path, text)?;
            let key = read_key(&path)?;
            assert_eq!(key.expose_secret(), "example");
            assert!(!format!("{key:?}").contains("example"));
            assert_eq!(fs::read_to_string(&path)?, text);
        }
        fs::write(&path, vec![b'a'; MAX_KEY_BYTES])?;
        assert_eq!(read_key(&path)?.expose_secret().len(), MAX_KEY_BYTES);
        Ok(())
    }

    #[test]
    fn rejects_invalid_files_without_echoing_paths_or_data() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("private-fixture-name");
        assert!(matches!(read_key(&path), Err(CredentialError::Read)));
        for bytes in [
            b"".as_slice(),
            b"\r\n",
            b"example\nother",
            b"example\n\n",
            b"example\r",
            b"example blank",
            b"example\x00",
            b"example\xff",
            &[b'a'; MAX_KEY_BYTES + 1],
            &[b'a'; MAX_KEY_BYTES * 3],
        ] {
            fs::write(&path, bytes)?;
            let Err(error) = read_key(&path) else {
                panic!("invalid key was accepted");
            };
            assert_eq!(error, CredentialError::Invalid);
            let diagnostic = format!("{error:?} {error}");
            assert!(!diagnostic.contains("private-fixture-name"));
            assert!(!diagnostic.contains("example"));
        }
        Ok(())
    }

    #[test]
    fn backend_details_are_discarded() {
        assert_eq!(
            store_error(keyring::Error::NoEntry),
            CredentialError::Missing
        );
        let err = store_error(keyring::Error::BadStoreFormat("private-detail".into()));
        assert_eq!(err, CredentialError::Unavailable);
        assert!(!format!("{err:?} {err}").contains("private-detail"));
        assert!(std::error::Error::source(&err).is_none());
    }
}
