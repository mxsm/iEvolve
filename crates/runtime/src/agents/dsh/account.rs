use super::*;
use secrecy::SecretString;
pub(super) struct Account {
    path: PathBuf,
    pub(super) token: SecretString,
}

#[cfg(test)]
pub(super) mod tests;

use secrecy::ExposeSecret;
use std::{fs, io::Read};

fn denied() -> io::Error {
    io::Error::other(
        "DSH sign-in unavailable. Use a separate, private DSH home outside the project and installation.",
    )
}

// Read only the grant used by the pinned DSH account adapter. Other profiles
// and credential references never select the authorization or destination.
#[derive(serde::Deserialize)]
struct Document {
    version: u8,
    records: Records,
}
#[derive(serde::Deserialize)]
struct Records {
    #[serde(rename = "deepseek-account-platform/default")]
    account: Record,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    kind: String,
    payload: Grant,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    version: u8,
    issuer: String,
    token: String,
}

fn parse(input: &str) -> io::Result<SecretString> {
    let doc: Document = serde_saphyr::from_str(input).map_err(|_| denied())?;
    let record = doc.records.account;
    let grant = record.payload;
    let token = SecretString::from(grant.token);
    let value = token.expose_secret();
    if doc.version != 1
        || record.kind != "grant"
        || grant.version != 1
        || grant.issuer != "https://platform.deepseek.com"
        || value.is_empty()
        || value.len() > 8192
        || value.starts_with("dsh_mock_")
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._~-+/=".contains(&b))
    {
        return Err(denied());
    }
    Ok(token)
}

fn grant(path: &Path) -> io::Result<SecretString> {
    let metadata = fs::symlink_metadata(path).map_err(|_| denied())?;
    if !metadata.is_file() || metadata.is_symlink() || metadata.len() > 65536 {
        return Err(denied());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.mode() & 0o077 != 0 {
            return Err(denied());
        }
    }
    let mut input = String::new();
    fs::File::open(path)
        .and_then(|file| file.take(65537).read_to_string(&mut input))
        .map_err(|_| denied())?;
    let input = SecretString::from(input);
    if input.expose_secret().len() > 65536 {
        return Err(denied());
    }
    parse(input.expose_secret())
}

impl Account {
    pub(super) fn open(project: &Path, home: &Path) -> io::Result<Self> {
        let project = project.canonicalize().map_err(|_| denied())?;
        let home = home.canonicalize().map_err(|_| denied())?;
        if home.starts_with(&project) || project.starts_with(&home) {
            return Err(denied());
        }
        let path = home.join(".credentials.yaml");
        let token = grant(&path)?;
        Ok(Self { path, token })
    }

    #[cfg(unix)]
    pub(super) fn separate(&self, installation: &str, tools: &[String]) -> bool {
        !std::iter::once(installation)
            .chain(tools.iter().map(String::as_str))
            .any(|dir| self.path.starts_with(dir))
    }

    pub(super) fn current(&self) -> bool {
        grant(&self.path).is_ok_and(|now| now.expose_secret() == self.token.expose_secret())
    }
}
