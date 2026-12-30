use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::{BoxFut, Usage};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Effect {
    Read(PathBuf),
    Write(PathBuf),
    Execute { program: String, args: Vec<String> },
    Connect { host: String, port: u16 },
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RetrySafety {
    Repeatable,
    CheckFirst,
}

#[derive(Debug)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Box<RawValue>,
    pub retry: RetrySafety,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolCall {
    pub call_id: String,
    pub name: String,
    pub arguments: Box<RawValue>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolOutput {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    pub output: String,
}

impl ToolOutput {
    /// A host pause discards a pending action. This is not a retry request.
    pub fn skipped_for_pause() -> Self {
        Self {
            ok: false,
            image: None,
            output: r#"{"status":"skipped_paused","message":"The user paused before this action. It did not run. Do not replay it automatically."}"#.into(),
        }
    }
}

/// Inspect effects before requesting authorization. Run only the authorized call.
pub trait Tool: Send + Sync {
    fn spec(&self) -> &ToolSpec;
    fn effects(&self, call: &ToolCall) -> Result<Vec<Effect>, RunError>;

    /// Opt in only for validated, independent text reads with no approval,
    /// hooks or other ordering requirements. Wrappers default to a barrier.
    fn independent_read(&self, _effects: &[Effect]) -> bool {
        false
    }
    fn run<'a>(&'a self, call: &'a ToolCall) -> BoxFut<'a, Result<ToolOutput, RunError>>;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunSpec {
    pub run_id: String,
    pub workspace: PathBuf,
    pub goal: String,
    pub resume: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    Steer(String),
    Approve { request: String, allow: bool },
    Cancel,
}

/// A command is source text for one interpreter. The original journal and
/// project file format predate the native Windows backend and always meant sh.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CheckShell {
    #[default]
    #[serde(rename = "posix-sh")]
    PosixSh,
    #[serde(rename = "powershell")]
    PowerShell,
}

impl CheckShell {
    /// Bind newly entered command text to this build's interpreter.
    pub const fn native() -> Self {
        if cfg!(windows) {
            Self::PowerShell
        } else {
            Self::PosixSh
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::PosixSh => "posix-sh",
            Self::PowerShell => "powershell",
        }
    }

    /// Preserve legacy journal and evaluation identities on Linux.
    pub fn is_posix(&self) -> bool {
        *self == Self::PosixSh
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub requirement: String,
    pub command: String,
    #[serde(default, skip_serializing_if = "CheckShell::is_posix")]
    pub shell: CheckShell,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Passed,
    Failed,
    NotVerified,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckObservation {
    pub started_ms: u64,
    pub duration_ms: u64,
    pub verdict: Verdict,
}

/// A bounded list of files that can affect what an acceptance command runs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JudgingFiles {
    pub changed: Vec<String>,
    pub added: Vec<String>,
    pub helpers: Vec<String>,
    pub review: Vec<String>,
    pub omitted: usize,
}

/// Publication describes what the host wrote separately from what it verified.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Publication {
    pub applied: Vec<String>,
    pub pending: Vec<String>,
    pub conflicts: Vec<String>,
    pub revised: bool,
}

/// Host provenance for a check. Old receipts omit this metadata.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckEvidence {
    pub baseline: String,
    pub snapshot: String,
    pub inputs_sha256: String,
    pub original: Option<CheckObservation>,
    pub candidate: CheckObservation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Box<JudgingFiles>>,
}

impl CheckEvidence {
    pub fn verdict(&self) -> Verdict {
        let executed = self
            .original
            .as_ref()
            .map_or(self.candidate.verdict, |first| {
                first.verdict.and(self.candidate.verdict)
            });
        if self.requires_review() {
            executed.and(Verdict::NotVerified)
        } else {
            executed
        }
    }

    pub fn requires_review(&self) -> bool {
        self.files
            .as_ref()
            .is_some_and(|files| !files.review.is_empty())
    }
}

impl Verdict {
    /// A failed requirement is conclusive. Passing requires both observations.
    pub fn and(self, other: Self) -> Self {
        match (self, other) {
            (Self::Failed, _) | (_, Self::Failed) => Self::Failed,
            (Self::Passed, Self::Passed) => Self::Passed,
            _ => Self::NotVerified,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckResult {
    pub check: Check,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Box<CheckEvidence>>,
    /// Milliseconds since the Unix epoch.
    pub started_ms: u64,
    pub duration_ms: u64,
    pub verdict: Verdict,
    pub output: String,
}

/// A host decision or action on a specific pack. Contains no question, command or evidence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackEvent {
    pub id: String,
    pub version: u32,
    pub content_sha: String,
    pub moment: String,
    pub reason: String,
    pub action: String,
    pub result: String,
    pub effect_claim: String,
}

/// Advisory updates from an isolated worker. Only local ordinals, categories
/// and a token gauge cross this boundary. They never carry check authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerProgress {
    Read(u32),
    Search(u32),
    Edit(u32),
    Command(u32),
    Tool(u32),
    Running(u32),
    Completed(u32),
    Failed(u32),
    Cancelled(u32),
    Hook,
    HookAllowed,
    HookWarning,
    HookCheck,
    HookBlocked,
    HookIgnored,
    Pack,
    Usage(u64),
    Limited,
}

/// Lifecycle facts for a read-only worker. The child journal holds the
/// model requests and read evidence. This summary never carries its text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChildTask {
    pub child: String,
    pub baseline: String,
    pub state: ChildState,
    pub requests: u32,
    pub tokens: Usage,
    pub usd_micros: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChildState {
    Running,
    Completed,
    Failed,
    Cancelled,
    Interrupted,
    Stale,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AgentEvent {
    Paused,
    Resumed,
    ToolSkipped {
        id: String,
        name: String,
    },
    Session {
        id: String,
    },
    Checkpoint {
        message: usize,
    },
    /// Entries that the model received.
    #[serde(alias = "MemoryUsed")]
    MemoryLoaded {
        run: u64,
        entries: Vec<i64>,
    },
    /// Entries that the model referred to in an answer or a plan.
    MemoryCited {
        run: u64,
        entries: Vec<i64>,
    },
    Rewound {
        message: usize,
    },
    Compacted {
        summary: String,
    },
    /// Something the user should know that needs no answer.
    Notice(String),
    /// Execution diagnostics stay in the local journal.
    Timing(crate::Timing),
    Worker(WorkerProgress),
    Child(ChildTask),
    /// An audit entry. It never requests or conveys approval.
    Pack(PackEvent),
    /// Local project monitoring advice. Never forward this event to a model.
    PackNotice {
        pack: String,
        version: u32,
        effect_claim: String,
        reason: String,
        recovery: String,
    },
    /// Provisional output from the previous attempt must be cleared.
    Discarded,
    Text(String),
    Thinking(String),
    Plan(Vec<String>),
    PlanUpdated(crate::PlanRevision),
    Acceptance(Vec<Check>),
    Checked(CheckResult),
    Publication(Publication),
    Summary {
        changed: Vec<String>,
        checks: Vec<CheckResult>,
        verdict: Verdict,
    },
    Question {
        question: String,
        options: Vec<String>,
    },
    ToolStarted {
        id: String,
        name: String,
        effects: Vec<Effect>,
    },
    ToolFinished {
        id: String,
        ok: bool,
    },
    ApprovalRequested {
        request: String,
        effects: Vec<Effect>,
    },
    Usage {
        tokens: Usage,
        usd_micros: Option<u64>,
    },
    Unknown {
        protocol: String,
        payload: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutcome {
    /// The supervisor independently verifies this claim.
    pub claimed_done: bool,
    pub resume: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("execution failed: {code}")]
pub struct RunError {
    pub code: String,
}

pub trait Executor: Send + Sync {
    fn id(&self) -> &str;
    fn start(&self, spec: RunSpec) -> BoxFut<'_, Result<Box<dyn RunHandle>, RunError>>;
}

pub trait RunHandle: Send {
    fn next_event(&mut self) -> BoxFut<'_, Option<Result<AgentEvent, RunError>>>;
    fn send(&mut self, command: Command) -> BoxFut<'_, Result<(), RunError>>;
    fn finish(self: Box<Self>) -> BoxFut<'static, Result<RunOutcome, RunError>>;
}
