use super::{App, Sandbox};
use crate::{Language, display};
use ievolve_runtime::{Fault, SANDBOX_MODE, SandboxBackend, SandboxStatus, ToolReadiness};
use std::sync::mpsc::{self, TryRecvError};

impl Sandbox {
    pub(super) fn pending(&self) -> bool {
        matches!(self, Self::Checking(..) | Self::Inspecting(_))
    }

    pub(super) fn summary(&self, l: Language) -> String {
        let state = match self {
            Self::Unknown => l.text("not checked", "尚未检查"),
            Self::Checking(..) | Self::Inspecting(_) => l.text("checking", "检查中"),
            Self::Ready => l.text("last check passed", "上次检查通过"),
            Self::Broken => l.text("unavailable", "不可用"),
        };
        let backend = SandboxBackend::current().label();
        let network = l.text("direct network denied", "禁止直连网络");
        format!("{SANDBOX_MODE} · {backend} · {network} · {state}")
    }
}

impl App {
    pub(super) fn inspect_sandbox(&mut self) {
        // A diagnostic must not supersede an existing approval or mode change.
        if self.sandbox.pending() {
            return;
        }
        let client = self.client.clone();
        let project = self.options.project.clone();
        let (tx, rx) = mpsc::channel();
        self.sandbox = Sandbox::Inspecting(rx);
        std::thread::spawn(move || tx.send(SandboxStatus::inspect(Some(&client), &project)));
    }

    pub(super) fn inspection_done(&mut self) -> bool {
        let Sandbox::Inspecting(rx) = &self.sandbox else {
            return false;
        };
        let report = match rx.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => SandboxStatus {
                assessment: Err(Fault::Inconclusive),
                tools: ToolReadiness::Unchecked,
            },
            Ok(report) => report,
        };
        self.sandbox = if report.ready() {
            Sandbox::Ready
        } else {
            self.approvals.clear();
            Sandbox::Broken
        };
        self.chat.push_localized(
            "Status",
            describe(report, Language::English),
            describe(report, Language::Chinese),
        );
        true
    }
}

fn describe(report: SandboxStatus, l: Language) -> String {
    let backend = SandboxBackend::current();
    let ready = if report.ready() {
        l.text("ready", "可用")
    } else {
        l.text("unavailable", "不可用")
    };
    let mut lines = vec![
        format!(
            "{} · {} · {ready}",
            backend.label(),
            backend
                .shell()
                .unwrap_or(l.text("no shell", "无命令解释器"))
        ),
        format!(
            "{SANDBOX_MODE} · {}",
            l.text(
                "no host fallback · direct network denied by policy",
                "禁止回退到本机 · 策略禁止直连网络"
            )
        ),
    ];
    match report.assessment {
        Ok(a) => {
            for (name, passed) in [
                (
                    l.text("Desktop writes denied", "禁止写入桌面"),
                    a.desktop_blocked,
                ),
                (
                    l.text("Private reads denied", "禁止读取私密文件"),
                    a.ssh_blocked,
                ),
                (l.text("Network blocked", "网络阻断"), a.network_blocked),
                (l.text("Copy editable", "临时副本可编辑"), a.edit_allowed),
            ] {
                let result = if passed {
                    l.text("passed", "通过")
                } else {
                    l.text("FAILED", "失败")
                };
                lines.push(format!("{name} · {result}"));
            }
        }
        Err(fault) => {
            let (en, zh) = display::sandbox_fault(fault);
            lines.push(
                l.text("No verified probe results.", "没有可确认的探测结果。")
                    .into(),
            );
            lines.push(l.text(en, zh).into());
        }
    }
    match report.tools {
        ToolReadiness::Checked { active, omitted } => lines.push(match l {
            Language::English => format!("Tool folders · {active} active · {omitted} omitted"),
            Language::Chinese => format!("工具目录 · {active} 个可用 · {omitted} 个未挂载"),
        }),
        ToolReadiness::NeedsReview => lines.push(l.text(
            "Review the folders with ievolve sandbox tools set or remove them with ievolve sandbox tools clear.",
            "请用 ievolve sandbox tools set 重新确认工具目录，或用 ievolve sandbox tools clear 清空授权。",
        ).into()),
        ToolReadiness::ProjectConflict => lines.push(l.text(
            "Check the local project path and avoid overlapping tool folders.",
            "请确认项目使用本地路径，且与工具目录互不包含。",
        ).into()),
        ToolReadiness::Unavailable => lines.push(l.text(
            "Check access to the tool folder configuration.",
            "无法读取工具目录配置，请检查访问权限。",
        ).into()),
        ToolReadiness::Unchecked => {}
    }
    lines.join("\n")
}
