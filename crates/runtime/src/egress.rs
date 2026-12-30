use crate::terminal::Gate;
use crate::{AccessError, ApprovalReply, CloudAccess, NativeProvider, User};
use ievolve_core::{AgentEvent, Effect, ModelError, RunError};
pub use ievolve_netproxy::domain;
use ievolve_store::consent::ConsentStore;
pub use ievolve_store::consent::{Connection, Level, Reach, Settings};
use ievolve_store::redact::redact;
use ievolve_supervisor::Session;
use secrecy::SecretString;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub(crate) struct Proxy<'a> {
    store: &'a ConsentStore,
    project: &'a Path,
    gate: &'a Gate,
    scope: Settings,
    deadline: Instant,
}

impl<'a> Proxy<'a> {
    pub fn new(
        store: Option<&'a ConsentStore>,
        project: &'a Path,
        gate: &'a Gate,
        deadline: Instant,
    ) -> Result<Option<Self>, RunError> {
        let Some(store) = store else { return Ok(None) };
        let scope = store.settings(project).map_err(|_| RunError {
            code: "egress_unavailable".into(),
        })?;
        if scope.level == Level::Local
            || (scope.level == Level::Selected && scope.domains.is_empty())
        {
            return Ok(None);
        }
        Ok(Some(Self {
            store,
            project,
            gate,
            scope,
            deadline,
        }))
    }

    pub fn describe(&self) -> String {
        let mut scope = format!(
            "\nAllow the download proxy for this command? The host sends HTTPS GET requests including the path and query, which may contain project data. Approved domains: {:?}",
            self.scope.domains
        );
        if self.scope.level == Level::Unrestricted {
            scope.push_str(" New domains require separate approval.");
        }
        scope
    }

    fn live(&self) -> bool {
        !self.gate.commands.control.cancelled()
            && !self.gate.commands.control.pause_pending()
            && Instant::now() < self.deadline
    }

    fn allowed(&self, host: &str) -> Result<bool, RunError> {
        if !self.live() || refused(self.gate, host)? {
            return Ok(false);
        }
        let settings = || {
            self.store.settings(self.project).map_err(|_| RunError {
                code: "egress_unavailable".into(),
            })
        };
        let now = settings()?;
        if self.scope.level != now.level {
            return Ok(false);
        }
        match now.reach(host) {
            Reach::Blocked => return Ok(false),
            Reach::Ask => {
                if !ask(self.store, self.project, self.gate, host, || self.live())? {
                    return Ok(false);
                }
            }
            // The user confirmed the command for the domains it started with.
            Reach::Allowed => {
                if now.level == Level::Selected && !self.scope.domains.contains(host) {
                    return Ok(false);
                }
            }
        }
        let current = settings()?;
        Ok(self.live()
            && current.level == self.scope.level
            && current.reach(host) == Reach::Allowed)
    }

    pub fn fetch(&self, url: &str, key: &SecretString) -> (u16, Vec<u8>) {
        let safe = redact(url, key) == url;
        ievolve_netproxy::fetch(if safe { url } else { "" }, |host| {
            let valid = !host.is_empty() && redact(host, key) == host;
            let allow = valid && self.allowed(host).unwrap_or(false);
            let name = if valid { host } else { "invalid" };
            let outcome = if allow { "attempt" } else { "blocked" };
            let logged = record(self.store, self.project, "command", name, outcome);
            allow && logged.is_ok() && self.live()
        })
    }
}

pub(crate) fn refused(gate: &Gate, host: &str) -> Result<bool, RunError> {
    let session = gate.commands.log.session.lock().map_err(|_| RunError {
        code: "session_failed".into(),
    })?;
    Ok(session.refusals().contains(&connection(host)))
}

/// Ask about the first use of a domain in an unrestricted project. A yes is
/// saved for the project and a no for the session. Blocks until the answer.
pub(crate) fn ask(
    store: &ConsentStore,
    project: &Path,
    gate: &Gate,
    host: &str,
    live: impl Fn() -> bool,
) -> Result<bool, RunError> {
    let effect = connection(host);
    let reply = gate.channel.approve(AgentEvent::ApprovalRequested {
        request: format!(
            "Allow HTTPS connections to {host} for this project? The path and query can contain project data. Commands, page requests and MCP servers that you approve can then use this domain."
        ),
        effects: vec![effect.clone()],
    })?;
    if gate.commands.control.pause_pending() {
        return Ok(false);
    }
    if reply.as_ref().is_some_and(ApprovalReply::allows) {
        return Ok(live() && store.approve_domain(project, host).is_ok());
    }
    if let Some(ApprovalReply::Refuse(_)) = reply {
        let mut session = gate.commands.log.session.lock().map_err(|_| RunError {
            code: "session_failed".into(),
        })?;
        session.refuse(&[effect])?;
    }
    Ok(false)
}

fn required() -> RunError {
    RunError {
        code: "project_consent_required".into(),
    }
}

pub(crate) fn connection(host: &str) -> Effect {
    Effect::Connect {
        host: host.to_owned(),
        port: 443,
    }
}

pub(crate) fn record(
    store: &ConsentStore,
    project: &Path,
    kind: &str,
    host: &str,
    outcome: &str,
) -> Result<(), AccessError> {
    store
        .log(
            project,
            &Connection {
                kind: kind.to_owned(),
                domain: host.to_owned(),
                address: None,
                outcome: outcome.to_owned(),
                timestamp: time::OffsetDateTime::now_utc().unix_timestamp(),
            },
        )
        .map_err(|_| AccessError::Consent)
}

impl NativeProvider {
    pub fn permitted(self, settings: &Settings) -> bool {
        settings.level != Level::Local
            && match self {
                Self::OpenAi => settings.openai,
                Self::DeepSeek => settings.deepseek,
            }
    }

    pub fn notice(self) -> &'static str {
        match self {
            Self::OpenAi => OPENAI_NOTICE,
            Self::DeepSeek => DEEPSEEK_NOTICE,
        }
    }

    pub(crate) fn change(self, current: &Settings, allow: bool) -> Settings {
        let mut next = current.clone();
        match self {
            Self::OpenAi => {
                next.openai = allow;
                next.search &= allow;
            }
            Self::DeepSeek => next.deepseek = allow,
        }
        if allow && next.level == Level::Local {
            next.level = Level::Selected;
        } else if next.level == Level::Selected
            && !next.openai
            && !next.deepseek
            && next.domains.is_empty()
        {
            next.level = Level::Local;
        }
        next
    }
}

impl CloudAccess {
    pub fn permits_provider(&self, project: &Path, provider: NativeProvider) -> bool {
        self.egress(project)
            .is_ok_and(|settings| provider.permitted(&settings))
    }

    /// Only trusted clients can change a grant after presenting the provider disclosure.
    pub fn set_provider(
        &self,
        project: &Path,
        provider: NativeProvider,
        allow: bool,
    ) -> Result<(), AccessError> {
        let current = self.egress(project)?;
        self.consent
            .replace_settings(
                project,
                &current,
                &provider.change(&current, allow),
                allow && provider == NativeProvider::OpenAi,
            )
            .map_err(|_| AccessError::Consent)
    }

    pub fn egress(&self, project: &Path) -> Result<Settings, AccessError> {
        self.consent
            .settings(project)
            .map_err(|_| AccessError::Consent)
    }

    pub fn connections(&self, project: &Path) -> Result<Vec<Connection>, AccessError> {
        self.consent
            .connections(project)
            .map_err(|_| AccessError::Consent)
    }

    /// Only a trusted client may call this after displaying the new scope.
    pub fn configure_egress(&self, project: &Path, settings: &Settings) -> Result<(), AccessError> {
        if settings
            .domains
            .iter()
            .any(|name| domain(name).as_ref() != Some(name))
        {
            return Err(AccessError::Consent);
        }
        self.consent
            .configure(project, settings)
            .map_err(|_| AccessError::Consent)
    }

    pub(crate) fn model_audit(
        &self,
        project: PathBuf,
        provider: Option<NativeProvider>,
    ) -> impl Fn(&str) -> Result<(), ModelError> + Send + Sync + 'static {
        let store = self.consent.clone();
        #[cfg(feature = "learning")]
        let vault = self.credentials.clone();
        move |host| {
            if let Some(api) = provider
                && ((!cfg!(test) || host != "127.0.0.1") && host != api.host()
                    || !store.settings(&project).is_ok_and(|s| api.permitted(&s)))
            {
                return Err(ModelError::NeedsUser {
                    code: "project_consent_required".into(),
                });
            }
            #[cfg(feature = "learning")]
            if !vault.permits_model(provider.is_none()) {
                return Err(ModelError::NeedsUser {
                    code: "permission_revoked".into(),
                });
            }
            let kind = provider.map_or("ollama", NativeProvider::id);
            record(&store, &project, kind, host, "attempt").map_err(|_| ModelError::NeedsUser {
                code: "connection_log_failed".into(),
            })
        }
    }

    pub(crate) fn approve_provider(
        &self,
        project: &Path,
        provider: NativeProvider,
        session: &mut Session,
        user: Option<&dyn User>,
        mut emit: impl FnMut(&mut Session, AgentEvent) -> Result<(), RunError>,
    ) -> Result<(), RunError> {
        let effect = connection(provider.host());
        if session.refusals().contains(&effect) {
            return Err(required());
        }
        if self.permits_provider(project, provider) {
            return Ok(());
        }
        let observed = self.egress(project).map_err(|_| required())?;
        if observed.level != Level::Unrestricted {
            return Err(required());
        }
        let event = AgentEvent::ApprovalRequested {
            request: format!(
                "{}\nAllow this provider for this project?",
                provider.notice()
            ),
            effects: vec![effect.clone()],
        };
        match crate::interaction::approve(event, user, &mut |e| emit(session, e))? {
            Some(reply) if reply.allows() => self
                .consent
                .replace_settings(
                    project,
                    &observed,
                    &provider.change(&observed, true),
                    provider == NativeProvider::OpenAi,
                )
                .map_err(|_| required()),
            reply => {
                if reply.is_some() {
                    session.refuse(&[effect])?;
                }
                Err(required())
            }
        }
    }
}
const DEEPSEEK_NOTICE: &str =
    "DeepSeek (api.deepseek.com) will receive the conversation, project instructions,
files read by the model, command output, skills and tool results. Attached images
may include visible secrets. Key detection cannot recognize every secret.
API requests may incur charges. Project memory and OpenAI search are excluded.
Withdraw permission with 'ievolve egress revoke deepseek'.";

pub const OPENAI_NOTICE: &str =
    "OpenAI (api.openai.com) will receive the conversation, files the model reads,
command output and instructions from AGENTS.md or CLAUDE.md.
Attached images and PNG or JPEG files opened by read are sent as pixels.
Visible text in images cannot be redacted automatically.
Skill names, descriptions and requested skill text can be sent too.
Subagent names, purposes and tool lists can be sent to the model.
Approved MCP tool descriptions and results may be sent to the model.
New project memory can be sent to OpenAI. Older memory needs separate
approval. Entries marked local-only are excluded. Revoke to stop future sends.
Unread files and recognized keys are excluded. Files ignored by .gitignore
require separate permission. Key detection cannot recognize every secret.
By default, OpenAI does not use API data for training. Abuse monitoring logs
may be kept for up to 30 days, with exceptions for legal and safety needs.
Withdraw permission with 'ievolve egress revoke openai'.";

pub fn egress_disclosure(settings: &Settings) -> String {
    let mut notice = String::from("Replace this project's existing permissions. ");
    for provider in NativeProvider::ALL {
        if provider.permitted(settings) {
            notice.push_str(provider.notice());
            notice.push('\n');
        }
    }
    if settings.search || settings.level == Level::Unrestricted {
        notice.push_str("\nIf OpenAI is allowed, it can search the public web for individually approved queries. This can disclose project data beyond approved domains. Source paths are logged locally.");
    }
    if settings.level == Level::Unrestricted {
        notice.push_str("Unrestricted mode can request any public domain or supported provider. Each new destination requires approval before its first connection. This covers commands, page requests and remote MCP servers. OpenAI may receive conversations, file contents, project instructions and command output after approval.");
    }
    if settings.level == Level::Unrestricted || !settings.domains.is_empty() {
        notice.push_str("\nAn approved web fetch or command can send an HTTPS GET path and query containing project data through the download proxy. The recipient controls retention. Web fetch paths are logged locally without query strings.");
        if !settings.domains.is_empty() {
            notice.push_str(&format!("\nApproved destinations {:?}", settings.domains));
        }
    }
    notice
}
