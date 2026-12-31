//! Data shared with the desktop client.
use serde::{Deserialize, Serialize};

mod access;
pub(crate) mod catalog;
mod client;
mod comparison;
mod composer;
mod conversation;
mod equipment;
mod knowledge;
mod lines;
pub(crate) use lines::displayed;
mod management;
mod monitor;
mod native;
mod pages;
mod preferences;
mod preview;
mod problems;
mod programs;
mod prompts;
mod session;
mod settings;
mod updates;
pub use access::*;
pub use catalog::{Activity, Catalog, CatalogProject, CatalogSession};
pub use client::Desktop;
pub use comparison::*;
pub use composer::*;
pub use conversation::tray::{Notification, TaskEvent, TrayTask};
pub use equipment::*;
pub use knowledge::*;
pub use management::*;
pub use monitor::*;
pub use native::*;
mod onboarding;
pub use onboarding::*;
pub use pages::SessionPages;
pub use preferences::*;
pub use preview::*;
pub(crate) use prompts::Dialog;
pub use prompts::Prompts;
pub use session::*;
pub use settings::*;
pub use updates::*;

#[cfg(test)]
mod bindings;

#[cfg(test)]
pub(crate) fn test_client(base: &std::path::Path) -> crate::CloudAccess {
    crate::CloudAccess {
        bundled_skills: &[],
        selection: None,
        folder: None,
        lease: None,
        consent: std::sync::Arc::new(ievolve_store::consent::ConsentStore::new(
            base.join("state"),
        )),
        credentials: crate::access::test_credentials(),
        web_download: |_, _| panic!("desktop reader opened a network connection"),
        endpoint: String::new(),
        toolset: Default::default(),
    }
}

mod cursor {
    use super::*;

    /// A session cursor that can cross the JavaScript boundary without rounding.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(type = "number"))]
    pub struct Sequence(u64);

    impl<'de> Deserialize<'de> for Sequence {
        fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            Self::try_from(u64::deserialize(deserializer)?).map_err(serde::de::Error::custom)
        }
    }

    impl TryFrom<u64> for Sequence {
        type Error = &'static str;

        fn try_from(value: u64) -> Result<Self, Self::Error> {
            if value >= (1_u64 << 53) {
                return Err("sequence_out_of_range");
            }
            Ok(Self(value))
        }
    }

    impl From<Sequence> for u64 {
        fn from(value: Sequence) -> u64 {
            value.0
        }
    }
}

pub use cursor::Sequence;

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Snapshot<T> {
    pub seq: Sequence,
    pub data: T,
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SessionEvent {
    Changed { seq: Sequence, id: String },
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Page<T> {
    pub rows: Vec<T>,
    pub offset: u32,
    pub total: u32,
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ActionResult {
    Done {
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        session: Option<String>,
    },
    Refused {
        reason: crate::Refusal,
    },
    Stale,
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Action {
    ForgetProject {
        id: String,
    },
    Setup(SetupOperation),
    Updates {
        project: String,
        op: UpdateStep,
    },
    ChooseProject {},
    NativeConnection(ConnectionChange),
    CompleteNativeSetup(CompleteNativeSetup),
    ReviewFiles {
        revision: String,
        project: String,
        #[serde(rename = "setDefault")]
        #[cfg_attr(test, ts(rename = "setDefault"))]
        set_default: bool,
    },
    FinishSetup {
        revision: String,
        project: Option<String>,
        #[serde(rename = "readOnly")]
        #[cfg_attr(test, ts(rename = "readOnly"))]
        read_only: bool,
        #[serde(rename = "setDefault", skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional, rename = "setDefault"))]
        set_default: Option<bool>,
    },
    Settings(SettingsOperation),
    OpenPreview {
        project: String,
        port: u16,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        #[serde(rename = "sourceSession")]
        #[cfg_attr(test, ts(rename = "sourceSession"))]
        source_session: Option<String>,
    },
    CitePreview {
        id: String,
        revision: String,
        text: String,
    },
    Configure {
        revision: String,
        values: UserPreferences,
    },
    ProjectSetting {
        project: String,
        revision: String,
        change: ProjectSetting,
    },
    Error(ErrorOperation),
    TakeOver {
        id: String,
        after: Sequence,
        mode: GrantMode,
    },
    RecoverTask {
        id: String,
        after: Sequence,
        choice: TaskRemedy,
    },
    Memory(MemoryOperation),
    ManageKnowledge {
        project: String,
        revision: String,
        change: KnowledgeChange,
    },
    ManageTools {
        project: String,
        revision: String,
        change: ToolChange,
    },
    Tools(ToolsOperation),
    ManageAccess {
        project: String,
        revision: String,
        change: AccessChange,
    },
    Access(AccessOperation),
    Pack {
        name: String,
        enabled: bool,
    },
    Extra {
        decision: DeliveryDecision,
    },
    Choose {
        who: String,
    },
    Compare {
        project: String,
        text: String,
        executors: Vec<ExecutorId>,
        selection: Selection,
    },
    SelectResult {
        project: String,
        run: String,
        who: ExecutorId,
    },
    EndComparison {
        project: String,
        run: String,
    },
    Comment {
        id: String,
        file: u32,
        line: u32,
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        token: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        scene: Option<String>,
    },
    MapChange {
        id: String,
        file: u32,
        token: String,
        criterion: Option<u32>,
    },
    Resolve {
        id: String,
        choice: u32,
    },
    Start {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        pasted: Option<bool>,
        #[serde(rename = "modelChoice", skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(rename = "modelChoice", optional))]
        model_choice: Option<ModelChoice>,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        plan: Option<bool>,
        project: String,
        who: ExecutorId,
        mode: GrantMode,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        selection: Option<Selection>,
    },
    Message {
        id: String,
        text: String,
        queue: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        pasted: Option<bool>,
        #[serde(rename = "modelChoice", skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(rename = "modelChoice", optional))]
        model_choice: Option<ModelChoice>,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        after: Option<Sequence>,
    },
    Undo {
        id: String,
        message: u32,
        after: Sequence,
    },
    Queue {
        id: String,
        send: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        token: Option<String>,
    },
    Interrupt {
        id: String,
    },
    PauseRun {
        id: String,
        token: String,
    },
    ResumeRun {
        id: String,
        token: String,
    },
    SkipMemory {
        id: String,
        index: u32,
    },
    Answer {
        id: String,
        request: String,
        digest: String,
        text: Option<String>,
    },
    Proceed {
        id: String,
        after: Sequence,
    },
    Approve {
        id: String,
        request: String,
        digest: String,
        allow: bool,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub revision: String,
    pub omit: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct ModelChoice {
    pub model: String,
    pub effort: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct HomeArgs {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub model_choice: Option<ModelChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub who: Option<ExecutorId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub mode: Option<GrantMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub text: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct SessionArgs {
    pub id: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PageArgs {
    pub id: String,
    pub offset: u32,
    pub limit: u32,
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum FileVersion {
    Before,
    After,
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct DiffArgs {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub source: Option<FileVersion>,
    #[serde(flatten)]
    pub page: PageArgs,
    pub file: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub token: Option<String>,
}

/// Map each view to its request and response for the generic UI client.
#[cfg(test)]
#[derive(ts_rs::TS)]
pub struct Views {
    pub settings: ((), SettingsData),
    pub preferences: ((), SharedPreferences),
    pub tray: ((), Vec<TrayTask>),
    #[cfg_attr(test, ts(rename = "previewPick"))]
    pub preview_pick: (KnowledgeArgs, Option<PreviewElement>),
    #[cfg_attr(test, ts(rename = "userData"))]
    pub user_data: ((), UserData),
    #[cfg_attr(test, ts(rename = "projectSettings"))]
    pub project_settings: (KnowledgeArgs, ProjectSettings),
    #[cfg_attr(test, ts(rename = "nativeConnections"))]
    pub native_connections: (KnowledgeArgs, NativeConnections),
    pub setup: ((), SetupData),
    pub updates: (KnowledgeArgs, UpdateView),
    pub errors: ((), ErrorData),
    pub packs: ((), Vec<Pack>),
    pub memory: ((), MemoryData),
    pub knowledge: (KnowledgeArgs, ProjectKnowledge),
    #[cfg_attr(test, ts(rename = "knowledgeReview"))]
    pub knowledge_review: (KnowledgeArgs, Option<ApprovalRequest>),
    pub equipment: (KnowledgeArgs, Equipment),
    pub tools: ((), ToolsData),
    #[cfg_attr(test, ts(rename = "projectAccess"))]
    pub project_access: (KnowledgeArgs, ProjectAccess),
    pub access: ((), AccessData),
    pub overview: ((), Overview),
    pub delivery: ((), Delivery),
    pub evidence: (SessionArgs, DeliveryEvidence),
    pub compare: ((), Comparison),
    pub comparison: (ComparisonArgs, ComparisonView),
    pub composer: (ComposerArgs, ComposerInfo),
    pub home: (HomeArgs, Preflight),
    pub projects: ((), Vec<Project>),
    pub session: (SessionArgs, SessionView),
    pub diff: (DiffArgs, Page<DiffLine>),
    pub output: (PageArgs, Page<String>),
    pub log: (PageArgs, Page<LogLine>),
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json, to_value};

    #[test]
    fn desktop_actions_preserve_discriminators_and_refusal_parameters() -> serde_json::Result<()> {
        for wire in [
            json!({"type":"memory","op":"remember","project":"shop","id":"draft","text":"check","asSuggested":true}),
            json!({"type":"tools","op":"addService"}),
            json!({"type":"settings","op":"preference","key":"checkTests","value":false}),
            json!({"type":"approve","id":"trial","request":"r1","digest":"sha","allow":false}),
        ] {
            assert_eq!(to_value(from_value::<Action>(wire.clone())?)?, wire);
        }
        assert!(
            from_value::<Action>(json!({
                "type":"approve","id":"trial","request":"r1","allow":true
            }))
            .is_err()
        );
        let wire = json!({"kind":"refused", "reason":{
            "code":"new_code", "details":{"after":u64::MAX.to_string()}
        }});
        assert_eq!(to_value(from_value::<ActionResult>(wire.clone())?)?, wire);
        Ok(())
    }

    #[test]
    fn desktop_cursors_never_round() -> Result<(), Box<dyn std::error::Error>> {
        let maximum = (1u64 << 53) - 1;
        let snapshot: Snapshot<String> =
            serde_json::from_value(serde_json::json!({"seq": maximum, "data":"ok"}))?;
        assert_eq!(serde_json::to_value(snapshot)?["seq"], maximum);
        assert_eq!(u64::from(Sequence::try_from(maximum)?), maximum);
        for invalid in [maximum + 1, maximum + 2, u64::MAX] {
            assert_eq!(Sequence::try_from(invalid), Err("sequence_out_of_range"));
            assert!(
                serde_json::from_value::<SessionEvent>(serde_json::json!({
                    "kind": "changed", "seq": invalid, "id": "s"
                }))
                .is_err()
            );
        }
        Ok(())
    }
}
