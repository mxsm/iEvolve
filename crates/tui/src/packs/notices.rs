use super::{benefit, valid_id};
use crate::{Language, history::Transcript};
use ievolve_runtime::pack::{INACTIVE_DAYS, PackNotice, QUIET_TRIGGERS};
use std::borrow::Cow;

pub(crate) fn startup(
    chat: &mut Transcript,
    watch: bool,
    read: impl FnOnce() -> Result<Vec<PackNotice>, String>,
) {
    if watch {
        return;
    }
    match read() {
        Ok(notices) => {
            for notice in notices {
                chat.pack_notice(notice);
            }
        }
        Err(_) => chat.push_localized(
            "Error",
            "Could not read this project's pack notices.".into(),
            "无法读取此项目的能力包通知。".into(),
        ),
    }
}

pub(super) fn explanation(code: &str, l: Language) -> Option<Cow<'static, str>> {
    Some(match code {
        "misfires" => l
            .text(
                "Too many recent triggers were misfires.",
                "近期误触发次数过多。",
            )
            .into(),
        "evidence_removed" => l
            .text("Supporting evidence was removed.", "此版本的依据已删除。")
            .into(),
        "pack_failure" => l
            .text(
                "This pack blocked completion. Required checks passed without it.",
                "此能力包导致任务未能完成。停用能力包后检查通过。",
            )
            .into(),
        "inactive" => match l {
            Language::English => format!(
                "No triggers for at least {INACTIVE_DAYS} days since approval or the last trigger."
            ),
            Language::Chinese => format!("自批准或上次触发以来，至少 {INACTIVE_DAYS} 天未触发。"),
        }
        .into(),
        "no_findings" => match l {
            Language::English => {
                format!("The last {QUIET_TRIGGERS} triggers had no failed checks.")
            }
            Language::Chinese => format!("最近 {QUIET_TRIGGERS} 次触发时，检查均未失败。"),
        }
        .into(),
        _ => return None,
    })
}

// Both catalog and event input use the same fixed copy. Never display a
// recovery instruction from the event payload or build a shell command.
pub(crate) fn render(
    pack: &str,
    version: u32,
    claim: &str,
    reason: &str,
) -> Option<(String, String)> {
    if !valid_id(pack) || version == 0 {
        return None;
    }
    let message = |l: Language| {
        let why = explanation(reason, l)?;
        let (status, next) = if matches!(reason, "inactive" | "no_findings") {
            (
                l.text("Retirement suggestion", "停用建议"),
                l.text(
                    "You decide whether to disable this version.",
                    "是否停用此版本由你决定。",
                ),
            )
        } else {
            let recover = if reason == "evidence_removed" {
                l.text(
                    "Submit a new version with new evidence from a verifiable source, evaluate it, then approve it interactively in the terminal.",
                    "请使用来源可核实的新证据提交新版本，评测通过后在终端中手动批准。",
                )
            } else {
                l.text(
                    "Submit a new version with valid sources, evaluate it, then approve it interactively in the terminal.",
                    "请提交依据有效的新版本，评测通过后在终端中手动批准。",
                )
            };
            (l.text("Automatically suspended", "已自动暂停"), recover)
        };
        Some(format!(
            "{pack} v{version} · {status} · {}\n{why}\n{next}",
            benefit(claim, l)
        ))
    };
    Some((message(Language::English)?, message(Language::Chinese)?))
}

#[cfg(test)]
mod tests;
