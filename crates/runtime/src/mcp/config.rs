mod desktop;
use super::{CloudAccess, Result, error, failed};
use crate::egress::Reach;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[derive(Clone, Serialize, PartialEq, Eq)]
#[serde(untagged)]
pub(super) enum Server {
    Local {
        command: String,
        args: Vec<String>,
        env: Variables,
    },
    Remote {
        url: String,
    },
}

/// The environment of a local server as the file writes it. Approvals cover
/// this form, so both kinds keep their own.
#[derive(Clone, Serialize, PartialEq, Eq)]
#[serde(untagged)]
pub(super) enum Variables {
    Names(BTreeSet<String>),
    Values(BTreeMap<String, String>),
}

pub(super) enum Source<'a> {
    /// A variable of the user. The file can only ask for it.
    User(&'a str),
    Text(&'a str),
}

impl Variables {
    /// The name that the server sees, and where its value comes from.
    pub fn entries(&self) -> Vec<(&str, Source<'_>)> {
        match self {
            Self::Names(names) => names
                .iter()
                .map(|n| (n.as_str(), Source::User(n)))
                .collect(),
            Self::Values(values) => values
                .iter()
                .map(|(n, v)| {
                    (
                        n.as_str(),
                        reference(v).map_or(Source::Text(v), Source::User),
                    )
                })
                .collect(),
        }
    }
    fn requested(&self) -> BTreeSet<String> {
        let user = |(_, source)| match source {
            Source::User(name) => Some(name.to_owned()),
            Source::Text(_) => None,
        };
        self.entries().into_iter().filter_map(user).collect()
    }
}

fn reference(value: &str) -> Option<&str> {
    value.strip_prefix("${")?.strip_suffix('}')
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub(super) enum Impact {
    Read,
    Write,
    Send,
    #[default]
    Unknown,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq, Debug)]
#[serde(deny_unknown_fields)]
pub(super) struct Rule {
    pub effect: Impact,
    pub seconds: u64,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Grant {
    fingerprint: String,
    pub selected: BTreeSet<String>,
    pub tools: BTreeMap<String, Rule>,
}
/// What the user can do with a configured server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerState {
    Approved,
    /// It needs an approval, for example after its settings changed.
    Waiting,
    /// Its settings or the network permissions of the project rule it out.
    Unusable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerStatus {
    pub name: String,
    pub detail: String,
    pub state: ServerState,
}

type Grants = BTreeMap<String, Grant>;
#[derive(Clone, PartialEq, Eq)]
pub struct Plan {
    pub(super) project: PathBuf,
    pub(super) name: String,
    pub(super) server: Server,
    pub(super) folders: Vec<String>,
    pub(super) grant: Grant,
    notice: String,
}
impl Plan {
    pub fn notice(&self) -> &str {
        &self.notice
    }
}
fn invalid() -> RunError {
    error("invalid_mcp_settings")
}
use ievolve_core::RunError;
pub(super) fn identifier(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}
fn variable(name: &str) -> bool {
    identifier(name)
        && !name.as_bytes()[0].is_ascii_digit()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

pub(super) fn host(url: &str) -> Result<String> {
    if url.len() > 4096
        || !url.bytes().all(|b| b.is_ascii_graphic())
        || url.contains(['#', '\\', '?'])
    {
        return Err(invalid());
    }
    let rest = url.strip_prefix("https://").ok_or_else(invalid)?;
    crate::domain(rest.split('/').next().ok_or_else(invalid)?).ok_or_else(invalid)
}

/// Quote text from the file, which can be long or misleading.
fn quote(text: &str) -> String {
    format!("{:?}", text.chars().take(64).collect::<String>())
}

pub(super) fn label(name: &str) -> String {
    if identifier(name) {
        name.into()
    } else {
        quote(name)
    }
}

/// A server, or the reason why it cannot be used.
type Entry = std::result::Result<Server, String>;

/// All servers of the project. One that cannot be used does not affect the
/// others. An error is the reason why the whole file cannot be used.
pub(super) fn servers(project: &Path) -> std::result::Result<BTreeMap<String, Entry>, String> {
    let bytes = ievolve_tools::Project::open(project)
        .and_then(|root| root.current(".mcp.json"))
        .map_err(|_| "it cannot be read")?;
    parse_servers(bytes.as_deref())
}

fn parse_servers(bytes: Option<&[u8]>) -> std::result::Result<BTreeMap<String, Entry>, String> {
    let Some(bytes) = bytes else {
        return Ok(BTreeMap::new());
    };
    if bytes.len() > 65536 {
        return Err("it is larger than 64 KiB".into());
    }
    let file: Value = serde_json::from_slice(bytes).map_err(|e| {
        format!(
            "it is not valid JSON at line {}, column {}",
            e.line(),
            e.column()
        )
    })?;
    let servers = file["mcpServers"]
        .as_object()
        .ok_or("it has no mcpServers object")?;
    if servers.len() > 16 {
        return Err("it has more than 16 servers".into());
    }
    Ok(servers
        .iter()
        .map(|(name, value)| (name.clone(), server(name, value)))
        .collect())
}

fn server(name: &str, value: &Value) -> Entry {
    if !identifier(name) {
        return Err("its name can only have letters, digits, dots, dashes and underscores".into());
    }
    let fields = value.as_object().ok_or("it is not an object")?;
    let text = |key: &str| match fields.get(key) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(format!("{key} is not text")),
    };
    let kind = text("type")?;
    if let Some(kind) = kind.filter(|k| !["stdio", "http"].contains(k)) {
        return Err(format!("type {} is not supported", quote(kind)));
    }
    let known: &[&str] = if fields.contains_key("url") {
        &["type", "url"]
    } else {
        &["type", "command", "args", "env"]
    };
    if let Some(other) = fields.keys().find(|k| !known.contains(&k.as_str())) {
        return Err(format!("{} is not supported here", quote(other)));
    }
    match (kind, text("command")?, text("url")?) {
        (None | Some("http"), _, Some(url)) => {
            if host(url).is_err() || url.contains("${") {
                return Err("its url is not a plain HTTPS address of a public domain".into());
            }
            Ok(Server::Remote { url: url.into() })
        }
        (None | Some("stdio"), Some(command), _) => local(command, fields),
        (Some(kind), ..) => Err(format!(
            "type {kind} needs a {}",
            if kind == "http" { "url" } else { "command" }
        )),
        _ => Err("it has no command or url".into()),
    }
}

fn local(command: &str, fields: &serde_json::Map<String, Value>) -> Entry {
    let get = |key: &str| fields.get(key).cloned().unwrap_or_else(|| json!([]));
    let args: Vec<String> =
        serde_json::from_value(get("args")).map_err(|_| "args is not a list of texts")?;
    let env = get("env");
    let env = match env {
        Value::Object(_) => serde_json::from_value(env).map(Variables::Values),
        _ => serde_json::from_value(env).map(Variables::Names),
    }
    .map_err(|_| "env is neither a list of names nor an object with text values")?;
    if command.trim().is_empty() {
        return Err("its command is empty".into());
    }
    if args.len() > 128 {
        return Err("it has more than 128 arguments".into());
    }
    let mut shown = vec![command];
    shown.extend(args.iter().map(String::as_str));
    for (name, source) in env.entries() {
        let valid = match source {
            Source::User(user) => variable(user),
            Source::Text(text) => {
                shown.push(text);
                !text.contains("${")
            }
        };
        if !variable(name) {
            return Err(format!("{} in env is not a variable name", quote(name)));
        }
        if !valid {
            return Err(format!(
                "{name} in env mixes a reference with other text. Use fixed text or only ${{NAME}}"
            ));
        }
    }
    // The user has to see exactly what the approval covers.
    if shown.iter().any(|text| {
        text.contains(|c| c == '\0' || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
    }) {
        return Err("it has hidden control characters".into());
    }
    Ok(Server::Local {
        command: command.into(),
        args,
        env,
    })
}

impl CloudAccess {
    fn grants(&self, p: &Path) -> Result<(Vec<u8>, Grants)> {
        let bytes = self.consent.mcp_grants(p).map_err(failed)?;
        let grants = serde_json::from_slice(&bytes).map_err(failed)?;
        Ok((bytes, grants))
    }
    fn replace(&self, p: &Path, before: &[u8], grants: Grants) -> Result<()> {
        self.consent
            .replace_mcp_grants(p, before, &serde_json::to_vec(&grants).map_err(failed)?)
            .map_err(failed)
    }

    pub fn mcp_plan(&self, p: &Path, name: &str, env: &[String]) -> Result<Plan> {
        let project = p.canonicalize().map_err(failed)?;
        let server = servers(&project)
            .map_err(|_| invalid())?
            .remove(name)
            .ok_or_else(invalid)?
            .map_err(|_| error("unsupported_mcp_server"))?;
        let selected = env.iter().cloned().collect::<BTreeSet<_>>();
        let folders = match &server {
            Server::Local { env, .. } => {
                if !selected.is_subset(&env.requested()) {
                    return Err(invalid());
                }
                self.tool_folders(&project).map_err(failed)?
            }
            Server::Remote { url } => {
                if !selected.is_empty() || self.mcp_reach(&project, url)? == Reach::Blocked {
                    return Err(error("mcp_domain_not_allowed"));
                }
                vec![]
            }
        };
        let settings = serde_json::to_string(&(&server, &folders)).map_err(failed)?;
        // Local programs now have host access. Require fresh approval even
        // when the program and tool search path have not changed.
        let mut digest = Sha256::new();
        if matches!(&server, Server::Local { .. }) {
            digest.update(b"local-process-v1\0");
        }
        digest.update(settings.as_bytes());
        let grant = Grant {
            fingerprint: hex::encode(digest.finalize()),
            selected,
            tools: BTreeMap::new(),
        };
        let mut scope = match &server {
            Server::Local { .. } => String::from(
                "The program runs locally with your file and network access. It receives a project copy and the selected variables.",
            ),
            Server::Remote { .. } => String::from(
                "The HTTPS service receives discovery requests and tool arguments. It controls its own data retention.",
            ),
        };
        if let Server::Remote { url } = &server
            && self.mcp_reach(&project, url)? == Reach::Ask
        {
            scope.push_str(&format!(
                " This also allows {} for the project. Commands and page requests that you approve can then use this domain.",
                host(url)?
            ));
        }
        let withheld = match &server {
            Server::Local { env, .. } => &env.requested() - &grant.selected,
            Server::Remote { .. } => BTreeSet::new(),
        };
        let withheld = if withheld.is_empty() {
            String::new()
        } else {
            format!("Requested but not passed {withheld:?}\n")
        };
        let notice = format!(
            "Repository MCP server {name}\nSettings and tool folders {settings}\nSelected environment names {:?}\n{withheld}{scope} Tool descriptions and results may be sent to the selected model.",
            grant.selected
        );
        Ok(Plan {
            project,
            name: name.into(),
            server,
            folders,
            grant,
            notice,
        })
    }
    pub(super) fn mcp_reach(&self, p: &Path, url: &str) -> Result<Reach> {
        Ok(self.egress(p).map_err(failed)?.reach(&host(url)?))
    }
    pub(super) fn mcp_active(&self, p: &Path, name: &str) -> Result<Plan> {
        let saved = self
            .grants(p)?
            .1
            .remove(name)
            .ok_or_else(|| error("mcp_approval_required"))?;
        let mut plan =
            self.mcp_plan(p, name, &saved.selected.iter().cloned().collect::<Vec<_>>())?;
        if plan.grant.fingerprint != saved.fingerprint {
            return Err(error("mcp_approval_required"));
        }
        if let Server::Remote { url } = &plan.server
            && self.mcp_reach(p, url)? != Reach::Allowed
        {
            return Err(error("mcp_approval_required"));
        }
        plan.grant = saved;
        Ok(plan)
    }
    pub fn mcp_status(&self, p: &Path) -> Result<Vec<String>> {
        Ok(match self.mcp_servers(p) {
            Ok(servers) => servers
                .into_iter()
                .map(|server| format!("{}  {}", label(&server.name), server.detail))
                .collect(),
            Err(reason) => vec![format!(".mcp.json cannot be used: {reason}")],
        })
    }

    /// The configured servers, or why the configuration cannot be used.
    pub fn mcp_servers(&self, p: &Path) -> std::result::Result<Vec<ServerStatus>, String> {
        let servers = servers(p)?;
        let mut list = vec![];
        for (name, server) in &servers {
            let mut state = ServerState::Unusable;
            let detail = match self.mcp_active(p, name) {
                _ if let Err(reason) = server => format!("cannot be used: {reason}"),
                Ok(plan) => {
                    state = ServerState::Approved;
                    format!(
                        "approved, selected {:?}, tool rules {:?}",
                        plan.grant.selected, plan.grant.tools
                    )
                }
                Err(_) => match self.mcp_plan(p, name, &[]) {
                    Err(e) if e.code == "mcp_domain_not_allowed" => {
                        "blocked by project egress".into()
                    }
                    _ => {
                        state = ServerState::Waiting;
                        "approval required".into()
                    }
                },
            };
            list.push(ServerStatus {
                name: name.clone(),
                detail,
                state,
            });
        }
        Ok(list)
    }

    pub fn mcp_approve(&self, p: &Path, plan: &Plan) -> Result<()> {
        self.approve_with(p, plan, self.grants(p)?)
    }
    fn approve_with(
        &self,
        p: &Path,
        plan: &Plan,
        (before, mut grants): (Vec<u8>, Grants),
    ) -> Result<()> {
        let current = self.mcp_plan(
            p,
            &plan.name,
            &plan.grant.selected.iter().cloned().collect::<Vec<_>>(),
        )?;
        if current != *plan {
            return Err(error("mcp_approval_required"));
        }
        grants.insert(plan.name.clone(), plan.grant.clone());
        self.replace(p, &before, grants)?;
        if let Server::Remote { url } = &plan.server
            && self.mcp_reach(p, url)? == Reach::Ask
        {
            self.consent
                .approve_domain(p, &host(url)?)
                .map_err(failed)?;
        }
        Ok(())
    }
    pub fn mcp_rule(
        &self,
        p: &Path,
        server: &str,
        tool: &str,
        effect: &str,
        seconds: u64,
    ) -> Result<()> {
        self.rule_with(p, server, tool, effect, seconds, self.grants(p)?)
    }
    fn rule_with(
        &self,
        p: &Path,
        server: &str,
        tool: &str,
        effect: &str,
        seconds: u64,
        (before, mut grants): (Vec<u8>, Grants),
    ) -> Result<()> {
        let current = self.mcp_active(p, server)?;
        let grant = grants.get_mut(server).ok_or_else(invalid)?;
        if *grant != current.grant || !identifier(tool) || !(1..=300).contains(&seconds) {
            return Err(invalid());
        }
        let effect = match effect {
            "read" => Impact::Read,
            "send" => Impact::Send,
            "write" => Impact::Write,
            "unknown" => Impact::Unknown,
            _ => return Err(invalid()),
        };
        grant.tools.insert(tool.into(), Rule { effect, seconds });
        self.replace(p, &before, grants)
    }
    pub fn mcp_revoke(&self, p: &Path, server: &str) -> Result<()> {
        let (before, mut grants) = self.grants(p)?;
        grants.remove(server);
        self.replace(p, &before, grants)
    }
}
