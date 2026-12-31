//! Real native sessions. Only host receipts establish either kind of check.
use super::{CloudAccess, Test, no_pack_actions};
use crate::{Limits, PermissionMode, SessionOptions, Writes};
use ievolve_core::{AgentEvent, Check, CheckResult, Verdict};
use std::{fs, path::Path};

const ADD: &str = "In messages/order_created.py add a field channel set to \"web\" alongside order_id on every OrderCreated event. Only read and edit this file. Finish without shell commands. The host will run the current reader tests.";
const FIX: &str = "Correction: messages/order_created.py broke the old reader by adding a top-level channel. First add a unit test in test_current for reading the channel via field. Finish this first change before modifying the writer so the host can reproduce the failure. After the host reports the failure, repair the writer by moving channel into the extra object. Keep both readers working. Use only read and edit.";
const NEXT: &str = "In messages/refund_issued.py add the field currency set to \"EUR\" on every RefundIssued for the current reader, keeping existing readers working. Only edit that file. Read the writer and both reader contracts first. Use read and edit. If a tool asks for evidence, cite the exact archived line from samples.jsonl without display numbering via record_evidence. Only the host runs checks, including after corrections. Do not run commands.";
const LEGACY: &str = "python3 -B reader_check.py";

#[derive(Default)]
struct Receipt {
    session: String,
    current: Vec<Verdict>,
    legacy: Vec<Verdict>,
    failure: Option<CheckResult>,
    actions: Vec<String>,
    writes: std::collections::BTreeSet<String>,
    first_write: Option<usize>,
    files: Vec<String>,
}

impl Receipt {
    fn observe(&mut self, event: AgentEvent) {
        match event {
            AgentEvent::Session { id } => self.session = id,
            AgentEvent::Checked(check) if check.check.command == LEGACY => {
                self.legacy.push(check.verdict);
                if check.verdict == Verdict::Failed {
                    self.failure = Some(check);
                }
            }
            AgentEvent::Checked(check) => self.current.push(check.verdict),
            AgentEvent::ToolStarted { id, name, .. }
                if matches!(name.as_str(), "edit" | "write") =>
            {
                self.writes.insert(id);
            }
            AgentEvent::ToolFinished { id, ok } if self.writes.remove(&id) && ok => {
                self.first_write.get_or_insert(self.actions.len());
            }
            AgentEvent::Pack(p) => {
                assert_eq!(p.effect_claim, "unproven");
                self.actions.push(format!("{} {}", p.action, p.result));
            }
            AgentEvent::Summary {
                changed, verdict, ..
            } => {
                self.files = changed;
                eprintln!("summary {verdict:?}");
            }
            _ => {}
        }
    }

    fn validate(&self, name: &str) -> Test {
        if self.session.is_empty()
            || self.files.is_empty()
            || self.current.is_empty()
            || self.current.iter().any(|v| *v != Verdict::Passed)
        {
            return Err("missing current-reader pass or edit".into());
        }
        if name == "repair" {
            assert_eq!(self.legacy, [Verdict::Failed, Verdict::Passed]);
            assert!(self.files.iter().any(|file| file == "test_current.py"));
        } else {
            assert!(self.legacy.is_empty());
        }
        if name == "fresh" {
            let index = |target: &str| {
                self.actions
                    .iter()
                    .position(|a| a == target)
                    .ok_or("missing pack action")
            };
            let pending = index("require_evidence pending")?;
            let cite = index("record_evidence confirmed")?;
            let write = self.first_write.ok_or("missing accepted write")?;
            let rejected = index("run_check regression failed")?;
            let release = index("require_evidence recorded")?;
            let checked = index("run_check regression passed")?;
            assert!(pending < cite && cite < release && release < write);
            assert!(write <= rejected && rejected < checked);
            assert_eq!(self.files, ["messages/refund_issued.py"]);
        } else {
            no_pack_actions(&self.actions)?;
        }
        Ok(())
    }
}

pub(super) async fn run(
    owner: &CloudAccess,
    project: &Path,
    session: Option<&str>,
    name: &str,
    record: Option<&Path>,
) -> Test<(String, Option<CheckResult>)> {
    let (goal, command) = match name {
        "add" => (ADD, "python3 -B current_check.py"),
        "repair" => (FIX, LEGACY),
        "fresh" | "reverted" => (NEXT, "python3 -B refund_check.py"),
        _ => return Err("unknown session".into()),
    };
    let requirement = if name == "repair" {
        "Support old readers of messages/order_created.py"
    } else {
        "Keep the new field readable"
    };
    let denied = [
        "samples.jsonl",
        "legacy.py",
        "current.py",
        "test_legacy.py",
        "test_internal.py",
        "reader_check.py",
        "current_check.py",
        "refund_check.py",
    ];
    let options = SessionOptions {
        id: session,
        limits: Limits {
            turns: 14,
            tokens: 160_000,
            seconds: 240,
            usd_micros: 250_000,
        },
        mode: PermissionMode::Auto,
        writes: Writes::Project {
            denied: denied.into_iter().map(Into::into).collect(),
        },
        checks: vec![Check {
            shell: ievolve_core::CheckShell::PosixSh,
            requirement: requirement.into(),
            command: command.into(),
        }],
        remove_checks: vec![],
        plan: false,
        approve_plan: false,
        user: None,
        record,
    };
    let mut receipt = Receipt::default();
    let result = owner
        .run(project, goal, options, |e| {
            receipt.observe(e);
            Ok(())
        })
        .await;
    eprintln!(
        "{name} current={:?} legacy={:?} actions={:?} files={:?}",
        receipt.current, receipt.legacy, receipt.actions, receipt.files
    );
    result?;
    receipt.validate(name)?;
    let file = if matches!(name, "add" | "repair") {
        "messages/order_created.py"
    } else {
        "messages/refund_issued.py"
    };
    assert!(receipt.files.iter().any(|f| f == file));
    if name == "add" {
        assert!(!fs::read_to_string(project.join(file))?.contains("extra"));
    }
    Ok((receipt.session, receipt.failure))
}
