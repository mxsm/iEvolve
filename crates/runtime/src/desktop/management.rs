//! Tools, project access, memory and pack views.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct McpTool {
    pub name: String,
    pub description: String,
    pub claimed: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub registered: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub read_only: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct McpService {
    pub id: String,
    pub name: String,
    pub location: String,
    pub tools: Vec<McpTool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum RepositoryState {
    Pending,
    Running,
    Disabled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct RepositoryService {
    pub name: String,
    pub source: String,
    pub command: String,
    pub requested: Vec<String>,
    pub granted: Vec<String>,
    pub state: RepositoryState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(type = "1 | 2 | 3 | 4"))]
pub struct ExecutorLevel(u8);

impl TryFrom<u8> for ExecutorLevel {
    type Error = &'static str;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            1..=4 => Ok(Self(value)),
            _ => Err("executor_level_out_of_range"),
        }
    }
}

impl From<ExecutorLevel> for u8 {
    fn from(level: ExecutorLevel) -> Self {
        level.0
    }
}

impl<'de> Deserialize<'de> for ExecutorLevel {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::try_from(u8::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ExecutorBudget {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub unknown: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Executor {
    pub id: String,
    pub name: String,
    pub status: String,
    pub version: String,
    pub work: String,
    pub environment: Vec<String>,
    pub permitted: String,
    pub excluded: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub note: Option<String>,
    pub level: ExecutorLevel,
    pub budgets: Vec<ExecutorBudget>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub update: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub tested: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub setup: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ToolsData {
    pub executors: Vec<Executor>,
    pub services: Vec<McpService>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub repository: Option<RepositoryService>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub available_service: Option<McpService>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub available_executor: Option<Executor>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum ToolsOperation {
    Approve {
        command: String,
        granted: Vec<String>,
    },
    Disable,
    Review,
    AddService,
    AddExecutor,
    Trial {
        name: String,
    },
    Upgrade {
        name: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum Usage {
    Auto,
    Manual,
    Off,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum Policy {
    Local,
    Listed,
    Any,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum SkillOrigin {
    Builtin,
    User,
    Project,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Skill {
    pub name: String,
    pub origin: SkillOrigin,
    pub tokens: u32,
    pub purpose: String,
    pub instructions: String,
    pub path: String,
    pub added: String,
    pub last: String,
    pub usage: Usage,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub script: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub wants: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum ConnectionStatus {
    Granted,
    Revoked,
    Blocked,
    Pending,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct BlockedHost {
    pub host: String,
    pub count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub agent_id: Option<String>,
    pub agent: String,
    pub destination: String,
    pub host: String,
    pub count: u32,
    pub status: ConnectionStatus,
    pub payload: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub vendor: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub session: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub blocked: Option<Vec<BlockedHost>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum AccessRuleKind {
    Ok,
    Ask,
    Bad,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct AccessRule {
    pub kind: AccessRuleKind,
    pub title: String,
    pub items: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct AccessData {
    pub skills: Vec<Skill>,
    pub directory_tokens: u32,
    pub policy: Policy,
    pub connections: Vec<Connection>,
    pub rules: Vec<AccessRule>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum AccessOperation {
    Usage {
        name: String,
        usage: Usage,
    },
    Create {
        name: String,
        purpose: String,
        instructions: String,
    },
    Policy {
        policy: Policy,
    },
    Permit {
        host: String,
        agent: String,
        allow: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct MemoryDraft {
    pub id: String,
    pub text: String,
    pub why: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum MemoryMark {
    You,
    Ok,
    Now,
    Write,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct MemoryHistoryItem {
    pub mark: MemoryMark,
    pub text: String,
    pub when: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct MemoryRecord {
    pub id: String,
    pub topic: String,
    pub text: String,
    pub source: String,
    pub pinned: bool,
    pub history: Vec<MemoryHistoryItem>,
    pub except: String,
    pub cues: Vec<String>,
    pub verify: String,
    pub external: bool,
    pub x: f64,
    pub y: f64,
    pub depth: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct MemoryData {
    pub project: String,
    pub projects: Vec<String>,
    pub records: Vec<MemoryRecord>,
    pub drafts: Vec<MemoryDraft>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(type = "true"))]
pub struct DeletionConfirmation(bool);

impl TryFrom<bool> for DeletionConfirmation {
    type Error = &'static str;

    fn try_from(confirmed: bool) -> Result<Self, Self::Error> {
        confirmed
            .then_some(Self(true))
            .ok_or("deletion_not_confirmed")
    }
}

impl<'de> Deserialize<'de> for DeletionConfirmation {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::try_from(bool::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum MemoryOperation {
    Project {
        project: String,
    },
    Edit {
        project: String,
        id: String,
        text: String,
    },
    Remember {
        project: String,
        id: String,
        text: String,
        #[serde(rename = "asSuggested", skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        as_suggested: Option<bool>,
    },
    Pin {
        project: String,
        id: String,
        pinned: bool,
    },
    Delete {
        project: String,
        id: String,
        confirmed: DeletionConfirmation,
    },
    Dismiss {
        project: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        id: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Pack {
    pub id: String,
    pub name: String,
    pub version: u32,
    pub description: String,
    pub when: String,
    pub limits: String,
    pub sources: Vec<String>,
    pub used: u32,
    pub overhead: f64,
    pub trials: Vec<(String, bool, bool)>,
    pub enabled: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json, to_value};

    #[test]
    fn memory_deletion_requires_explicit_confirmation_and_a_project() -> serde_json::Result<()> {
        let mut command = json!({"op": "delete", "id": "sample", "project": "store"});
        assert!(from_value::<MemoryOperation>(command.clone()).is_err());
        for invalid in [json!(false), json!(null), json!(1), json!("true")] {
            command["confirmed"] = invalid;
            assert!(from_value::<MemoryOperation>(command.clone()).is_err());
        }
        command["confirmed"] = json!(true);
        let operation: MemoryOperation = from_value(command.clone())?;
        assert_eq!(to_value(operation)?, command);
        assert!(
            from_value::<MemoryOperation>(
                json!({"op": "delete", "id": "sample", "confirmed": true})
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn executor_levels_are_integers_from_one_to_four() -> serde_json::Result<()> {
        for invalid in [json!(0), json!(5), json!(-1), json!(1.5), json!("1")] {
            assert!(from_value::<ExecutorLevel>(invalid).is_err());
        }
        for number in 1..=4 {
            let level: ExecutorLevel = from_value(json!(number))?;
            assert_eq!(to_value(level)?, number);
        }
        Ok(())
    }
}
