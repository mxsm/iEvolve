//! The area below the conversation: the draft and its hints.
mod approval;
use crate::{
    Status,
    composer::layout,
    text::{AQUA, MUTED, put},
    view::View,
};
pub(crate) use approval::approval;
#[cfg(test)]
pub(crate) use approval::{retry_context, retry_rows};
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::{Color, Stylize},
    text::Line,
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
            vec![("Enter", ("answer", "回答")), ("Esc", ("back", "返回"))]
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
                ("Shift+Tab", ("mode", "权限")),
                ("?", ("shortcuts", "快捷键")),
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
            ("F7", ("pause/resume", "暂停或继续")),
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
    match view.status {
        Status::Editing | Status::Attached => keys.push(("Ctrl+C", ("clear", "清空"))),
        // Esc has the same effect here.
        Status::Running | Status::Reviewing | Status::Question | Status::Approval => {}
        _ => keys.push(("Ctrl+C", ("quit", "退出"))),
    }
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

/// The cells left of the draft and the width of its rows. The last cell stays
/// free for the cursor.
pub(crate) fn columns(width: usize) -> (usize, usize) {
    let margin = if width > 3 { 2 } else { 0 };
    (margin, width.saturating_sub(margin + 1).max(1))
}

pub(crate) fn draft_rows(view: &View<'_>, width: usize) -> u16 {
    let rows = layout::rows(view.input, columns(width).1).len();
    u16::try_from(rows).unwrap_or(u16::MAX)
}

/// Draw the rows of the draft around the cursor and return its place.
pub(crate) fn editor(buf: &mut Buffer, view: &View<'_>, area: Rect, tint: Color) -> Position {
    let (margin, room) = columns(area.width.into());
    if let Some(columns) = view.columns {
        columns.set(room);
    }
    let rows = layout::rows(view.input, room);
    let (row, cells) = layout::place(&rows, view.input, view.cursor);
    let height = usize::from(area.height);
    let first = (row + 1).saturating_sub(height);
    let mut lines = Vec::new();
    for (i, line) in rows.into_iter().enumerate().skip(first).take(height) {
        let mark = match i {
            _ if margin == 0 => "",
            0 => "❯ ",
            _ if i == first => "‹ ",
            _ => "  ",
        };
        lines.push(Line::from(vec![mark.fg(tint).bold(), line.text.into()]));
    }
    if view.status == Status::Ready
        && view.session.is_some()
        && view.input.is_empty()
        && view.list.is_none()
        && let Some(line) = lines.first_mut()
    {
        line.push_span(
            view.display
                .language
                .text(
                    "  Continue or type / for commands",
                    "  继续提问，或输入 / 查看命令",
                )
                .fg(MUTED),
        );
    }
    put(buf, Paragraph::new(lines), area);
    Position::new(
        (area.x + (margin + cells.min(room)) as u16).min(area.right().saturating_sub(1)),
        area.y + (row - first) as u16,
    )
}
