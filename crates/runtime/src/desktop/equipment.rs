//! Executor readiness and project MCP policy. A view never starts a server.
use super::{ActionResult, Desktop, ExecutorChoice, ExecutorId, Snapshot, client::refused};
use crate::Refusal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Equipment {
    pub revision: String,
    pub executors: Vec<ExecutorChoice>,
    pub model: String,
    pub local: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub trial: Option<NativeTrial>,
    pub exercise: String,
    pub servers: Vec<ProjectService>,
    pub writable: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct NativeTrial {
    pub host: Option<String>,
    pub seconds: u32,
    pub turns: u32,
    pub tokens: u32,
    pub max_micros: u32,
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ProjectService {
    pub name: String,
    pub command: String,
    pub requested: Vec<String>,
    pub selected: Vec<String>,
    pub status: McpState,
    pub granted: bool,
    pub discovered: bool,
    pub tools: Vec<McpEntry>,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum McpState {
    Pending,
    Approved,
    Unsupported,
    Blocked,
    Removed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct McpEntry {
    pub name: String,
    pub hints: Vec<String>,
    pub effect: Option<String>,
    pub seconds: u32,
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum ToolChange {
    RegisterLocal {
        name: String,
        command: String,
        args: Vec<String>,
        env: Vec<String>,
    },
    RegisterRemote {
        name: String,
        url: String,
    },
    ReviewServer {
        name: String,
        env: Vec<String>,
    },
    Discover {
        name: String,
    },
    Rule {
        name: String,
        tool: String,
        effect: String,
        seconds: u32,
    },
    Revoke {
        name: String,
    },
    Trial {
        who: ExecutorId,
    },
}

type Result<T> = std::result::Result<T, Refusal>;

#[cfg(test)]
mod tests;

use super::{Dialog, GrantMode, HomeArgs, Selection, Sequence, client::reason};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

type Discovered = BTreeMap<(PathBuf, String), (String, Vec<McpEntry>)>;
#[derive(Default, Clone)]
pub(crate) struct Discoveries(pub(crate) Arc<Mutex<Discovered>>);

const EXERCISE: &str = "Inspect the project root without changing files. Name one visible file. Do not run commands or use the network.";

impl Desktop {
    fn native_ready(&self, p: &Path) -> Result<()> {
        self.access
            .check_native(p, &self.access.selection.clone().unwrap_or_default())
            .map_err(reason)?;
        self.tasks.prerequisites(&self.access, p, false)
    }

    pub fn equipment(&self, project: &str) -> Result<Snapshot<Equipment>> {
        let path = self.access.recent_project(project).map_err(reason)?;
        let (servers, writable, policy) = self
            .access
            .desktop_servers(&path, &self.knowledge_key()?, &self.tasks.discoveries)
            .map_err(reason)?;
        let mut executors = self.programs(&path, ExecutorId::All, false).options;
        if let Some(native) = executors
            .iter_mut()
            .find(|item| item.id == ExecutorId::Native)
        {
            native.reason = self.native_ready(&path).err().map(|e| e.code);
        }
        let model = self.access.selection.clone().unwrap_or_default();
        // Include the cap and the provider in the reviewed revision. A trial must
        // not silently use a higher limit than the one shown on this device.
        let budget = self.tasks.capped_limits(crate::DEFAULT_LIMITS);
        let number = |n: u64| u32::try_from(n).map_err(|_| refused("invalid_preview"));
        let trial = match model.provider() {
            Ok(provider) => Some(NativeTrial {
                host: provider.map(|p| p.host().to_owned()),
                turns: budget.turns,
                seconds: number(budget.seconds)?,
                tokens: number(budget.tokens)?,
                max_micros: number(budget.usd_micros)?,
            }),
            Err(_) => None,
        };
        let mut data = Equipment {
            trial,
            revision: String::new(),
            servers,
            writable,
            executors,
            exercise: EXERCISE.into(),
            local: model.local(),
            model: model.model,
        };
        let bytes = serde_json::to_vec(&(project, policy, &data))
            .map_err(|_| refused("invalid_preview"))?;
        data.revision = hex::encode(Sha256::digest(bytes));
        Ok(Snapshot {
            seq: Sequence::try_from(0).map_err(refused)?,
            data,
        })
    }

    pub(super) fn manage_tools(
        &self,
        project: &str,
        revision: &str,
        change: ToolChange,
    ) -> Result<ActionResult> {
        let _review = self.acquire_review(project)?;
        let path = self.access.recent_project(project).map_err(reason)?;
        let view = self.equipment(project)?.data;
        if view.revision != revision {
            return Ok(ActionResult::Stale);
        }
        let review = |title: &str| {
            self.tasks.prompts.dialog(
                &format!("knowledge-{project}"),
                title,
                crate::Control::default(),
                false,
            )
        };
        if let ToolChange::Trial { who } = change {
            if !view
                .executors
                .iter()
                .any(|e| e.id == who && e.reason.is_none())
            {
                return Err(refused("operation_unavailable"));
            }
            return self.exercise(project, who, &review("Executor exercise"));
        }
        let dialog = review("Project MCP settings");
        let key = self.knowledge_key()?;
        let decision = self
            .access
            .mcp_decision(&path, change, &view, &key)
            .map_err(reason)?;
        if let Some((question, details)) = decision.review() {
            if !dialog.review(question, details).map_err(reason)? {
                return Err(refused("approval_declined"));
            }
            if self.equipment(project)?.data.revision != revision {
                return Ok(ActionResult::Stale);
            }
        }
        self.access
            .apply_mcp(&path, decision, &key, &self.tasks.discoveries)
            .map_err(reason)?;
        Ok(ActionResult::Done { session: None })
    }

    fn exercise(&self, project: &str, who: ExecutorId, review: &Dialog) -> Result<ActionResult> {
        let ask = who != ExecutorId::Native;
        let view = self
            .home(HomeArgs {
                model_choice: None,
                project: Some(project.into()),
                who: Some(who),
                text: Some(EXERCISE.into()),
                mode: Some(if ask {
                    GrantMode::Each
                } else {
                    GrantMode::Read
                }),
            })?
            .data;
        let selection = Selection {
            revision: view
                .revision
                .ok_or_else(|| refused("operation_unavailable"))?,
            omit: view
                .carried
                .iter()
                .filter_map(|c| c.choice.clone())
                .chain(view.criteria.iter().filter_map(|c| c.choice.clone()))
                .collect(),
        };
        let project_path = self.access.recent_project(project).map_err(reason)?;
        let limits = if ask {
            "Disposable copy. Launch and publication require separate decisions. 180 s worker limit. Codex may incur charges without a currency cap. DSH and Pi use the local model."
        } else {
            "Read-only session. The selected model receives the task and requested project context. Standard session limits and model charges apply."
        };
        let details = format!(
            "Project {project_path:?}\nExecutor {} · {}\n{EXERCISE}\n{limits}\nOptional memory, pack context and personal checks omitted.",
            who.key(),
            view.model.unwrap_or_default()
        );
        if ievolve_store::redact::redact(&details, &self.knowledge_key()?) != details {
            return Err(refused("invalid_preview"));
        }
        if !review
            .review("Start this exercise?", &details)
            .map_err(reason)?
        {
            return Err(refused("approval_declined"));
        }
        self.start(
            project.into(),
            crate::Submission {
                text: EXERCISE.into(),
                pasted: false,
            },
            selection,
            false,
            ask,
            who,
        )
    }
}
