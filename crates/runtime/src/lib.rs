//! Configuration and assembly of the kernel.
mod access;
pub mod agents;
#[cfg(feature = "learning")]
pub mod background;
pub use access::*;
mod approvals;
pub use approvals::{Allowed, ApprovalReply, Offer, SessionApprovals};
mod capture;
mod changes;
mod context;
mod control;
pub mod desktop;
mod egress;
#[cfg(feature = "learning")]
pub mod eval;
mod evidence;
pub use egress::{Connection, Level, OPENAI_NOTICE, Settings, domain, egress_disclosure};
pub use evidence::{EVIDENCE_NOTICE, Evidence};
mod fork;
mod hooks;
mod toolchains;
pub use changes::Writes;
pub use control::Control;
pub use ievolve_kernel::PauseState;
pub use ievolve_store::submissions::Submission;
pub use toolchains::{SandboxToolGrant, ToolsError};
mod inputs;
pub use inputs::{SentMessage, project_files};
mod interaction;
mod launch;
mod sandbox_status;
pub use launch::{LaunchOptions, PlanState, SessionMode, sandbox_fault};
pub use sandbox_status::{SANDBOX_MODE, SandboxBackend, SandboxStatus, ToolReadiness};
mod pictures;
pub use ievolve_tools::Picture;
mod interface;
mod interface_settings;
pub use interface_settings::Readiness;
pub mod mcp;
mod memory;
mod meter;
#[cfg(feature = "learning")]
pub mod pack;
pub use memory::{Deletion, MemoryCheck, MemoryView};
mod preflight;
pub use preflight::{CheckInput, SnapshotInput, VerificationPreflight};
mod profiles;
pub use profiles::*;
mod question;
mod reads;
mod recovery;
mod review;
pub use review::ReviewTarget;
mod sessions;
pub use sessions::{Origin, StoredSession, Summary};
mod skills;
mod stream;
mod switching;
mod terminal;
mod typed;
pub use typed::command_request;
mod verification;
mod web;
pub use ievolve_authz::PermissionMode;
pub use ievolve_sandbox::{Assessment, Fault, assess, self_check};
pub use interaction::{LineStats, Phase, ReplacementPreview, ToolUpdate, User, plan_request};
pub use interface::{Action, Follow, Refusal, Update};
pub use question::{DEFAULT_LIMITS, Limits, SessionOptions};
pub use skills::BUILTIN_COMMANDS;

/// Models often wrap a requested JSON value in one Markdown fence.
pub(crate) fn json_body(text: &str) -> &str {
    let text = text.trim();
    text.strip_prefix("```json")
        .or_else(|| text.strip_prefix("```"))
        .and_then(|s| s.strip_suffix("```"))
        .unwrap_or(text)
}
