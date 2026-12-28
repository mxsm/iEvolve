use super::{benefit, safe, timestamp};
use crate::{Language, history::Transcript};
use ievolve_runtime::{PermissionMode, pack::PackUse};

const RECENT: usize = 10;

pub(super) fn help(chat: &mut Transcript) {
    chat.push_localized(
        "Commands",
        "Use /packs stats <id> to see usage. In ask or auto mode, flag one trigger with /packs wrong <id> <number>. Enter the digits after #.".into(),
        "输入 /packs stats <id> 查看使用记录。在 ask 或 auto 模式下，用 /packs wrong <id> <number> 标记一次误触发。编号只填 # 后的数字。".into(),
    );
}

fn overhead(ms: u128, measured: u128, estimated: u128, l: Language) -> String {
    format!(
        "{} {ms} ms · {} {measured} · {} {estimated}",
        l.text("Overhead", "额外耗时"),
        l.text("Measured tokens", "实测词元"),
        l.text("Estimated tokens", "估算词元"),
    )
}

fn observation(item: &PackUse, l: Language) -> String {
    let m = &item.measured;
    let state = if m.triggered {
        l.text("Triggered", "已触发")
    } else {
        l.text("Skipped", "已跳过")
    };
    let mut details = vec![format!(
        "{} {} · {} {}",
        l.text("Skips", "跳过"),
        m.skips,
        l.text("Findings", "发现问题"),
        m.findings
    )];
    if item.wrong {
        details.push(l.text("Marked wrong", "用户标记误触发").into());
    }
    if m.triggered {
        details.push(
            match m.unchanged {
                Some(true) => l.text(
                    "Inferred misfire (matched paths unchanged)",
                    "推断为误触发（命中路径未改动）",
                ),
                Some(false) => l.text("Matched paths changed", "命中路径有改动"),
                None => l.text("Path changes unknown", "路径改动未知"),
            }
            .into(),
        );
    }
    format!(
        "#{} · {} v{} · {state} · {}\n{} · {}\n{}",
        item.number,
        safe(&item.pack),
        item.version,
        benefit(&item.effect_claim, l),
        timestamp(item.created_at, l),
        details.join(" · "),
        overhead(
            m.extra_ms.into(),
            m.extra_tokens.into(),
            m.estimated_tokens.into(),
            l
        )
    )
}

fn show_use(chat: &mut Transcript, item: &PackUse) {
    chat.push_localized(
        "Pack",
        observation(item, Language::English),
        observation(item, Language::Chinese),
    );
}

#[derive(Default)]
struct Totals {
    triggers: usize,
    misfires: usize,
    marked: usize,
    unchanged: usize,
    skips: u128,
    findings: u128,
    ms: u128,
    measured: u128,
    estimated: u128,
}

impl Totals {
    fn add(&mut self, item: &PackUse) {
        let m = &item.measured;
        self.triggers += usize::from(m.triggered);
        self.misfires += usize::from(item.misfire());
        self.marked += usize::from(item.wrong);
        self.unchanged += usize::from(m.unchanged == Some(true));
        self.skips += u128::from(m.skips);
        self.findings += u128::from(m.findings);
        self.ms += u128::from(m.extra_ms);
        self.measured += u128::from(m.extra_tokens);
        self.estimated += u128::from(m.estimated_tokens);
    }

    fn render(&self, l: Language) -> String {
        let overlap = if self.marked + self.unchanged > self.misfires {
            l.text(
                "\nA trigger in both groups counts once.",
                "\n同一次触发命中两类时只计一次。",
            )
        } else {
            ""
        };
        format!(
            "{} {} · {} {} · {} {}\n{} {} · {} {} · {} {}{overlap}\n{}",
            l.text("Triggers", "触发"),
            self.triggers,
            l.text("Skips", "跳过"),
            self.skips,
            l.text("Findings", "发现问题"),
            self.findings,
            l.text("Misfires", "误触发"),
            self.misfires,
            l.text("Marked wrong", "用户标记"),
            self.marked,
            l.text("Matched paths unchanged", "命中路径未改动"),
            self.unchanged,
            overhead(self.ms, self.measured, self.estimated, l),
        )
    }
}

pub(super) fn stats(chat: &mut Transcript, id: &str, result: Result<Vec<PackUse>, String>) {
    let Ok(items) = result else {
        chat.push_localized(
            "Error",
            "Could not read pack usage. Benefit unavailable.".into(),
            "无法读取能力包使用记录，效果未知。".into(),
        );
        return;
    };
    let Some(first) = items.first() else {
        chat.push_localized(
            "Pack",
            format!(
                "No usage recorded for {} in this project. Benefit unavailable.",
                safe(id)
            ),
            format!("此项目中没有 {} 的使用记录，效果未知。", safe(id)),
        );
        return;
    };
    let mut totals = Totals::default();
    let mut mixed = false;
    for item in &items {
        totals.add(item);
        mixed |= item.effect_claim != first.effect_claim;
    }
    // The store returns newest first. Keep the newest serial near the prompt.
    for item in items.iter().take(RECENT).rev() {
        show_use(chat, item);
    }
    let summary = |l: Language| {
        let claim = if mixed {
            l.text("Benefit varies by record", "效果因记录而异")
        } else {
            benefit(&first.effect_claim, l)
        };
        format!(
            "{} · {} {} · {} {} · {claim}\n{}",
            safe(id),
            l.text("Total records", "全部记录"),
            items.len(),
            l.text("Recent records shown", "显示最近记录"),
            items.len().min(RECENT),
            totals.render(l)
        )
    };
    chat.push_localized(
        "Pack",
        summary(Language::English),
        summary(Language::Chinese),
    );
    help(chat);
}

pub(super) fn wrong(
    chat: &mut Transcript,
    mode: PermissionMode,
    id: &str,
    number: i64,
    mark: impl FnOnce(&str, i64) -> Result<PackUse, String>,
) {
    if mode == PermissionMode::ReadOnly {
        chat.push_localized(
            "Error",
            "Read-only mode. Use ask or auto mode to mark a trigger as wrong.".into(),
            "当前为只读模式。请在 ask 或 auto 模式下标记误触发。".into(),
        );
        return;
    }
    match mark(id, number) {
        Ok(item) if item.pack == id && item.number == number && item.measured.triggered && item.wrong => {
            show_use(chat, &item);
        }
        _ => chat.push_localized("Error",
            "Could not mark this trigger. Check the pack ID and trigger number with /packs stats <id>.".into(),
            "无法标记这次触发。请用 /packs stats <id> 核对能力包 ID 和触发编号。".into()),
    }
}

#[cfg(test)]
mod tests;
