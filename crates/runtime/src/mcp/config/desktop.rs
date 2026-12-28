//! The desktop can propose a new entry. Only an independent grant enables it.
use super::*;
use crate::desktop::{Discoveries, Equipment, McpEntry, McpState, ProjectService, ToolChange};
use ievolve_store::redact::redact;
use secrecy::SecretString;
use std::time::{Duration, Instant};

const FILE: &str = ".mcp.json";
fn read(p: &Path) -> Result<Option<Vec<u8>>> {
    ievolve_tools::Project::open(p)?.current(FILE)
}

fn public(server: &Server, key: &SecretString) -> Option<(String, Vec<String>)> {
    let (shown, requested) = match server {
        Server::Remote { url } => (url.clone(), vec![]),
        Server::Local { command, args, env } => {
            // The terminal can show fixed text. The webview must never see values.
            if env
                .entries()
                .iter()
                .any(|(_, s)| matches!(s, Source::Text(_)))
            {
                return None;
            }
            let argv = std::iter::once(command).chain(args).collect::<Vec<_>>();
            (
                serde_json::to_string(&argv).ok()?,
                env.requested().into_iter().collect(),
            )
        }
    };
    let wire = serde_json::to_string(server).ok()?;
    (redact(&wire, key) == wire).then_some((shown, requested))
}

fn fingerprint(plan: &Plan) -> String {
    hex::encode(Sha256::digest(plan.notice().as_bytes()))
}

impl CloudAccess {
    pub(crate) fn desktop_servers(
        &self,
        p: &Path,
        key: &SecretString,
        cache: &Discoveries,
    ) -> Result<(Vec<ProjectService>, bool, String)> {
        let (grants, saved) = self.grants(p)?;
        let bytes = read(p);
        let entries = bytes
            .as_ref()
            .map_err(|_| ())
            .and_then(|b| parse_servers(b.as_deref()).map_err(|_| ()));
        let writable = entries.as_ref().is_ok_and(|e| e.len() < 16);
        let mut rows = Vec::new();
        let mut policy = Sha256::new();
        policy.update(Sha256::digest(grants));
        if let Ok(Some(b)) = bytes {
            policy.update(Sha256::digest(b));
        }
        let entries = entries.unwrap_or_default();
        let names = entries
            .keys()
            .chain(saved.keys().filter(|k| !entries.contains_key(*k)));
        for name in names {
            if !identifier(name) || redact(name, key) != *name {
                continue;
            }
            let mut row = ProjectService {
                name: name.clone(),
                command: String::new(),
                requested: vec![],
                selected: vec![],
                status: if entries.contains_key(name) {
                    McpState::Unsupported
                } else {
                    McpState::Removed
                },
                granted: saved.contains_key(name),
                discovered: false,
                tools: vec![],
            };
            if let Some(Ok(server)) = entries.get(name)
                && let Some((command, requested)) = public(server, key)
            {
                row.command = command;
                row.requested = requested;
                if let Ok(plan) = self.mcp_active(p, name) {
                    let hash = fingerprint(&plan);
                    policy.update(hash.as_bytes());
                    row.selected = plan.grant.selected.iter().cloned().collect();
                    row.status = McpState::Approved;
                    if let Some((id, tools)) = cache
                        .0
                        .lock()
                        .map_err(failed)?
                        .get(&(p.to_owned(), name.clone()))
                        && *id == hash
                    {
                        row.discovered = true;
                        row.tools = tools.clone();
                    }
                    for (tool, rule) in &plan.grant.tools {
                        if !identifier(tool) || redact(tool, key) != *tool {
                            continue;
                        }
                        if !row.tools.iter().any(|t| t.name == *tool) {
                            row.tools.push(blank(tool.clone()));
                        }
                        if let Some(t) = row.tools.iter_mut().find(|t| t.name == *tool) {
                            t.effect = Some(format!("{:?}", rule.effect).to_ascii_lowercase());
                            t.seconds = rule.seconds.try_into().map_err(failed)?;
                        }
                    }
                } else if let Ok(plan) = self.mcp_plan(p, name, &[]) {
                    policy.update(fingerprint(&plan).as_bytes());
                    row.status = McpState::Pending;
                } else {
                    row.status = McpState::Blocked;
                }
            }
            rows.push(row);
        }
        Ok((rows, writable, hex::encode(policy.finalize())))
    }
}

fn blank(name: String) -> McpEntry {
    McpEntry {
        name,
        hints: vec![],
        effect: None,
        seconds: 30,
    }
}

pub(crate) struct Decision {
    operation: Operation,
    grant_bytes: Vec<u8>,
    review: Option<(&'static str, String)>,
}
impl Decision {
    pub(crate) fn review(&self) -> Option<(&'static str, &str)> {
        self.review
            .as_ref()
            .map(|(title, text)| (*title, text.as_str()))
    }
}

enum Operation {
    Add {
        before: Option<Vec<u8>>,
        after: Vec<u8>,
    },
    Allow(Plan),
    Discover(Plan),
    Rule {
        plan: Plan,
        tool: String,
        effect: String,
        seconds: u32,
    },
    Revoke(String),
}

// Borrow the exact object to splice in one entry. Preserve existing formatting,
// unknown fields, numeric tokens and escapes byte for byte.
#[derive(Deserialize)]
struct Root<'a> {
    #[serde(rename = "mcpServers", borrow)]
    services: &'a serde_json::value::RawValue,
}

fn addition(
    p: &Path,
    name: &str,
    value: Value,
    key: &SecretString,
) -> Result<(Operation, Option<(&'static str, String)>)> {
    let item = server(name, &value).map_err(|_| invalid())?;
    public(&item, key).ok_or_else(invalid)?;
    let before = read(p)?;
    let entries = parse_servers(before.as_deref()).map_err(|_| invalid())?;
    if entries.contains_key(name) || entries.len() >= 16 {
        return Err(invalid());
    }
    let source = before.as_deref().unwrap_or(b"{\"mcpServers\":{}}\n");
    let root: Root<'_> = serde_json::from_slice(source).map_err(failed)?;
    let object = root.services.get();
    let start = object
        .as_ptr()
        .addr()
        .checked_sub(source.as_ptr().addr())
        .ok_or_else(invalid)?;
    if source.get(start) != Some(&b'{') {
        return Err(invalid());
    }
    let comma = if entries.is_empty() { "" } else { "," };
    let entry = format!("\"{name}\":{value}");
    let mut after = source.to_vec();
    after.splice(start + 1..start + 1, format!("{entry}{comma}").bytes());
    if !matches!(parse_servers(Some(&after)).ok().and_then(|mut e|e.remove(name)),Some(Ok(s)) if s==item)
    {
        return Err(invalid());
    }
    Ok((
        Operation::Add { before, after },
        Some((
            "Add a server to .mcp.json?",
            format!(
                "Project {p:?}\n{entry}\nRegistration only. Approval and discovery are separate."
            ),
        )),
    ))
}

impl CloudAccess {
    pub(crate) fn mcp_decision(
        &self,
        p: &Path,
        change: ToolChange,
        view: &Equipment,
        key: &SecretString,
    ) -> Result<Decision> {
        use ToolChange::*;
        let (grant_bytes, saved) = self.grants(p)?;
        let row = |name: &str| {
            view.servers
                .iter()
                .find(|s| s.name == name)
                .ok_or_else(invalid)
        };
        let active = |name: &str| -> Result<Plan> {
            if row(name)?.status != McpState::Approved {
                return Err(error("mcp_approval_required"));
            }
            self.mcp_active(p, name)
        };
        let (operation, review) = match change {
            RegisterLocal {
                name,
                command,
                args,
                env,
            } if view.writable && !saved.contains_key(&name) => addition(
                p,
                &name,
                json!({"command":command,"args":args,"env":env}),
                key,
            )?,
            RegisterRemote { name, url } if view.writable && !saved.contains_key(&name) => {
                addition(p, &name, json!({"url":url}), key)?
            }
            ReviewServer { name, env } if row(&name)?.status == McpState::Pending => {
                let plan = self.mcp_plan(p, &name, &env)?;
                public(&plan.server, key).ok_or_else(invalid)?;
                let details = format!("Project {p:?}\n{}", plan.notice());
                (
                    Operation::Allow(plan),
                    Some(("Approve this MCP server?", details)),
                )
            }
            Discover { name } => (Operation::Discover(active(&name)?), None),
            Rule {
                name,
                tool,
                effect,
                seconds,
            } if identifier(&tool)
                && (1..=300).contains(&seconds)
                && matches!(effect.as_str(), "read" | "write" | "send" | "unknown") =>
            {
                let plan = active(&name)?;
                let details = format!(
                    "Project {p:?}\n{}\nTool {tool}\nRecorded effect {effect}\nTimeout {seconds} s\nOnly recorded local reads may run automatically.",
                    plan.notice()
                );
                (
                    Operation::Rule {
                        plan,
                        tool,
                        effect,
                        seconds,
                    },
                    Some(("Record this tool rule?", details)),
                )
            }
            Revoke { name } if row(&name)?.granted => (Operation::Revoke(name), None),
            _ => return Err(invalid()),
        };
        if review.as_ref().is_some_and(|(_, s)| redact(s, key) != *s) {
            return Err(invalid());
        }
        Ok(Decision {
            operation,
            grant_bytes,
            review,
        })
    }

    pub(crate) fn apply_mcp(
        &self,
        p: &Path,
        decision: Decision,
        key: &SecretString,
        cache: &Discoveries,
    ) -> Result<()> {
        // Use this exact snapshot for the compare-and-swap. Never acquire a
        // newer baseline while applying a decision from an older prompt.
        let (before_grant, mut grants) = self.grants(p)?;
        if before_grant != decision.grant_bytes {
            return Err(error("mcp_approval_required"));
        }
        match decision.operation {
            Operation::Add { before, after } => {
                let state = self.consent.state_root(p, true).map_err(failed)?;
                let files = crate::changes::Files::open(p, &state)?;
                if read(p)? != before {
                    return Err(invalid());
                }
                files
                    .workspace()?
                    .replace(Path::new(FILE), before.as_deref(), &after)
                    .map_err(failed)?;
            }
            Operation::Allow(plan) => self.approve_with(p, &plan, (before_grant, grants))?,
            Operation::Rule {
                plan,
                tool,
                effect,
                seconds,
            } => {
                if !self.current_mcp(&plan) {
                    return Err(error("mcp_approval_required"));
                }
                self.rule_with(
                    p,
                    &plan.name,
                    &tool,
                    &effect,
                    seconds.into(),
                    (before_grant, grants),
                )?;
            }
            Operation::Revoke(name) => {
                grants.remove(&name);
                self.replace(p, &before_grant, grants)?;
                cache.0.lock().map_err(failed)?.remove(&(p.into(), name));
            }
            Operation::Discover(plan) => {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(failed)?;
                let entries = runtime.block_on(self.mcp_list(
                    &plan,
                    key,
                    &Default::default(),
                    Instant::now() + Duration::from_secs(20),
                ))?;
                if !self.current_mcp(&plan) {
                    return Err(error("mcp_approval_required"));
                }
                let tools = entries
                    .into_iter()
                    .filter(|(name, _)| redact(name, key) == *name)
                    .map(|(name, tool)| {
                        let mut entry = blank(name);
                        for hint in [
                            "readOnlyHint",
                            "destructiveHint",
                            "idempotentHint",
                            "openWorldHint",
                        ] {
                            if let Some(value) = tool["annotations"][hint].as_bool() {
                                entry.hints.push(format!("{hint}={value}"));
                            }
                        }
                        entry
                    })
                    .collect();
                cache
                    .0
                    .lock()
                    .map_err(failed)?
                    .insert((p.into(), plan.name.clone()), (fingerprint(&plan), tools));
            }
        }
        Ok(())
    }
}
