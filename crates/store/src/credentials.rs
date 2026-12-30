use keyring_core as keyring;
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
    fn remove(&self, _name: &str) -> Result<(), CredentialError> {
        Err(CredentialError::Unavailable)
    }

    /// A mask is never used for authentication. Resolve both slots so that
    /// content pasted into one provider's session cannot expose the other key.
    fn redaction_key(&self) -> Result<SecretString, CredentialError> {
        match self.get("openai") {
            Ok(first) => self.with_other_mask("openai", &first),
            Err(CredentialError::Missing) => self.get("deepseek"),
            Err(error) => Err(error),
        }
    }

    /// Include the exact secret already fetched for this attempt, even if
    /// another window replaces it during authorization. Imports reject NUL.
    fn with_other_mask(
        &self,
        name: &str,
        current: &SecretString,
    ) -> Result<SecretString, CredentialError> {
        let other = match name {
            "openai" => "deepseek",
            "deepseek" => "openai",
            _ => return Err(CredentialError::Invalid),
        };
        match self.get(other) {
            Ok(other) => {
                Ok(format!("{}\0{}", current.expose_secret(), other.expose_secret()).into())
            }
            Err(CredentialError::Missing) => Ok(current.clone()),
            Err(error) => Err(error),
        }
    }

    /// A restricted vault may veto a model request even after project consent.
    #[cfg(feature = "learning")]
    fn permits_model(&self, _local: bool) -> bool {
        true
    }
}

pub struct SystemCredentials;

#[cfg(any(windows, target_os = "linux", test))]
fn native_entry(
    store: &std::sync::Arc<keyring::CredentialStore>,
    name: &str,
) -> Result<keyring::Entry, CredentialError> {
    keyring::Entry::new_in_store(store, "ievolve", name).map_err(store_error)
}

// Keep the native backend and service name used by keyring v1. Never fall
// back to a different store if the platform service cannot be reached.
#[cfg(any(windows, target_os = "linux"))]
fn entry(name: &str) -> Result<keyring::Entry, CredentialError> {
    use std::sync::{Arc, LazyLock};
    #[cfg(windows)]
    use windows_native_keyring_store::Store;
    #[cfg(target_os = "linux")]
    use zbus_secret_service_keyring_store::Store;
    static STORE: LazyLock<Option<Arc<keyring::CredentialStore>>> =
        LazyLock::new(|| Some(Store::new().ok()?));
    native_entry(STORE.as_ref().ok_or(CredentialError::Unavailable)?, name)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn entry(_name: &str) -> Result<keyring::Entry, CredentialError> {
    Err(CredentialError::Unavailable)
}

fn store_error(error: keyring::Error) -> CredentialError {
    match error {
        keyring::Error::NoEntry => CredentialError::Missing,
        _ => CredentialError::Unavailable,
    }
}

impl Credentials for SystemCredentials {
    fn save(&self, name: &str, secret: &SecretString) -> Result<(), CredentialError> {
        let entry = entry(name)?;
        // Preserve the application/octet-stream content type used by the
        // previous Secret Service backend. Windows uses native passwords.
        #[cfg(target_os = "linux")]
        let result = entry.set_secret(secret.expose_secret().as_bytes());
        #[cfg(not(target_os = "linux"))]
        let result = entry.set_password(secret.expose_secret());
        result.map_err(store_error)
    }

    fn get(&self, name: &str) -> Result<SecretString, CredentialError> {
        entry(name)?
            .get_password()
            .map(SecretString::from)
            .map_err(store_error)
    }

    fn remove(&self, name: &str) -> Result<(), CredentialError> {
        entry(name)?.delete_credential().map_err(store_error)
    }
}

pub fn read_key(path: &Path) -> Result<SecretString, CredentialError> {
    if !path.is_file() {
        return Err(CredentialError::Read);
    }
    read_key_from(File::open(path).map_err(|_| CredentialError::Read)?)
}

/// Accept one visible ASCII token with an optional UTF-8 BOM and line ending.
/// The provider verifies the token itself before the caller stores it.
pub fn read_key_from(input: impl Read) -> Result<SecretString, CredentialError> {
    // Leave room for a BOM, CRLF and one byte to detect truncation. The
    // preallocated buffer is wiped even when reading or validation fails.
    const LIMIT: usize = MAX_KEY_BYTES + 3 + 2 + 1;
    let mut bytes = SecretBox::new(Box::new(Vec::with_capacity(LIMIT)));
    input
        .take(LIMIT as u64)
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
    fn native_provider_names_are_distinct_on_the_same_keyring_service()
    -> Result<(), Box<dyn std::error::Error>> {
        let store: std::sync::Arc<keyring_core::CredentialStore> =
            keyring_core::mock::Store::new()?;
        let existing = keyring_core::Entry::new_in_store(&store, "ievolve", "openai")?;
        existing.set_password("original")?;
        let second = native_entry(&store, "deepseek")?;
        second.set_password("candidate")?;
        second.set_password("replacement")?;
        assert_eq!(native_entry(&store, "openai")?.get_password()?, "original");
        assert_eq!(
            native_entry(&store, "deepseek")?.get_password()?,
            "replacement"
        );
        second.delete_credential()?;
        assert_eq!(existing.get_password()?, "original");
        Ok(())
    }

    #[test]
    fn native_backend_preserves_existing_entry_names() -> Result<(), Box<dyn std::error::Error>> {
        let store: std::sync::Arc<keyring_core::CredentialStore> =
            keyring_core::mock::Store::new()?;
        let original = keyring_core::Entry::new_in_store(&store, "ievolve", "example")?;
        original.set_password("fixture")?;
        assert_eq!(native_entry(&store, "example")?.get_password()?, "fixture");
        native_entry(&store, "example")?.set_secret(b"updated")?;
        assert_eq!(original.get_password()?, "updated");
        assert!(matches!(
            native_entry(&store, "other")?.get_password(),
            Err(keyring_core::Error::NoEntry)
        ));
        Ok(())
    }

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
