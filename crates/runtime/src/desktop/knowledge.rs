//! A registered project and one revision bind every management decision.
use super::{ActionResult, ApprovalRequest, Desktop, Snapshot, client::refused};
use crate::Refusal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct KnowledgeArgs {
    pub project: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ProjectKnowledge {
    pub revision: String,
    pub memories: Vec<ProjectMemory>,
    pub proposals: Vec<MemoryProposal>,
    pub packs: Vec<ProjectPack>,
    pub learning: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ProjectMemory {
    pub id: String,
    pub topic: String,
    pub scope: String,
    pub text: String,
    pub cues: Vec<String>,
    pub status: String,
    pub pinned: bool,
    pub local: bool,
    pub rank: Option<u32>,
    pub source: String,
    pub details: String,
    pub evidence: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub sessions: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct MemoryProposal {
    pub id: String,
    pub summary: String,
    pub text: String,
    pub evidence: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub sessions: Option<Vec<String>>,
    pub editable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PackComparison {
    pub observed: u32,
    pub planned: u32,
    pub baseline: u32,
    pub candidate: u32,
    pub behavior: PackBehavior,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum PackBehavior {
    Verified,
    Failed,
    Insufficient,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PackProgress {
    pub triggered: u32,
    pub required: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ProjectPack {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub comparison: Option<PackComparison>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub trial: Option<PackProgress>,
    pub id: String,
    pub title: String,
    pub version: u32,
    pub stage: String,
    pub selected: bool,
    pub proven: bool,
    pub skill: String,
    pub policy: String,
    pub checks: String,
    pub origin: String,
    pub evaluation: String,
    pub review: Option<PackStep>,
    pub rejectable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum PackStep {
    Trial,
    Activate,
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "op", rename_all = "camelCase")]
#[serde(deny_unknown_fields)]
pub enum KnowledgeChange {
    Correct {
        id: String,
        text: String,
    },
    Pin {
        id: String,
        pinned: bool,
    },
    Local {
        id: String,
    },
    Confirm {
        id: String,
    },
    Delete {
        id: String,
    },
    AcceptProposal {
        id: String,
        text: Option<String>,
    },
    IgnoreProposal {
        id: String,
    },
    ReviewPack {
        id: String,
        version: u32,
        step: PackStep,
    },
    RejectPack {
        id: String,
        version: u32,
        reason: String,
    },
    DisablePack {
        id: String,
        version: u32,
    },
}

type Result<T> = std::result::Result<T, Refusal>;

#[cfg(test)]
mod tests;

use super::{Sequence, SessionItem, client::reason, prompts::Dialog};
use crate::{Control, memory::store_error};
use ievolve_store::{
    Store, StoreError,
    credentials::CredentialError,
    memory::{Audience, Recall},
    redact::redact,
};
use secrecy::SecretString;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

fn memory_error(e: StoreError) -> Refusal {
    reason(store_error(e))
}
fn unavailable() -> Refusal {
    refused("operation_unavailable")
}
fn invalid() -> Refusal {
    refused("invalid_preview")
}

pub(super) struct Review<'a>(&'a Desktop, &'a str);
impl Drop for Review<'_> {
    fn drop(&mut self) {
        if let Ok(mut pending) = self.0.tasks.reviews.lock() {
            pending.remove(self.1);
        }
    }
}

#[derive(Default)]
struct Sources {
    evidence: Vec<ievolve_store::evidence::Evidence>,
    routes: BTreeMap<i64, String>,
}

impl Sources {
    fn load(store: &Store, root: &Path, project: &str, key: &SecretString) -> Result<Self> {
        let evidence = store.evidence(None).map_err(memory_error)?;
        // The journal catalog, not evidence text, decides which sources can be opened.
        let listed: BTreeSet<_> = Store::listed_sessions(root)
            .map_err(memory_error)?
            .into_iter()
            .map(|row| row.id)
            .collect();
        let mut routes = BTreeMap::new();
        for item in &evidence {
            if listed.contains(&item.session) {
                let route = format!("{project}-{}", item.session);
                if super::client::route(&route).is_ok() && redact(&route, key) == route {
                    routes.insert(item.id, route);
                }
            }
        }
        Ok(Self { evidence, routes })
    }

    fn linked(&self, ids: impl Iterator<Item = i64>) -> Option<Vec<String>> {
        let unique = ids
            .filter_map(|id| self.routes.get(&id))
            .cloned()
            .collect::<BTreeSet<_>>();
        (!unique.is_empty()).then(|| unique.into_iter().collect())
    }
}

fn memories(
    store: &Store,
    entries: Vec<ievolve_store::memory::Entry>,
    sources: &Sources,
    key: &SecretString,
) -> Result<Vec<ProjectMemory>> {
    let rank = store
        .recall("", Audience::Local, Recall::Start, &[])
        .map_err(memory_error)?;
    entries
        .into_iter()
        .map(|entry| {
            let mask = |text: &str| redact(text, key);
            let details = serde_json::to_string_pretty(&entry.details).map_err(|_| invalid())?;
            Ok(ProjectMemory {
                id: entry.id.to_string(),
                topic: mask(&entry.draft.topic),
                scope: mask(&entry.draft.scope),
                text: mask(&entry.draft.text),
                cues: entry.draft.cues.iter().map(|s| mask(s)).collect(),
                local: entry.sharing != "allowed",
                status: entry.status,
                pinned: entry.pinned,
                rank: rank
                    .iter()
                    .position(|e| e.id == entry.id)
                    .map(|i| i as u32 + 1),
                source: mask(&format!(
                    "{} · {} · {}{}",
                    entry.source,
                    entry.known,
                    entry.created,
                    entry
                        .replaces
                        .map(|id| format!(" ← #{id}"))
                        .unwrap_or_default()
                )),
                details: mask(&details),
                sessions: sources.linked(entry.evidence.iter().copied()),
                evidence: sources
                    .evidence
                    .iter()
                    .filter(|item| entry.evidence.contains(&item.id))
                    .map(|item| {
                        mask(&format!(
                            "#{} · {} · {:?}\n{}",
                            item.id, item.source, item.kind, item.text
                        ))
                    })
                    .collect(),
            })
        })
        .collect()
}

#[cfg(feature = "learning")]
fn proposals(
    items: Vec<ievolve_store::consolidation::Candidate>,
    sources: &Sources,
    key: &SecretString,
) -> Vec<MemoryProposal> {
    use ievolve_store::consolidation::Action;
    items
        .into_iter()
        .map(|item| {
            let p = item.proposal;
            MemoryProposal {
                id: item.id.to_string(),
                editable: matches!(p.action, Action::Add | Action::Merge),
                summary: redact(
                    &format!(
                        "#{} · {:?} {:?} · {} · {} · {:?}",
                        item.batch, p.action, p.targets, p.draft.topic, p.draft.scope, p.draft.cues
                    ),
                    key,
                ),
                text: redact(&p.draft.text, key),
                sessions: sources.linked(p.quotes.iter().map(|q| q.id)),
                evidence: p
                    .quotes
                    .iter()
                    .map(|q| redact(&format!("#{} · {}", q.id, q.quote), key))
                    .collect(),
            }
        })
        .collect()
}

impl Desktop {
    pub(super) fn acquire_review<'a>(&'a self, project: &'a str) -> Result<Review<'a>> {
        if !self
            .tasks
            .reviews
            .lock()
            .map_err(|_| invalid())?
            .insert(project.into())
        {
            return Err(refused("session_busy"));
        }
        Ok(Review(self, project))
    }

    pub(super) fn knowledge_key(&self) -> Result<SecretString> {
        match self.access.credentials.redaction_key() {
            Ok(key) => Ok(key),
            Err(CredentialError::Missing) => Ok("".into()),
            Err(_) => Err(refused("credential_unavailable")),
        }
    }

    pub fn knowledge(&self, project: &str) -> Result<Snapshot<ProjectKnowledge>> {
        let path = self.access.recent_project(project).map_err(reason)?;
        let mut view = ProjectKnowledge {
            revision: String::new(),
            memories: vec![],
            proposals: vec![],
            packs: vec![],
            learning: cfg!(feature = "learning"),
        };
        if let Some(root) = self
            .access
            .consent
            .existing_state_root(&path)
            .map_err(|_| invalid())?
            && root.join("state.db").try_exists().map_err(|_| invalid())?
        {
            let key = self.knowledge_key()?;
            let store = self.access.project_store(&path).map_err(reason)?;
            let entries = store.entries().map_err(memory_error)?;
            crate::memory::check::recheck(&path, &store, &entries).map_err(reason)?;
            let entries = store.entries().map_err(memory_error)?;
            let linked = entries.iter().any(|e| !e.evidence.is_empty());
            #[cfg(feature = "learning")]
            let items = store.candidates().map_err(memory_error)?;
            #[cfg(feature = "learning")]
            let linked = linked || items.iter().any(|item| !item.proposal.quotes.is_empty());
            let sources = if linked {
                Sources::load(&store, &root, project, &key)?
            } else {
                Sources::default()
            };
            view.memories = memories(&store, entries, &sources, &key)?;
            #[cfg(feature = "learning")]
            {
                view.proposals = proposals(items, &sources, &key);
                view.packs = self.access.desktop_packs(&store, &key).map_err(refused)?;
            }
        }
        let bytes = serde_json::to_vec(&(project, &view)).map_err(|_| invalid())?;
        view.revision = hex::encode(Sha256::digest(bytes));
        self.access.recent_project(project).map_err(reason)?;
        Ok(Snapshot {
            seq: Sequence::try_from(0).map_err(refused)?,
            data: view,
        })
    }

    pub fn knowledge_review(&self, project: &str) -> Result<Snapshot<Option<ApprovalRequest>>> {
        self.access.recent_project(project).map_err(reason)?;
        let data = match self.tasks.prompts.current(&format!("knowledge-{project}")) {
            Some(SessionItem::Approval { request }) => Some(request),
            _ => None,
        };
        Ok(Snapshot {
            seq: Sequence::try_from(0).map_err(refused)?,
            data,
        })
    }

    pub(super) fn manage_knowledge(
        &self,
        project: &str,
        revision: &str,
        change: KnowledgeChange,
    ) -> Result<ActionResult> {
        let path = self.access.recent_project(project).map_err(reason)?;
        let _review = self.acquire_review(project)?;
        let snapshot = self.knowledge(project)?.data;
        if snapshot.revision != revision {
            return Ok(ActionResult::Stale);
        }
        let dialog = |title: &str| {
            self.tasks.prompts.dialog(
                &format!("knowledge-{project}"),
                title,
                Control::default(),
                false,
            )
        };
        #[cfg(not(feature = "learning"))]
        self.memory_change(&path, &snapshot, change, &dialog("Delete project memory"))?;
        #[cfg(feature = "learning")]
        use KnowledgeChange::*;
        #[cfg(feature = "learning")]
        match change {
            ReviewPack { id, version, step } => {
                let row = snapshot
                    .packs
                    .iter()
                    .find(|r| r.id == id && r.version == version && r.review == Some(step))
                    .ok_or_else(unavailable)?;
                let title = if row.proven {
                    "Pack review"
                } else {
                    "Pack review · Benefit unproven"
                };
                self.access
                    .desktop_pack_decision(&path, row, step, &dialog(title), &self.knowledge_key()?)
                    .map_err(refused)?;
            }
            DisablePack { id, version } => {
                if !snapshot
                    .packs
                    .iter()
                    .any(|r| r.id == id && r.version == version && r.selected)
                {
                    return Ok(ActionResult::Stale);
                }
                // Hold the catalog between matching the displayed version
                // and disabling it. Another controller can change selection.
                let store = self.access.project_store(&path).map_err(reason)?;
                if !store
                    .active_packs()
                    .map_err(memory_error)?
                    .iter()
                    .any(|v| v.id == id && v.version == version)
                {
                    return Ok(ActionResult::Stale);
                }
                store
                    .disable_pack(&id)
                    .map_err(|_| refused("pack_review_changed"))?;
            }
            RejectPack {
                id,
                version,
                reason,
            } => {
                if !snapshot
                    .packs
                    .iter()
                    .any(|r| r.id == id && r.version == version && r.rejectable)
                {
                    return Ok(ActionResult::Stale);
                }
                self.access
                    .reject_pack_version(&path, &id, version, &reason)
                    .map_err(|_| refused("pack_review_changed"))?;
            }
            AcceptProposal { id, text } => {
                let proposal = snapshot
                    .proposals
                    .iter()
                    .find(|p| p.id == id)
                    .ok_or_else(unavailable)?;
                let line = match text {
                    Some(body) if proposal.editable => {
                        format!("/memory edit-proposal {id} --confirm {body}")
                    }
                    Some(_) => return Err(unavailable()),
                    None => format!("/memory confirm-proposal {id}"),
                };
                self.access.memory_command(&path, &line).map_err(reason)?;
            }
            IgnoreProposal { id } => {
                if !snapshot.proposals.iter().any(|p| p.id == id) {
                    return Err(unavailable());
                }
                self.access
                    .memory_command(&path, &format!("/memory ignore-proposal {id}"))
                    .map_err(reason)?;
            }
            action => {
                self.memory_change(&path, &snapshot, action, &dialog("Delete project memory"))?
            }
        }
        Ok(ActionResult::Done { session: None })
    }

    fn memory_change(
        &self,
        path: &Path,
        snapshot: &ProjectKnowledge,
        change: KnowledgeChange,
        dialog: &Dialog,
    ) -> Result<()> {
        use KnowledgeChange::*;
        let id = match &change {
            Correct { id, .. } | Pin { id, .. } | Confirm { id } | Delete { id } | Local { id } => {
                id
            }
            _ => return Err(unavailable()),
        };
        let entry = snapshot
            .memories
            .iter()
            .find(|row| &row.id == id)
            .ok_or_else(unavailable)?;
        let token = entry.id.as_str();
        let command = match change {
            Correct { text, .. } if entry.status != "retired" && !text.trim().is_empty() => {
                format!("/memory correct {token} {text}")
            }
            Pin { pinned, .. } if entry.status == "active" => {
                format!("/memory {} {token}", if pinned { "pin" } else { "unpin" })
            }
            Local { .. } => format!("/memory local {token}"),
            Confirm { .. } if matches!(entry.status.as_str(), "candidate" | "conflict") => {
                format!("/memory confirm {token}")
            }
            Delete { .. } => format!("/memory delete {token}"),
            _ => return Err(unavailable()),
        };
        let result = self.access.memory_command(path, &command).map_err(reason)?;
        if let Some(plan) = result.deletion {
            let details = format!(
                "Project {path:?}\n{}\nUnconfirmed notes will be kept.",
                result.lines.join("\n")
            );
            if redact(&details, &self.knowledge_key()?) != details {
                return Err(invalid());
            }
            if !dialog
                .review(
                    "Permanently delete the listed memory and linked records?",
                    &details,
                )
                .map_err(reason)?
            {
                return Err(refused("approval_declined"));
            }
            self.access
                .forget_memory(path, &plan, false)
                .map_err(reason)?;
        }
        Ok(())
    }
}
