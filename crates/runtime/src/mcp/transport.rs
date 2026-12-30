//! One bounded SDK session for discovery or an approved call.
use super::{
    CloudAccess, Local, Plan, Result,
    config::{Server, Source, host, identifier},
    error, failed,
};
use crate::terminal;
use ievolve_mcp::{Operation, Response};
use ievolve_sandbox::Stdio;
use ievolve_store::redact::redact;
use secrecy::SecretString;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

struct Lifetime(Arc<AtomicBool>);
impl Drop for Lifetime {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn hide(value: &mut Value, values: &BTreeMap<String, String>, key: &SecretString) {
    match value {
        Value::String(s) => {
            for secret in values.values().filter(|s| !s.is_empty()) {
                *s = s.replace(secret, "[masked]");
            }
            *s = redact(s, key);
        }
        Value::Array(items) => {
            for v in items {
                hide(v, values, key)
            }
        }
        Value::Object(map) => {
            for v in map.values_mut() {
                hide(v, values, key)
            }
        }
        _ => {}
    }
}

impl CloudAccess {
    pub(crate) fn current_mcp(&self, plan: &Plan) -> bool {
        self.mcp_active(&plan.project, &plan.name)
            .is_ok_and(|p| p == *plan)
    }

    pub(super) async fn mcp_request(
        &self,
        plan: &Plan,
        op: Operation,
        key: &SecretString,
        deadline: Instant,
        control: &crate::Control,
    ) -> Result<Response> {
        let duration = deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_secs(300));
        if duration.is_zero() || control.cancelled() || !self.current_mcp(plan) {
            return Err(error("mcp_approval_required"));
        }
        if !ievolve_sandbox::HAS_LINUX_BRIDGE && matches!(plan.server, Server::Local { .. }) {
            return Err(error("mcp_unavailable"));
        }
        let owner = control.clone();
        let active = Arc::new(AtomicBool::new(true));
        let _lifetime = Lifetime(active.clone());
        let control = control.clone();
        let live = move || {
            active.load(Ordering::Acquire) && !control.cancelled() && Instant::now() < deadline
        };
        let access = self.clone();
        let approved = plan.clone();
        let exchange = async {
            // Values of the user. Fixed text is already part of the project.
            let mut private = BTreeMap::new();
            let mut result = match &plan.server {
                Server::Local { command, args, env } => {
                    let mut values = BTreeMap::new();
                    for (name, source) in env.entries() {
                        let value = match source {
                            Source::Text(text) => text.to_owned(),
                            Source::User(user) if plan.grant.selected.contains(user) => {
                                let value = std::env::var(user)
                                    .map_err(|_| error("mcp_variable_unavailable"))?;
                                private.insert(user.to_owned(), value.clone());
                                value
                            }
                            Source::User(_) => continue,
                        };
                        values.insert(name.to_owned(), value);
                    }
                    let args = std::iter::once(command.clone())
                        .chain(args.iter().cloned())
                        .collect::<Vec<_>>();
                    let secret = key.clone();
                    let pipe = tokio::task::spawn_blocking(move || {
                        let root = ievolve_tools::Project::open(&approved.project)?;
                        let snapshot =
                            terminal::stage(&root, &terminal::policy(&approved.project)?, &secret)?;
                        if owner.pause_pending() {
                            return Err(error("skipped_paused"));
                        }
                        if !access.current_mcp(&approved) || !live() {
                            return Err(error("mcp_approval_required"));
                        }
                        Stdio::open(
                            snapshot,
                            &args,
                            &values,
                            &approved.folders,
                            duration,
                            || !live(),
                        )
                        .map_err(|_| error("mcp_sandbox_unavailable"))
                    })
                    .await
                    .map_err(failed)??;
                    ievolve_mcp::local(Local(pipe), op).await.map_err(failed)?
                }
                Server::Remote { url } => {
                    let domain = host(url)?;
                    // Resolve once and pin an approved public address. Disable
                    // redirects, implicit proxies and automatic retries.
                    let authorize = move || {
                        let allowed =
                            live() && !owner.pause_pending() && access.current_mcp(&approved);
                        crate::egress::record(
                            &access.consent,
                            &approved.project,
                            "mcp",
                            &domain,
                            if allowed { "attempt" } else { "blocked" },
                        )
                        .is_ok()
                            && allowed
                    };
                    if !authorize() {
                        return Err(error("mcp_domain_not_allowed"));
                    }
                    let domain = host(url)?;
                    let addrs = tokio::net::lookup_host((domain.as_str(), 443))
                        .await
                        .map_err(failed)?
                        .collect::<Vec<_>>();
                    if addrs.is_empty() || addrs.iter().any(|a| !ievolve_netproxy::public(a.ip())) {
                        return Err(error("mcp_domain_not_allowed"));
                    }
                    ievolve_mcp::remote(url, &domain, addrs[0], Arc::new(authorize), op)
                        .await
                        .map_err(failed)?
                }
            };
            hide(&mut result.data, &private, key);
            Ok(result)
        };
        tokio::time::timeout(duration, exchange)
            .await
            .map_err(|_| error("mcp_timeout"))?
    }

    pub(super) async fn mcp_list(
        &self,
        plan: &Plan,
        key: &SecretString,
        control: &crate::Control,
        deadline: Instant,
    ) -> Result<BTreeMap<String, Value>> {
        let reply = self
            .mcp_request(
                plan,
                Operation::List,
                key,
                deadline.min(Instant::now() + Duration::from_secs(20)),
                control,
            )
            .await?;
        let mut tools = BTreeMap::new();
        for tool in reply.data.as_array().ok_or_else(|| failed(()))? {
            let Some(name) = tool["name"].as_str().filter(|s| identifier(s)) else {
                continue;
            };
            if tool.to_string().len() > 65536 || tools.insert(name.into(), tool.clone()).is_some() {
                return Err(error("invalid_mcp_definition"));
            }
        }
        Ok(tools)
    }

    pub async fn mcp_tools(&self, p: &Path, server: &str) -> Result<Vec<String>> {
        let plan = self.mcp_active(p, server).inspect_err(|_| {
            if let Ok(mut servers) = super::config::servers(p)
                && let Some(Ok(Server::Remote { url })) = servers.remove(server)
                && let Ok(domain) = host(&url)
            {
                let _ = crate::egress::record(&self.consent, p, "mcp", &domain, "blocked");
            }
        })?;
        let tools = self
            .mcp_list(
                &plan,
                &"".into(),
                &Default::default(),
                Instant::now() + Duration::from_secs(20),
            )
            .await?;
        Ok(tools
            .into_iter()
            .map(|(name, tool)| {
                format!(
                    "{name}  recorded {:?}  outside content {}",
                    plan.grant.tools.get(&name),
                    tool
                )
            })
            .collect())
    }
}
