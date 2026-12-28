//! Only the native host can select update URLs and pass a verified package to the installer.
use super::{
    ActionResult, Desktop, Sequence, Snapshot,
    client::{reason, refused},
};
use crate::Refusal;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum UpdateStep {
    Enable,
    Disable,
    Check,
    Install,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct UpdateView {
    pub configured: bool,
    pub authorized: bool,
    pub enabled: bool,
    pub current: String,
    pub available: Option<String>,
    pub failed: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Release {
    target: String,
    version: String,
    signature: String,
}

pub struct VerifiedInstaller(Vec<u8>);

use base64::{Engine, engine::general_purpose::STANDARD};
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use std::time::Duration;

const KEY: Option<&str> = option_env!("IEVOLVE_UPDATE_PUBLIC_KEY");
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const HOSTS: [&str; 2] = ["github.com", "release-assets.githubusercontent.com"];
const METADATA: &str =
    "https://github.com/mxsm/iEvolve/releases/latest/download/desktop-windows-x64.json";
const MAX_METADATA: usize = 16384;
const MAX_INSTALLER: usize = 128 * 1024 * 1024;
type Result<T> = std::result::Result<T, Refusal>;

fn invalid<T>(_: T) -> Refusal {
    refused("invalid_update")
}
fn failed<T>(_: T) -> Refusal {
    refused("update_failed")
}
fn decode(s: &str) -> Result<String> {
    String::from_utf8(STANDARD.decode(s.trim()).map_err(invalid)?).map_err(invalid)
}
fn public(key: &str) -> Result<PublicKey> {
    PublicKey::decode(&decode(key)?).map_err(invalid)
}
fn configured() -> Result<&'static str> {
    KEY.filter(|k| cfg!(all(windows, target_arch = "x86_64")) && public(k).is_ok())
        .ok_or_else(|| refused("update_unconfigured"))
}

fn verify(key: &str, bytes: &[u8], encoded: &str, version: &str, file: &str) -> Result<()> {
    let signature = Signature::decode(&decode(encoded)?).map_err(invalid)?;
    public(key)?
        .verify(bytes, &signature, false)
        .map_err(invalid)?;
    let fields = signature.trusted_comment().split('\t').collect::<Vec<_>>();
    if !matches!(fields.as_slice(),[stamp,name,v] if stamp.starts_with("timestamp:") && *name==format!("file:{file}") && *v==format!("version:{version}"))
    {
        return Err(invalid(()));
    }
    Ok(())
}

fn metadata(key: &str, bytes: &[u8]) -> Result<Release> {
    if bytes.len() > MAX_METADATA {
        return Err(invalid(()));
    }
    let envelope: Envelope = serde_json::from_slice(bytes).map_err(invalid)?;
    let release: Release = serde_json::from_str(&envelope.payload).map_err(invalid)?;
    let version = Version::parse(&release.version).map_err(invalid)?;
    if !version.build.is_empty() || !version.pre.is_empty() || release.target != "windows-x86_64" {
        return Err(invalid(()));
    }
    verify(
        key,
        envelope.payload.as_bytes(),
        &envelope.signature,
        &release.version,
        "release.json",
    )?;
    Ok(release)
}

impl VerifiedInstaller {
    /// Verify the two Tauri signatures independently before crossing into native setup.
    pub fn verify(key: &str, envelope: &[u8], bytes: &[u8]) -> Result<Self> {
        let release = metadata(key, envelope)?;
        if Version::parse(&release.version).map_err(invalid)?
            <= Version::parse(CURRENT).map_err(invalid)?
            || !bytes.starts_with(b"MZ")
            || bytes.len() > MAX_INSTALLER
        {
            return Err(invalid(()));
        }
        verify(
            key,
            bytes,
            &release.signature,
            &release.version,
            "ievolve-setup.exe",
        )?;
        Ok(Self(bytes.to_vec()))
    }
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}

fn destination(input: &str) -> Result<reqwest::Url> {
    let url = reqwest::Url::parse(input).map_err(invalid)?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.fragment().is_some()
        || !url.host_str().is_some_and(|v| HOSTS.contains(&v))
    {
        return Err(invalid(()));
    }
    Ok(url)
}

#[derive(Default)]
pub(super) struct LastCheck {
    project: String,
    available: Option<(String, Vec<u8>)>,
    failed: bool,
}

impl Desktop {
    fn allowed_update(&self, project: &str) -> Result<bool> {
        let path = self.access.recent_project(project).map_err(reason)?;
        let policy = self.access.egress(&path).map_err(failed)?;
        Ok(HOSTS
            .iter()
            .all(|host| policy.reach(host) == ievolve_store::consent::Reach::Allowed))
    }

    pub fn updates(&self, project: &str) -> Result<Snapshot<UpdateView>> {
        let authorized = self.allowed_update(project)?;
        let enabled = self
            .access
            .preferences()
            .map_err(reason)?
            .update_project
            .as_deref()
            == Some(project);
        let last = self.tasks.updates.lock().map_err(failed)?;
        Ok(Snapshot {
            seq: Sequence::try_from(0).map_err(refused)?,
            data: UpdateView {
                configured: configured().is_ok(),
                authorized,
                enabled,
                current: CURRENT.into(),
                available: last
                    .available
                    .as_ref()
                    .filter(|_| last.project == project)
                    .map(|(v, _)| v.clone()),
                failed: last.project == project && last.failed,
            },
        })
    }

    fn authorize_update(&self, project: &str, host: &str, automatic: bool) -> Result<()> {
        let path = self.access.recent_project(project).map_err(reason)?;
        if !HOSTS.contains(&host)
            || (automatic
                && self
                    .access
                    .preferences()
                    .map_err(reason)?
                    .update_project
                    .as_deref()
                    != Some(project))
        {
            return Err(refused("update_blocked"));
        }
        let allow = self.allowed_update(project)?;
        crate::egress::record(
            &self.access.consent,
            &path,
            "desktop_update",
            host,
            if allow { "attempt" } else { "blocked" },
        )
        .map_err(failed)?;
        if !allow {
            return Err(refused("update_blocked"));
        }
        Ok(())
    }

    fn download(&self, project: &str, url: &str, limit: usize, automatic: bool) -> Result<Vec<u8>> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(failed)?
            .block_on(async {
                let mut url = destination(url)?;
                let client = reqwest::Client::builder()
                    .https_only(true)
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(Duration::from_secs(60))
                    .build()
                    .map_err(failed)?;
                for _ in 0..4 {
                    self.authorize_update(
                        project,
                        url.host_str().ok_or_else(|| invalid(()))?,
                        automatic,
                    )?;
                    let mut response = client.get(url.clone()).send().await.map_err(failed)?;
                    if response.status().is_redirection() {
                        let location = response
                            .headers()
                            .get(reqwest::header::LOCATION)
                            .ok_or_else(|| invalid(()))?
                            .to_str()
                            .map_err(invalid)?;
                        url = destination(url.join(location).map_err(invalid)?.as_str())?;
                        continue;
                    }
                    if response.status() != reqwest::StatusCode::OK
                        || response.content_length().is_some_and(|n| n > limit as u64)
                    {
                        return Err(failed(()));
                    }
                    let mut bytes = vec![];
                    while let Some(chunk) = response.chunk().await.map_err(failed)? {
                        if bytes.len() + chunk.len() > limit {
                            return Err(invalid(()));
                        }
                        bytes.extend_from_slice(&chunk);
                    }
                    return Ok(bytes);
                }
                Err(invalid(()))
            })
    }

    fn check_updates(&self, project: &str, automatic: bool) -> Result<ActionResult> {
        let key = configured()?;
        let response = self
            .download(project, METADATA, MAX_METADATA, automatic)
            .and_then(|bytes| {
                let release = metadata(key, &bytes)?;
                let newer = Version::parse(&release.version).map_err(invalid)?
                    > Version::parse(CURRENT).map_err(invalid)?;
                Ok(newer.then_some((release.version, bytes)))
            });
        let mut state = self.tasks.updates.lock().map_err(failed)?;
        *state = LastCheck {
            project: project.into(),
            failed: response.is_err(),
            available: None,
        };
        state.available = response?;
        Ok(ActionResult::Done { session: None })
    }

    /// Called once by the native shell. A missing key or revoked grant stops before transport.
    pub fn startup_update(&self) -> Result<()> {
        if let Some(project) = self.access.preferences().map_err(reason)?.update_project {
            self.check_updates(&project, true)?;
        }
        Ok(())
    }

    pub fn update_action(
        &self,
        project: &str,
        op: UpdateStep,
        install: impl FnOnce(VerifiedInstaller) -> Result<()>,
    ) -> Result<ActionResult> {
        let _review = self.acquire_review(project)?;
        let mut prefs = self.preferences()?.data;
        if op == UpdateStep::Disable {
            if prefs.values.update_project.as_deref() != Some(project) {
                return Ok(ActionResult::Stale);
            }
            prefs.values.update_project = None;
            return self.save_preferences(&prefs.revision, prefs.values);
        }
        let key = configured()?;
        let state = self.updates(project)?.data;
        if !state.authorized {
            return Err(refused("update_blocked"));
        }
        if op == UpdateStep::Check {
            return self.check_updates(project, false);
        }
        let path = self.access.recent_project(project).map_err(reason)?;
        let action=match op{
            UpdateStep::Install=>format!("Download and install version {} for the current user, then reopen the app manually.",state.available.as_ref().ok_or_else(||invalid(()))?),
            UpdateStep::Enable=>"Check for desktop updates once at launch using this project's permissions. This replaces any previous automatic check. Installing needs separate approval.".to_owned(),
            _=>return Err(invalid(())),
        };
        let message = format!(
            "Project {path:?}\n{action}\nHTTPS GET to github.com and release-assets.githubusercontent.com. No project data is sent."
        );
        if ievolve_store::redact::redact(&message, &self.knowledge_key()?) != message {
            return Err(invalid(()));
        }
        if !self
            .tasks
            .prompts
            .dialog(
                &format!("knowledge-{project}"),
                "Updates",
                crate::Control::default(),
                false,
            )
            .review("Approve desktop update operation?", &message)
            .map_err(reason)?
        {
            return Err(refused("approval_declined"));
        }
        if !self.allowed_update(project)?
            || path != self.access.recent_project(project).map_err(reason)?
        {
            return Ok(ActionResult::Stale);
        }
        if op == UpdateStep::Enable {
            prefs.values.update_project = Some(project.into());
            return self.save_preferences(&prefs.revision, prefs.values);
        }
        let (version, bytes) = {
            let last = self.tasks.updates.lock().map_err(failed)?;
            if last.project != project {
                return Ok(ActionResult::Stale);
            }
            last.available.clone().ok_or_else(|| invalid(()))?
        };
        if Some(&version) != state.available.as_ref() {
            return Ok(ActionResult::Stale);
        }
        let url = format!(
            "https://github.com/mxsm/iEvolve/releases/download/desktop-v{version}/ievolve-setup.exe"
        );
        let package = self.download(project, &url, MAX_INSTALLER, false)?;
        install(VerifiedInstaller::verify(key, &bytes, &package)?)?;
        Ok(ActionResult::Done { session: None })
    }
}

#[cfg(test)]
mod tests;
