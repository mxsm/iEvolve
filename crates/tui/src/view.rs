//! Arranges the conversation, the draft and the status in a frame.
use crate::{
    DisplayOptions, Status, Theme,
    history::{Entry, entry_rows, report_lines},
    motion::{AMBER, MotionFrame},
    pane::{approval, draft_rows, editor, hints},
    status::{activity, header, title, welcome},
    text::{AQUA, MUTED, RULE, put, safe, wrap},
};
use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{Position, Rect},
    style::{Color, Style, Stylize},
    text::Line,
    widgets::Paragraph,
};
use unicode_width::UnicodeWidthStr;

pub(crate) struct View<'a> {
    pub project: &'a str,
    pub model: &'a str,
    pub session: Option<&'a str>,
    pub mode: &'a str,
    pub status: Status,
    pub undo: Option<usize>,
    pub decision: Option<&'a crate::decision::Decision>,
    /// Keys count for the open choice.
    pub ready: bool,
    pub motion: MotionFrame,
    pub phase: ievolve_runtime::Phase,
    pub streaming: bool,
    pub images: bool,
    /// Images that go with the draft.
    pub attached: usize,
    /// The list below the draft.
    pub list: Option<&'a crate::list::List>,
    /// Replaces the list of keys for a moment.
    pub hint: Option<&'static str>,
    /// Receives the width of a row of the draft.
    pub columns: Option<&'a std::cell::Cell<usize>>,
    pub lines: &'a [Entry],
    pub input: &'a str,
    pub cursor: usize,
    pub jobs: &'a [String],
    pub queued: usize,
    pub display: DisplayOptions,
    pub scroll: usize,
    pub audit: bool,
    pub changes: Option<&'a crate::changes::Changes>,
    /// The conversation is above this view, in the history of the terminal.
    pub inline: bool,
}

fn transcript(view: &View<'_>, area: Rect) -> Vec<Line<'static>> {
    let height = usize::from(area.height);
    let width = usize::from(area.width);
    // On short screens keep the independent verdict visible above the last
    // lines. Scrolling one row up restores the ordinary transcript order.
    if view.scroll == 0
        && height > 0
        && let Some(Entry::Summary(report)) = view.lines.last()
    {
        let mut lines = report_lines(report, width, view.display.language);
        if lines.len() > height {
            if report.repair.is_some() && report.display_verdict() == ievolve_core::Verdict::Passed
            {
                lines.truncate(height);
            } else {
                lines.drain(1..=lines.len() - height);
            }
            return lines;
        }
    }
    let needed = height.saturating_add(view.scroll);
    let mut rows = vec![];
    for entry in view.lines.iter().rev() {
        rows.extend(
            entry_rows(
                entry,
                width,
                view.display,
                view.audit || view.status == Status::Approval,
            )
            .into_iter()
            .rev()
            .take(needed.saturating_sub(rows.len())),
        );
        if rows.len() >= needed {
            break;
        }
    }
    let offset = view.scroll.min(rows.len().saturating_sub(height));
    rows.into_iter().skip(offset).take(height).rev().collect()
}

pub(crate) fn history_rows(
    lines: &[Entry],
    width: u16,
    display: DisplayOptions,
    audit: bool,
) -> usize {
    let width = usize::from(width.saturating_sub(2 * margin(width)));
    lines
        .iter()
        .map(|e| entry_rows(e, width, display, audit).len())
        .sum()
}

fn margin(width: u16) -> u16 {
    match width {
        120.. => 4,
        96.. => 3,
        60.. => 2,
        24.. => 1,
        _ => 0,
    }
}

pub(crate) fn draw(frame: &mut Frame<'_>, view: View<'_>) -> Option<Position> {
    let area = frame.area();
    let buf = frame.buffer_mut();
    let theme = view.display.theme;
    if theme == Theme::Dark {
        buf.set_style(
            area,
            Style::new()
                .bg(Color::Rgb(15, 17, 21))
                .fg(Color::Rgb(243, 243, 245)),
        );
    }
    let cursor = render(buf, area, &view);
    if theme == Theme::Mono {
        buf.set_style(area, Style::new().fg(Color::Reset).bg(Color::Reset));
    }
    cursor
}

/// The rows above a conversation in the history of the terminal.
pub(crate) fn intro(view: &View<'_>, width: u16, height: u16) -> Vec<Line<'static>> {
    let columns = usize::from(width);
    let art = view.session.is_none()
        && view.lines.is_empty()
        && columns >= 76
        && height >= 20
        && view.display.theme != Theme::Mono;
    let mut rows = if art {
        welcome(view, columns)
    } else {
        title(view, columns)
    };
    rows.push(Line::default());
    rows
}

/// Everything below the conversation, with the rows that can still change on
/// top. The result is as tall as its content.
pub(crate) fn pane(
    view: &View<'_>,
    live: &[Line<'static>],
    width: u16,
    height: u16,
) -> (Buffer, Option<Position>) {
    let area = Rect::new(0, 0, width, height);
    let mut buf = Buffer::empty(area);
    if area.is_empty() {
        if let Some(d) = view.decision {
            d.readable.set(false);
        }
        return (buf, None);
    }
    let (top, mut cursor) = if let Some(decision) = view.decision
        && view.status == Status::Approval
    {
        // Close the gap between the request and the question. Without a gap,
        // use the whole height.
        let most = Rect::new(0, 1, width, height - 1);
        approval(&mut buf, view, most, decision);
        let needed = match gap(&buf) {
            0 => height,
            rows => (most.height - rows).max(height.min(12)),
        };
        buf.reset();
        let area = Rect::new(0, height - needed, width, needed);
        (area.y, approval(&mut buf, view, area, decision))
    } else {
        let (bottom, cursor) = controls(&mut buf, area, view);
        let shown = live.len().min(usize::from(bottom.min((height / 3).max(3))));
        let top = bottom - shown as u16;
        let live = live[live.len() - shown..].to_vec();
        put(
            &mut buf,
            Paragraph::new(live),
            Rect::new(0, top, width, shown as u16),
        );
        (top, cursor)
    };
    if view.display.theme == Theme::Mono {
        buf.set_style(area, Style::new().fg(Color::Reset).bg(Color::Reset));
    }
    buf.content.drain(..usize::from(top) * usize::from(width));
    buf.area = Rect::new(0, 0, width, height - top);
    if let Some(cursor) = &mut cursor {
        cursor.y -= top;
    }
    (buf, cursor)
}

/// How many rows the longest run of blank rows can lose.
fn gap(buf: &Buffer) -> u16 {
    let (mut run, mut longest) = (0u16, 0u16);
    for row in buf.content.chunks(usize::from(buf.area.width)) {
        run = if row.iter().all(|cell| cell.symbol() == " ") {
            run + 1
        } else {
            0
        };
        longest = longest.max(run);
    }
    longest.saturating_sub(1)
}

/// The permissions and model, for a view without a header.
fn state(view: &View<'_>, width: usize) -> Line<'static> {
    let l = view.display.language;
    let watch = view.status == Status::Watch;
    let mode = if watch || view.status.reviewing() {
        "read-only"
    } else {
        view.mode
    };
    let mut text = format!("{mode} · {} · {}", view.status.label(l), safe(view.model));
    if !view.jobs.is_empty() {
        let jobs = view.jobs.iter().map(|job| safe(job)).collect::<Vec<_>>();
        text = format!(
            "{text} · {} {}  {}",
            l.text("jobs", "任务"),
            jobs.len(),
            jobs.join("  ")
        );
    }
    let text = if text.width() > width {
        // Keep the start. It has the permissions.
        let start = wrap(&text, width.saturating_sub(1));
        format!("{}…", start.first().unwrap_or(&""))
    } else {
        text
    };
    Line::from(text).fg(MUTED)
}

/// Draw the draft and its surroundings from the bottom up. Return the first
/// row that they use and the cursor.
fn controls(buf: &mut Buffer, area: Rect, view: &View<'_>) -> (u16, Option<Position>) {
    let mut cursor = None;
    let lang = view.display.language;
    let width = usize::from(area.width);
    let split = |y, h| Rect::new(area.x, y, area.width, h);
    let rule = || Line::from("─".repeat(width)).fg(RULE);
    let mut bottom = area.bottom();
    if view.inline && area.height > 4 {
        bottom -= 1;
        put(buf, state(view, width), split(bottom, 1));
    }
    if let Some(list) = view.list {
        let height = list.height(width).min(area.height.saturating_sub(4));
        bottom -= height;
        list.draw(buf, split(bottom, height), view.display);
    } else {
        let mut keys = hints(view, width);
        if let Some(hint) = view.hint {
            // Keep the height, so that the draft does not jump.
            keys.fill(Line::default());
            if let Some(first) = keys.first_mut() {
                *first = Line::from(crate::text::start(hint, width)).fg(AMBER);
            }
        }
        let footer = (keys.len() as u16).min(area.height / 5);
        bottom -= footer;
        put(buf, Paragraph::new(keys), split(bottom, footer));
    }
    if view.status.reviewing() && bottom > area.y {
        bottom -= 1;
        let label = match view.status {
            Status::StoppingReview => lang.text("Stopping review", "正在停止审查"),
            _ => lang.text("Reviewing Git changes", "正在审查 Git 变更"),
        };
        put(
            buf,
            Line::from(vec!["● ".fg(AMBER), label.bold()]),
            split(bottom, 1),
        );
    } else if view.status != Status::Watch && !view.status.reviewing() {
        if bottom > area.y + 3 {
            bottom -= 1;
            put(buf, rule(), split(bottom, 1));
        }
        // A long draft must not hide the conversation.
        let most = match area.height {
            18.. => (area.height / 3).min(10),
            short => (short / 6).max(1),
        };
        let rows = draft_rows(view, width).min(most);
        let rows = rows.min(bottom - area.y);
        bottom -= rows;
        cursor = Some(editor(buf, view, split(bottom, rows), AMBER));
        if bottom > area.y {
            bottom -= 1;
            put(buf, rule(), split(bottom, 1));
        }
        if view.status == Status::Attached && bottom > area.y {
            bottom -= 1;
            put(
                buf,
                Line::from(match (view.attached, lang) {
                    (1, crate::Language::English) => "▣ 1 image attached".into(),
                    (n, crate::Language::English) => format!("▣ {n} images attached"),
                    (n, crate::Language::Chinese) => format!("▣ 已附 {n} 张图片"),
                })
                .fg(AMBER)
                .bold(),
                split(bottom, 1),
            );
        }
        if let Some(label) = view.status.prompt(lang) {
            for text in wrap(label, width).into_iter().rev() {
                if bottom == area.y {
                    break;
                }
                bottom -= 1;
                put(buf, Line::from(text).fg(AQUA).bold(), split(bottom, 1));
            }
        }
        if matches!(view.status, Status::Running | Status::Stopping) && bottom > area.y {
            bottom -= 1;
            put(buf, activity(view), split(bottom, 1));
        }
        if view.queued > 0 && bottom > area.y {
            bottom -= 1;
            put(
                buf,
                Line::from(format!("{} {}", view.queued, lang.text("queued", "排队中"))).fg(AMBER),
                split(bottom, 1),
            );
        }
    }
    (bottom, cursor)
}

fn render(buf: &mut Buffer, mut area: Rect, view: &View<'_>) -> Option<Position> {
    let lang = view.display.language;
    if area.is_empty() {
        if let Some(d) = view.decision {
            d.readable.set(false);
        }
        return None;
    }
    let margin = margin(area.width);
    area.x += margin;
    area.width -= 2 * margin;
    if view.status == Status::Approval
        && let Some(d) = view.decision
    {
        return approval(buf, view, area, d);
    }
    if let Some(changes) = view.changes
        && view.status != Status::Question
    {
        changes.draw(buf, area, view);
        return None;
    }
    let (bottom, cursor) = controls(buf, area, view);
    let width = usize::from(area.width);
    let split = |y, h| Rect::new(area.x, y, area.width, h);
    let mut top = area.y;
    let fresh = view.session.is_none()
        && view.lines.is_empty()
        && matches!(
            view.status,
            Status::Ready | Status::Editing | Status::Attached
        );
    if fresh && width >= 76 && bottom - top >= 10 && view.display.theme != Theme::Mono {
        let offset = u16::from(bottom - top >= 12);
        put(
            buf,
            Paragraph::new(welcome(view, width)),
            split(top + offset, 10),
        );
        return cursor;
    }
    for title in header(view, width) {
        if top >= bottom || (top > area.y && top >= bottom.saturating_sub(1)) {
            break;
        }
        put(buf, title, split(top, 1));
        top += 1;
    }
    if bottom - top >= 4 {
        let scroll = if view.scroll > 0 {
            lang.text(" history · PgDn ", " 历史 · PgDn ")
        } else {
            ""
        };
        put(
            buf,
            Line::from(vec![
                "─".repeat(width.saturating_sub(scroll.width())).fg(RULE),
                scroll.fg(AMBER),
            ]),
            split(top, 1),
        );
        top += 1;
    }
    let body = split(top, bottom - top);
    if fresh && body.height >= 2 {
        put(
            buf,
            Line::from(lang.text("Ask about this project", "询问本项目")).bold(),
            split(top + 1, 1),
        );
    } else {
        put(buf, Paragraph::new(transcript(view, body)), body);
    }
    cursor
}

#[cfg(test)]
mod tests;
