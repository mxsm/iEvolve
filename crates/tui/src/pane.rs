//! The area below the conversation: the draft, its hints and the command menu.
mod approval;
use crate::{
    DisplayOptions, Status, Theme, command,
    composer::Menu,
    motion::AMBER,
    text::{AQUA, MUTED, RULE, put, safe, tail},
    view::View,
};
pub(crate) use approval::approval;
#[cfg(test)]
pub(crate) use approval::{retry_context, retry_rows};
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::{Color, Stylize},
    text::{Line, Span},
    widgets::Paragraph,
};
use unicode_width::UnicodeWidthStr;

pub(crate) fn hints(view: &View<'_>, width: usize) -> Vec<Line<'static>> {
    let l = view.display.language;
    if width < 56
        && let Some(message) = view.undo
        && matches!(view.status, Status::Ready | Status::Editing)
    {
        return vec![Line::from(vec![
            "Enter ".fg(AQUA),
            l.text("send", "发送").fg(MUTED),
            if view.inline { "   " } else { "   PgUp   " }.fg(MUTED),
            format!("/undo {message}").bold(),
        ])];
    }
    let mut keys = match view.status {
        Status::Watch | Status::StoppingReview => vec![],
        Status::Reviewing => vec![("Esc", ("stop review", "停止审查"))],
        Status::Question | Status::Approval => {
            vec![("Enter", ("answer", "回复")), ("Esc", ("stop", "停止"))]
        }
        Status::Attached => vec![
            ("Enter", ("send with text", "随文本发送")),
            ("Esc", ("remove image", "移除图片")),
        ],
        Status::Ready | Status::Editing => {
            let mut keys = vec![
                ("Enter", ("send", "发送")),
                ("/", ("commands", "命令")),
                ("/model", ("", "")),
                ("/review", ("", "")),
                ("F4", ("中文", "English")),
            ];
            if view.images {
                keys.push(("F6", ("paste image", "粘贴图片")));
            }
            keys
        }
        Status::Stopping => vec![],
        _ => vec![
            ("Enter", ("steer", "引导当前任务")),
            ("Tab", ("queue", "排队")),
            ("Esc", ("stop", "停止")),
        ],
    };
    if !view.lines.is_empty()
        && !view.status.reviewing()
        && !matches!(view.status, Status::Approval | Status::Question)
    {
        keys.push((
            "Ctrl+T",
            if view.audit {
                ("summary", "摘要")
            } else {
                ("details", "详情")
            },
        ));
    }
    if !view.inline {
        keys.push(("PgUp/PgDn", ("scroll", "滚动")));
    }
    keys.push(("Ctrl+C", ("quit", "退出")));
    // Use the wider translation for wrapping so F4 never moves the editor.
    let cells = |key: &str, en: &str, zh: &str| {
        let label = en.width().max(zh.width());
        key.width() + label + usize::from(label > 0)
    };
    let total: usize = keys.iter().map(|(k, (en, zh))| cells(k, en, zh)).sum();
    let gaps = keys.len().saturating_sub(1);
    let gap = if total + gaps <= width && total + 2 * gaps > width {
        " "
    } else {
        "  "
    };
    let mut rows = vec![];
    let mut line = Line::default();
    let mut used = 0;
    for (key, (en, zh)) in keys {
        let size = cells(key, en, zh);
        if used > 0 && used + gap.len() + size > width {
            rows.push(line);
            line = Line::default();
            used = 0;
        }
        if used > 0 {
            line.push_span(gap);
            used += gap.len();
        }
        used += size;
        line.push_span(key.fg(AQUA));
        let action = l.text(en, zh);
        if !action.is_empty() {
            line.push_span(format!(" {action}").fg(MUTED));
        }
    }
    if let Some(message) = view.undo
        && matches!(view.status, Status::Ready | Status::Editing)
    {
        let command = format!("/undo {message}");
        let (en, zh) = ("undo turn", "撤销本轮");
        let key = format!("{command} {}", l.text(en, zh));
        if cells(&command, en, zh) + used + 2 > width {
            rows.push(line);
            line = Line::default();
        }
        line.push_span(" ".repeat(width.saturating_sub(key.width() + line.width())));
        line.push_span(key.bold());
    }
    rows.push(line);
    rows
}

pub(crate) fn editor(buf: &mut Buffer, view: &View<'_>, row: Rect, tint: Color) -> Position {
    let width = usize::from(row.width);
    let margin = if width > 3 { 2 } else { 0 };
    let (left, right) = view.input.split_at(view.cursor);
    let left = safe(left);
    let (visible, cells) = tail(&left, width - margin - 1);
    let prefix = if margin == 0 {
        ""
    } else if visible.len() < left.len() {
        "‹ "
    } else {
        "❯ "
    };
    put(
        buf,
        Line::from(vec![
            prefix.fg(tint).bold(),
            Span::raw(visible),
            Span::raw(safe(right)),
            if view.status == Status::Ready && view.session.is_some() && view.input.is_empty() {
                view.display
                    .language
                    .text(
                        "  Continue or type / for commands",
                        "  继续提问，或输入 / 查看命令",
                    )
                    .fg(MUTED)
            } else {
                Span::raw("")
            },
        ]),
        row,
    );
    Position::new(row.x + (margin + cells) as u16, row.y)
}

pub(crate) fn commands(buf: &mut Buffer, area: Rect, menu: &Menu, display: DisplayOptions) {
    let l = display.language;
    let width = usize::from(area.width);
    let rows = usize::from(area.height.saturating_sub(2));
    let first = (menu.selected + 1).saturating_sub(rows);
    let mut lines = Vec::new();
    for (i, &name) in menu.names.iter().enumerate().skip(first).take(rows) {
        let description = command::find(name).map_or("", |c| l.text(c.about.0, c.about.1));
        let on = i == menu.selected;
        let marker = if on { "❯ " } else { "  " };
        let gap = if width >= 70 { 18 } else { 13 };
        let mut line = Line::from(vec![
            format!("{marker}/{name:<gap$}").bold(),
            description.fg(if on { AMBER } else { MUTED }),
        ]);
        if on {
            line.push_span(" ".repeat(width.saturating_sub(line.width())));
            line = line.fg(AMBER);
            if display.theme == Theme::Dark {
                line = line.bg(Color::Rgb(58, 44, 34));
            } else {
                line = line.reversed();
            }
        }
        lines.push(line);
    }
    if menu.names.is_empty() && rows > 0 {
        lines.push(Line::from(l.text("No matching commands", "无匹配命令")).fg(MUTED));
    }
    if area.height > 1 {
        lines.push(Line::from("─".repeat(width)).fg(RULE));
    }
    let count = format!("{} {}", menu.names.len(), l.text("commands", "个命令"));
    let keys = if width >= 58 {
        l.text(
            "↑↓ Select   Tab / Enter Fill   Esc Close",
            "↑↓ 选择   Tab / Enter 填入   Esc 关闭",
        )
    } else if width >= 30 {
        "↑↓  Tab/Enter  Esc"
    } else if width >= 13 {
        "Tab/Enter Esc"
    } else {
        "Tab"
    };
    let count = if width > keys.width() + count.width() {
        count
    } else {
        String::new()
    };
    let gap = width.saturating_sub(keys.width() + count.width());
    lines.push(Line::from(vec![
        keys.into(),
        " ".repeat(gap).into(),
        count.fg(MUTED),
    ]));
    put(buf, Paragraph::new(lines), area);
}
