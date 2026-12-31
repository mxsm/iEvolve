//! One bounded SDK session for discovery or an approved call.
use super::{
    CloudAccess, Local, Plan, Result,
    config::{Server, Source, host, identifier},
    error, failed,
};
use crate::terminal;
use ievolve_commands::Stdio;
use ievolve_mcp::{Operation, Response};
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

// Bound work during masking as well as the final encoded reply. A sequence
// of short private values can match the mask produced by a previous pass.
fn hide(
    value: &mut Value,
    values: &BTreeMap<String, String>,
    key: &SecretString,
    remaining: &mut usize,
) -> Option<()> {
    match value {
        Value::String(s) => {
            for secret in values.values().filter(|s| !s.is_empty()) {
                *s = s.replace(secret, "[masked]");
                if s.len() > *remaining {
                    return None;
                }
            }
            *s = redact(s, key);
            *remaining = remaining.checked_sub(s.len())?;
        }
        Value::Array(items) => {
            for v in items {
                hide(v, values, key, remaining)?;
            }
        }
        Value::Object(map) => {
            for (field, v) in map {
                // A rewritten field name could change the schema or collide
                // with another key. Reject the response if one is sensitive.
                if values.values().any(|s| !s.is_empty() && field.contains(s))
                    || redact(field, key) != *field
                {
                    return None;
                }
                hide(v, values, key, remaining)?;
            }
        }
        _ => {}
    }
    Some(())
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
        if !ievolve_commands::HAS_LINUX_BRIDGE && matches!(plan.server, Server::Local { .. }) {
            return Err(error("mcp_unavailable"));
        }
        let listing = matches!(op, Operation::List);
        let rejected = |cause: std::io::Error| {
            if listing && cause.kind() == std::io::ErrorKind::InvalidData {
                error("mcp_directory_limit")
            } else {
                failed(cause)
            }
        };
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
                        .map_err(|_| error("mcp_command_unavailable"))
                    })
                    .await
                    .map_err(failed)??;
                    ievolve_mcp::local(Local(pipe), op)
                        .await
                        .map_err(rejected)?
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
                        .map_err(rejected)?
                }
            };
            let mut limit = if listing {
                ievolve_mcp::DIRECTORY_BYTES
            } else {
                65536
            };
            hide(&mut result.data, &private, key, &mut limit).ok_or_else(|| {
                if listing {
                    error("mcp_directory_limit")
                } else {
                    error("mcp_result_limit")
                }
            })?;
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
        if !self.current_mcp(plan) {
            return Err(error("mcp_approval_required"));
        }
        definitions(reply.data)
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

// Redaction can expand a response. Apply both limits again to what we keep.
fn definitions(data: Value) -> Result<BTreeMap<String, Value>> {
    let Value::Array(items) = data else {
        return Err(failed(()));
    };
    let mut tools = BTreeMap::new();
    let mut bytes = 2;
    for tool in items {
        let size = serde_json::to_vec(&tool).map_err(failed)?.len();
        bytes += size + usize::from(!tools.is_empty());
        if size > ievolve_mcp::DEFINITION_BYTES || bytes > ievolve_mcp::DIRECTORY_BYTES {
            return Err(error("mcp_directory_limit"));
        }
        let name = tool["name"]
            .as_str()
            .filter(|s| identifier(s))
            .ok_or_else(|| error("invalid_mcp_definition"))?;
        if tools.insert(name.to_string(), tool).is_some() {
            return Err(error("invalid_mcp_definition"));
        }
    }
    Ok(tools)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn invalid_or_expanded_definitions_fail_as_a_unit() {
        let item = json!({"name":"one","description":"a".repeat(62000)});
        for items in [json!([item, item]), json!([item, {"name":"bad name"}])] {
            assert!(matches!(definitions(items),Err(e) if e.code == "invalid_mcp_definition"));
        }
        let large = (0..9)
            .map(|i| json!({"name":format!("t{i}"),"description":"a".repeat(62000)}))
            .collect::<Vec<_>>();
        assert!(
            matches!(definitions(Value::Array(large)), Err(e) if e.code == "mcp_directory_limit")
        );
        let mut data = json!([item]);
        let private = [("KEY".into(), "x".into())].into();
        data[0]["description"] = json!("x".repeat(62000));
        let mut limit = ievolve_mcp::DIRECTORY_BYTES;
        assert!(hide(&mut data, &private, &"".into(), &mut limit).is_some());
        assert!(matches!(definitions(data),Err(e) if e.code == "mcp_directory_limit"));
        let private = [("K1".into(), "x".into()), ("K2".into(), "a".into())].into();
        let mut limit = ievolve_mcp::DIRECTORY_BYTES;
        assert!(
            hide(
                &mut json!("x".repeat(62000)),
                &private,
                &"".into(),
                &mut limit
            )
            .is_none()
        );
        assert!(hide(&mut json!({"x":"public"}), &private, &"".into(), &mut limit).is_none());
    }
}
