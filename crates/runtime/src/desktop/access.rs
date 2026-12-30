//! Project skill modes and audited egress settings.
use super::{ActionResult, Desktop, Policy, SkillOrigin, Snapshot, Usage, client::refused};
use crate::Refusal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ProjectAccess {
    pub revision: String,
    pub policy: Policy,
    pub openai: bool,
    pub deepseek: bool,
    pub search: bool,
    pub fetch: bool,
    pub domains: Vec<String>,
    pub skills: Vec<ProjectSkill>,
    pub directory_bytes: u32,
    pub connections: Vec<Traffic>,
    pub log_available: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ProjectSkill {
    pub name: String,
    pub purpose: String,
    pub origin: SkillOrigin,
    pub path: String,
    pub bytes: Option<u32>,
    pub usage: Usage,
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Traffic {
    pub kind: String,
    pub domain: String,
    pub outcome: String,
    pub count: u32,
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum AccessChange {
    Skill {
        name: String,
        usage: Usage,
    },
    Local,
    Selected {
        openai: bool,
        search: bool,
        domains: Vec<String>,
    },
    Unrestricted,
    RevokeProvider,
    RevokeDomain {
        domain: String,
    },
}

type Result<T> = std::result::Result<T, Refusal>;
#[cfg(test)]
mod tests;
use super::{Sequence, client::reason};
use crate::{Connection, Level, Settings};
use ievolve_store::{consent::SkillMode, redact::redact};
use secrecy::SecretString;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

fn invalid() -> Refusal {
    refused("invalid_project_access")
}
fn failed<T>(_: T) -> Refusal {
    refused("permissions_unavailable")
}

fn count(rows: Vec<Connection>, key: &SecretString) -> Result<Vec<Traffic>> {
    let mut counts = BTreeMap::new();
    for row in rows {
        let item = (
            redact(&row.kind, key),
            redact(&row.domain, key),
            redact(&row.outcome, key),
        );
        let count = counts.entry(item).or_insert(0u32);
        *count = count.checked_add(1).ok_or_else(invalid)?;
    }
    Ok(counts
        .into_iter()
        .map(|((kind, domain, outcome), count)| Traffic {
            kind,
            domain,
            outcome,
            count,
        })
        .collect())
}

struct State {
    view: ProjectAccess,
    settings: Settings,
    modes: BTreeMap<String, SkillMode>,
}

impl Desktop {
    fn permissions(&self, path: &Path, project: &str, key: &SecretString) -> Result<State> {
        let settings = self.access.egress(path).map_err(failed)?;
        let memory = self.access.consent.memory_allowed(path).map_err(failed)?;
        let modes = self.access.consent.skill_modes(path).map_err(failed)?;
        let mut catalog = self.access.catalog(path);
        let mut skills = vec![];
        for skill in catalog.definitions() {
            let name = &skill.header.name;
            if redact(name, key) != *name {
                continue;
            }
            let usage = match modes.get(name).copied().unwrap_or_default() {
                SkillMode::Auto => Usage::Auto,
                SkillMode::Manual => Usage::Manual,
                SkillMode::Off => Usage::Off,
            };
            let origin = match skill.origin {
                ievolve_skills::Origin::Project => SkillOrigin::Project,
                ievolve_skills::Origin::User => SkillOrigin::User,
                ievolve_skills::Origin::Builtin => SkillOrigin::Builtin,
            };
            // Count the rendered reference. Never send skill bodies or scripts to the webview.
            let bytes = catalog.load(name).and_then(|s| u32::try_from(s.len()).ok());
            skills.push(ProjectSkill {
                name: name.clone(),
                usage,
                origin,
                bytes,
                path: redact(&skill.location, key),
                purpose: redact(&skill.header.description, key),
            });
        }
        catalog.retain(|name| modes.get(name).copied().unwrap_or_default() == SkillMode::Auto);
        let directory_bytes = catalog.introduction().map_or(0, |s| s.len() as u32);
        let policy = match settings.level {
            Level::Local => Policy::Local,
            Level::Selected => Policy::Listed,
            Level::Unrestricted => Policy::Any,
        };
        // Active sessions append connections independently of configuration. Those
        // events must never invalidate an otherwise current revocation.
        let revision = hex::encode(Sha256::digest(
            serde_json::to_vec(&(project, &settings, memory, &modes, &skills)).map_err(failed)?,
        ));
        let view = ProjectAccess {
            revision,
            policy,
            openai: settings.openai,
            deepseek: settings.deepseek,
            search: settings.search,
            fetch: settings.fetch,
            domains: settings.domains.iter().map(|s| redact(s, key)).collect(),
            skills,
            directory_bytes,
            connections: vec![],
            log_available: false,
        };
        Ok(State {
            view,
            settings,
            modes,
        })
    }

    pub fn project_access(&self, project: &str) -> Result<Snapshot<ProjectAccess>> {
        let path = self.access.recent_project(project).map_err(reason)?;
        let key = self.knowledge_key()?;
        let mut data = self.permissions(&path, project, &key)?.view;
        if let Ok(rows) = self.access.connections(&path) {
            data.connections = count(rows, &key)?;
            data.log_available = true;
        }
        Ok(Snapshot {
            seq: Sequence::try_from(0).map_err(refused)?,
            data,
        })
    }

    pub(super) fn manage_access(
        &self,
        project: &str,
        revision: &str,
        change: AccessChange,
    ) -> Result<ActionResult> {
        let _review = self.acquire_review(project)?;
        let path = self.access.recent_project(project).map_err(reason)?;
        let key = self.knowledge_key()?;
        let State {
            view,
            settings,
            modes,
        } = self.permissions(&path, project, &key)?;
        if view.revision != revision {
            return Ok(ActionResult::Stale);
        }
        if let AccessChange::Skill { name, usage } = change {
            if !view.skills.iter().any(|s| s.name == name) {
                return Err(invalid());
            }
            let mut next = modes.clone();
            match usage {
                Usage::Auto => {
                    next.remove(&name);
                }
                Usage::Manual => {
                    next.insert(name, SkillMode::Manual);
                }
                Usage::Off => {
                    next.insert(name, SkillMode::Off);
                }
            }
            self.access
                .consent
                .replace_skill_modes(&path, &modes, &next)
                .map_err(failed)?;
            return Ok(ActionResult::Done { session: None });
        }

        let (next, review) = policy(&settings, change)?;
        let dialog = self.tasks.prompts.dialog(
            &format!("knowledge-{project}"),
            "Project access",
            crate::Control::default(),
            false,
        );
        if review {
            let details = format!(
                "Project {path:?}\n{}\nNew policy {:?}",
                crate::egress_disclosure(&next),
                next
            );
            if redact(&details, &key) != details {
                return Err(invalid());
            }
            if !dialog
                .review("Replace outbound permissions for this project?", &details)
                .map_err(reason)?
            {
                return Err(refused("approval_declined"));
            }
            if self.access.recent_project(project).map_err(reason)? != path
                || self.permissions(&path, project, &key)?.view.revision != revision
            {
                return Ok(ActionResult::Stale);
            }
        }
        self.access
            .consent
            .replace_settings(&path, &settings, &next, review)
            .map_err(failed)?;
        if review && next.openai {
            let pending = self.access.older_memories(&path).map_err(reason)?;
            if pending > 0 {
                let eligible = |store: &ievolve_store::Store| -> Result<Vec<i64>> {
                    Ok(store
                        .entries()
                        .map_err(failed)?
                        .into_iter()
                        .filter(|e| e.sharing == "pending")
                        .map(|e| e.id)
                        .collect())
                };
                let ids = eligible(&self.access.project_store(&path).map_err(reason)?)?;
                if ids.len() != pending {
                    return Ok(ActionResult::Stale);
                }
                let details = format!(
                    "Project {path:?}\n{pending} older memory entries are eligible. Entry IDs {ids:?}. Declining keeps them local. Entries marked local-only stay local."
                );
                let yes = dialog
                    .review("Also share older project memory with OpenAI?", &details)
                    .map_err(reason)?;
                // Acquire the catalog only after the answer and keep the lease
                // between checking the reviewed IDs and updating their audience.
                let store = self.access.project_store(&path).map_err(reason)?;
                if self.access.egress(&path).map_err(failed)? != next
                    || !self.access.consent.memory_allowed(&path).map_err(failed)?
                    || eligible(&store)? != ids
                {
                    return Ok(ActionResult::Stale);
                }
                store.share_older(yes).map_err(failed)?;
            }
        }
        Ok(ActionResult::Done { session: None })
    }
}

fn policy(settings: &Settings, change: AccessChange) -> Result<(Settings, bool)> {
    use AccessChange::*;
    let mut next = settings.clone();
    match change {
        Local => return Ok((Settings::default(), false)),
        Unrestricted => {
            return Ok((
                Settings {
                    level: Level::Unrestricted,
                    ..Default::default()
                },
                true,
            ));
        }
        Selected {
            openai,
            search,
            domains,
        } => {
            if !openai && (search || (!settings.deepseek && domains.is_empty())) {
                return Err(invalid());
            }
            let domains = domains
                .iter()
                .map(|name| crate::domain(name).ok_or_else(invalid))
                .collect::<Result<BTreeSet<_>>>()?;
            return Ok((
                Settings {
                    level: Level::Selected,
                    openai,
                    deepseek: settings.deepseek,
                    search,
                    fetch: !domains.is_empty(),
                    domains,
                },
                true,
            ));
        }
        RevokeProvider if settings.openai => {
            next.openai = false;
            next.search = false;
        }
        RevokeDomain { domain } if next.domains.remove(&domain) => {
            next.fetch &= !next.domains.is_empty();
        }
        _ => return Err(invalid()),
    }
    if next.level == Level::Selected && !next.openai && !next.deepseek && next.domains.is_empty() {
        next.level = Level::Local;
    }
    Ok((next, false))
}
