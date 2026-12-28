use crate::history::Transcript;
use ievolve_runtime::{CloudAccess, PermissionMode};
use std::path::Path;

pub(super) fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

#[derive(Debug, PartialEq)]
pub(crate) enum Query {
    List,
    History(String),
    #[cfg(feature = "learning")]
    Stats(String),
    #[cfg(feature = "learning")]
    Wrong(String, i64),
    Help,
}

#[cfg(feature = "learning")]
mod metrics;
#[cfg(feature = "learning")]
pub(super) mod notices;

#[cfg(not(feature = "learning"))]
pub(super) fn show(chat: &mut Transcript, _: &CloudAccess, _: &Path, _: PermissionMode, _: Query) {
    chat.push_localized(
        "Pack",
        "Viewing packs requires a build with the learning feature.".into(),
        "查看能力包需要启用 learning 功能的构建版本。".into(),
    );
}

#[cfg(feature = "learning")]
use crate::{Language, text::safe};
#[cfg(feature = "learning")]
use ievolve_runtime::pack::{DecisionRecord, PackStatus};

#[cfg(feature = "learning")]
pub(super) fn show(
    chat: &mut Transcript,
    client: &CloudAccess,
    project: &Path,
    mode: PermissionMode,
    query: Query,
) {
    if matches!(query, Query::List | Query::History(_) | Query::Help) {
        help(chat);
    }
    match query {
        Query::List => rows(
            chat,
            client.pack_status(project),
            status,
            "No packs saved in this project.",
            "此项目尚未保存能力包。",
        ),
        Query::History(id) => rows(
            chat,
            client.pack_decisions(project, &id),
            decision,
            &format!("No decisions recorded for {} in this project.", safe(&id)),
            &format!("此项目中没有 {} 的决策记录。", safe(&id)),
        ),
        Query::Stats(id) => metrics::stats(chat, &id, client.pack_uses(project, &id)),
        Query::Wrong(id, number) => metrics::wrong(chat, mode, &id, number, |id, number| {
            client.mark_pack_wrong(project, id, number)
        }),
        Query::Help => {}
    }
}

#[cfg(feature = "learning")]
fn rows<T>(
    chat: &mut Transcript,
    result: Result<Vec<T>, String>,
    render: fn(&T, Language) -> String,
    empty_en: &str,
    empty_zh: &str,
) {
    let Ok(items) = result else {
        chat.push_localized(
            "Error",
            "Could not read this project's pack records.".into(),
            "无法读取此项目的能力包记录。".into(),
        );
        return;
    };
    if items.is_empty() {
        chat.push_localized("Pack", empty_en.into(), empty_zh.into());
    }
    for item in items {
        chat.push_localized(
            "Pack",
            render(&item, Language::English),
            render(&item, Language::Chinese),
        );
    }
}

#[cfg(feature = "learning")]
fn benefit(claim: &str, l: Language) -> &'static str {
    match claim {
        "positive" => l.text("Benefit proven", "效果已证实"),
        "negative" => l.text("Negative effect", "负面效果"),
        _ => l.text("Benefit unproven", "效果尚未证实"),
    }
}

#[cfg(feature = "learning")]
fn status(item: &PackStatus, l: Language) -> String {
    let v = &item.version;
    let state = match v.state.as_str() {
        "draft" => l.text("Draft", "草稿"),
        "practiced" => l.text("Practiced", "已练习"),
        "behavior_verified" => l.text("Behavior verified", "行为已验证"),
        "canary" => l.text("Trial (canary)", "试用中"),
        "active" => l.text("Active", "已生效"),
        "suspended" => l.text("Suspended", "已暂停"),
        "retired" => l.text("Retired", "已停用"),
        "rejected" => l.text("Rejected", "已拒绝"),
        _ => l.text("Unknown state", "状态未知"),
    };
    // The recorded state can outlive the report that authorized a selection.
    let selection = if item.selected {
        l.text("Selected", "已选用")
    } else {
        l.text("Not selected", "未选用")
    };
    let mut result = format!(
        "{} v{} · {selection} · {}\n{} {state} · {}",
        safe(&v.id),
        v.version,
        benefit(&v.effect_claim, l),
        l.text("Saved state", "记录状态"),
        safe(&v.title)
    );
    if let Some(model) = &item.evaluation_model
        && model != &item.current_model
    {
        result.push_str(&format!(
            "\n{} · {} {} · {} {}",
            l.text("Model mismatch", "模型不一致"),
            l.text("Evaluation model", "评测模型"),
            safe(model),
            l.text("Current model", "当前模型"),
            safe(&item.current_model),
        ));
    }
    result
}

#[cfg(feature = "learning")]
fn timestamp(created_at: i64, l: Language) -> String {
    time::OffsetDateTime::from_unix_timestamp(created_at).map_or_else(
        |_| l.text("Unknown time", "时间未知").into(),
        |t| {
            format!(
                "{} {:02}:{:02}:{:02} UTC",
                t.date(),
                t.hour(),
                t.minute(),
                t.second()
            )
        },
    )
}

#[cfg(feature = "learning")]
fn decision(item: &DecisionRecord, l: Language) -> String {
    let action = match item.action.as_str() {
        "approve" => l.text("Approved", "已批准"),
        "confirm" => l.text("Confirmed", "已确认"),
        "reject" => l.text("Rejected", "已拒绝"),
        "disable" if item.actor == "rule" => l.text("Suspended", "已暂停"),
        "disable" => l.text("Disabled", "已停用"),
        "rollback" => l.text("Rolled back", "已回退"),
        _ => l.text("Unknown decision", "未知决策"),
    };
    let actor = match item.actor.as_str() {
        "user" => l.text("User", "用户").into(),
        "system" => l.text("System", "系统").into(),
        "rule" => l.text("Automatic", "自动").into(),
        other => safe(other),
    };
    let when = timestamp(item.created_at, l);
    let mut lines = vec![
        format!(
            "{} v{} · {action} · {}",
            safe(&item.pack),
            item.version,
            benefit(&item.effect_claim, l)
        ),
        format!("{when} · {actor}"),
        match item.selected {
            Some(version) => format!(
                "{} v{version} · {}",
                l.text("Selected after decision", "决策后选用"),
                benefit(item.selected_effect_claim.as_deref().unwrap_or_default(), l)
            ),
            None => l.text("No version selected", "决策后未选用任何版本").into(),
        },
        format!("SHA-256 {}", safe(&item.content_sha)),
    ];
    if let Some(id) = &item.approval_id {
        lines.push(format!(
            "{} {}",
            l.text("Approval ID", "批准记录 ID"),
            safe(id)
        ));
    }
    let mut links = Vec::new();
    if let Some(id) = item.report {
        links.push(format!("{} #{id}", l.text("Report", "评测报告")));
        if let Some(revision) = item.report_revision {
            links.push(format!("{} {revision}", l.text("Revision", "修订")));
        }
    }
    if let Some(id) = item.review {
        links.push(format!("{} #{id}", l.text("Review", "复盘")));
    }
    if !item.evidence.is_empty() {
        let ids = item
            .evidence
            .iter()
            .map(|id| format!("#{id}"))
            .collect::<Vec<_>>()
            .join(", ");
        links.push(format!("{} {ids}", l.text("Evidence", "证据")));
    }
    if !links.is_empty() {
        lines.push(links.join(" · "));
    }
    if let Some(reason) = &item.reason {
        let display = if item.actor == "rule" {
            notices::explanation(reason, l)
                .unwrap_or_else(|| l.text("Unknown rule", "未知规则").into())
        } else {
            safe(reason)
        };
        lines.push(format!("{} · {display}", l.text("Reason", "原因")));
    }
    lines.join("\n")
}

#[cfg(feature = "learning")]
fn help(chat: &mut Transcript) {
    const CLI: &str = "ievolve pack approve <id> [version]
ievolve pack confirm <id> [version]
ievolve pack reject <id> <version> <reason>
ievolve pack disable <id>
ievolve pack rollback <id>
ievolve pack history <id>";
    chat.push_localized(
        "Commands",
        format!("Use /packs to list project packs or /packs history <id> to review decisions.\nRun these commands in a terminal at the project root.\n{CLI}"),
        format!("输入 /packs 查看项目能力包，或输入 /packs history <id> 查看决策记录。\n请在项目根目录的终端中运行以下命令。\n{CLI}"),
    );
    metrics::help(chat);
}

#[cfg(all(test, feature = "learning"))]
mod tests;
