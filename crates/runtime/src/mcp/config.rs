use super::{CloudAccess, Result, error, failed};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(rename = "mcpServers")]
    servers: BTreeMap<String, Server>,
}
#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(untagged, deny_unknown_fields)]
pub(super) enum Server {
    Local {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: BTreeSet<String>,
    },
    Remote {
        url: String,
    },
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

pub(super) fn servers(project: &Path) -> Result<BTreeMap<String, Server>> {
    let root = ievolve_tools::Project::open(project)?;
    let Some(bytes) = root.current(".mcp.json")? else {
        return Ok(BTreeMap::new());
    };
    if bytes.len() > 65536 {
        return Err(invalid());
    }
    let file: File = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    if file.servers.len() > 16 || file.servers.keys().any(|s| !identifier(s)) {
        return Err(invalid());
    }
    Ok(file.servers)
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
        let server = servers(&project)?.remove(name).ok_or_else(invalid)?;
        let selected = env.iter().cloned().collect::<BTreeSet<_>>();
        let folders = match &server {
            Server::Local { command, args, env } => {
                if command.trim().is_empty()
                    || args.len() > 128
                    || !env.iter().all(|k| variable(k))
                    || !selected.is_subset(env)
                    || std::iter::once(command).chain(args).any(|a| {
                        a.chars().any(|c| {
                            c == '\0' || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                        })
                    })
                {
                    return Err(invalid());
                }
                self.sandbox_tools(&project).map_err(failed)?
            }
            Server::Remote { url } => {
                let domain = host(url)?;
                if !selected.is_empty() || !self.mcp_allowed(&project, &domain) {
                    return Err(error("mcp_domain_not_allowed"));
                }
                vec![]
            }
        };
        let settings = serde_json::to_string(&(&server, &folders)).map_err(failed)?;
        let grant = Grant {
            fingerprint: hex::encode(Sha256::digest(settings.as_bytes())),
            selected,
            tools: BTreeMap::new(),
        };
        let scope = match &server {
            Server::Local { .. } => {
                "The program can read the filtered project and selected variables in a read-only sandbox. It has no network. Programs needing more than HTTP GET are unsupported."
            }
            Server::Remote { .. } => {
                "The HTTPS service receives discovery requests and tool arguments. It controls its own data retention."
            }
        };
        let notice = format!(
            "Repository MCP server {name}\nSettings and tool folders {settings}\nSelected environment names {:?}\n{scope} Tool descriptions and results may be sent to the selected model.",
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
    pub(super) fn mcp_allowed(&self, p: &Path, domain: &str) -> bool {
        self.egress(p)
            .is_ok_and(|s| s.level != crate::Level::Local && s.domains.contains(domain))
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
        plan.grant = saved;
        Ok(plan)
    }
    pub fn mcp_status(&self, p: &Path) -> Result<Vec<String>> {
        let mut lines = vec![];
        for name in servers(p)?.keys() {
            let detail = match self.mcp_active(p, name) {
                Ok(plan) => format!(
                    "approved, selected {:?}, tool rules {:?}",
                    plan.grant.selected, plan.grant.tools
                ),
                Err(e) if e.code == "mcp_domain_not_allowed" => "blocked by project egress".into(),
                Err(_) => "approval required".into(),
            };
            lines.push(format!("{name}  {detail}"));
        }
        Ok(lines)
    }

    pub fn mcp_approve(&self, p: &Path, plan: &Plan) -> Result<()> {
        let (before, mut grants) = self.grants(p)?;
        let current = self.mcp_plan(
            p,
            &plan.name,
            &plan.grant.selected.iter().cloned().collect::<Vec<_>>(),
        )?;
        if current != *plan {
            return Err(error("mcp_approval_required"));
        }
        grants.insert(plan.name.clone(), plan.grant.clone());
        self.replace(p, &before, grants)
    }
    pub fn mcp_rule(
        &self,
        p: &Path,
        server: &str,
        tool: &str,
        effect: &str,
        seconds: u64,
    ) -> Result<()> {
        let (before, mut grants) = self.grants(p)?;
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
