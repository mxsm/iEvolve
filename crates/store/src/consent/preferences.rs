use super::{ConsentError, ConsentStore, checked_file, is_link, publish, recent::directory};
use std::{
    fs,
    io::Read,
    time::{SystemTime, UNIX_EPOCH},
};

const FILE: &str = "preferences.json";
/// The desktop app rejects settings that it does not know, so the terminal
/// interface keeps its own.
const TERMINAL: &str = "terminal.json";
const LIMIT: u64 = 64 * 1024;
fn stamp(provider: &str) -> Result<&'static str, ConsentError> {
    match provider {
        "openai" => Ok("openai-imported-at"),
        "deepseek" => Ok("deepseek-imported-at"),
        _ => Err(ConsentError::Invalid),
    }
}

impl ConsentStore {
    fn read_profile(&self, name: &str) -> Result<Option<Vec<u8>>, ConsentError> {
        if !directory(&self.home, false)? {
            return Ok(None);
        }
        let Some(file) = checked_file(&self.home.join(name), false)? else {
            return Ok(None);
        };
        let mut bytes = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > LIMIT {
            return Err(ConsentError::Invalid);
        }
        Ok(Some(bytes))
    }

    pub fn preferences(&self) -> Result<Option<Vec<u8>>, ConsentError> {
        self.read_profile(FILE)
    }

    pub fn replace_preferences(
        &self,
        before: Option<&[u8]>,
        next: &[u8],
    ) -> Result<bool, ConsentError> {
        self.replace_profile(FILE, before, next)
    }

    pub fn terminal(&self) -> Result<Option<Vec<u8>>, ConsentError> {
        self.read_profile(TERMINAL)
    }

    pub fn replace_terminal(
        &self,
        before: Option<&[u8]>,
        next: &[u8],
    ) -> Result<bool, ConsentError> {
        self.replace_profile(TERMINAL, before, next)
    }

    fn replace_profile(
        &self,
        name: &str,
        before: Option<&[u8]>,
        next: &[u8],
    ) -> Result<bool, ConsentError> {
        if next.len() as u64 > LIMIT {
            return Err(ConsentError::Invalid);
        }
        directory(&self.home, true)?;
        let lock =
            checked_file(&self.home.join("preferences.lock"), true)?.ok_or(ConsentError::Access)?;
        lock.lock()?;
        if self.read_profile(name)?.as_deref() != before {
            return Ok(false);
        }
        publish(&self.home.join(name), next)?;
        Ok(true)
    }

    pub fn note_import(&self, provider: &str) -> Result<(), ConsentError> {
        let stamp = stamp(provider)?;
        directory(&self.home, true)?;
        let file = self.home.join(stamp);
        checked_file(&file, false)?;
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| ConsentError::Invalid)?;
        publish(&file, time.as_secs().to_string().as_bytes())
    }

    pub fn imported_at(&self, provider: &str) -> Option<u64> {
        let bytes = self.read_profile(stamp(provider).ok()?).ok()??;
        std::str::from_utf8(&bytes).ok()?.parse().ok()
    }

    /// Count data files without opening them. Missing or partial totals are unknown.
    pub fn profile_bytes(&self) -> Option<u64> {
        if !directory(&self.home, false).ok()? {
            return Some(0);
        }
        let mut dirs = vec![self.home.clone()];
        let mut bytes = 0_u64;
        let mut remaining = 100_000_usize;
        while let Some(dir) = dirs.pop() {
            for item in fs::read_dir(dir).ok()? {
                remaining = remaining.checked_sub(1)?;
                let entry = item.ok()?;
                let meta = entry.metadata().ok()?;
                if is_link(&meta) {
                    continue;
                }
                if meta.is_dir() {
                    dirs.push(entry.path());
                }
                if meta.is_file() {
                    bytes = bytes.checked_add(meta.len())?;
                }
            }
        }
        Some(bytes)
    }
}

#[test]
fn stale_and_oversize_preferences_are_never_replaced() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let store = ConsentStore::new(dir.path().join("home"));
    assert_eq!(store.preferences()?, None);
    assert!(store.replace_preferences(None, b"{}")?);
    assert!(!store.replace_preferences(None, b"stale")?);
    assert_eq!(store.profile_bytes(), Some(2));
    fs::write(store.config_root().join(FILE), vec![0; 65537])?;
    assert!(store.preferences().is_err());
    assert!(store.replace_preferences(None, b"{}").is_err());
    Ok(())
}
