//! Arranges the conversation, the draft and the status in a frame.
use crate::{
    DisplayOptions, Status, Theme,
    history::{Entry, entry_rows, report_lines},
    motion::{AMBER, MotionFrame},
    pane::{approval, commands, editor, hints},
    status::{activity, header, welcome},
    text::{RULE, wrap},
};
use ratatui::{
    Frame,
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
    pub motion: MotionFrame,
    pub phase: ievolve_runtime::Phase,
    pub streaming: bool,
    pub images: bool,
    /// Images that go with the draft.
    pub attached: usize,
    pub menu: Option<crate::composer::Menu>,
    pub lines: &'a [Entry],
    pub input: &'a str,
    pub cursor: usize,
    pub jobs: &'a [String],
    pub queued: usize,
    pub display: DisplayOptions,
    pub scroll: usize,
    pub audit: bool,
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
    let theme = view.display.theme;
    if theme == Theme::Dark {
        let area = frame.area();
        frame.buffer_mut().set_style(
            area,
            Style::new()
                .bg(Color::Rgb(15, 17, 21))
                .fg(Color::Rgb(243, 243, 245)),
        );
    }
    let cursor = render(frame, view);
    if theme == Theme::Mono {
        let area = frame.area();
        frame
            .buffer_mut()
            .set_style(area, Style::new().fg(Color::Reset).bg(Color::Reset));
    }
    cursor
}

fn render(frame: &mut Frame<'_>, view: View<'_>) -> Option<Position> {
    let mut cursor = None;
    let lang = view.display.language;
    let mut area = frame.area();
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
        return approval(frame, &view, area, d);
    }
    let width = usize::from(area.width);
    let split = |y, h| Rect::new(area.x, y, area.width, h);
    let rule = || Line::from("─".repeat(width)).fg(RULE);
    let mut bottom = area.bottom();
    if let Some(menu) = &view.menu {
        let height = (menu.names.len().max(1) as u16 + 2).min(area.height.saturating_sub(4));
        bottom -= height;
        commands(frame, split(bottom, height), menu, view.display);
    } else {
        let keys = hints(&view, width);
        let footer = (keys.len() as u16).min(area.height / 5);
        bottom -= footer;
        frame.render_widget(Paragraph::new(keys), split(bottom, footer));
    }
    if view.status.reviewing() && bottom > area.y {
        bottom -= 1;
        let label = match view.status {
            Status::StoppingReview => lang.text("Stopping review", "正在停止审查"),
            _ => lang.text("Reviewing Git changes", "正在审查 Git 变更"),
        };
        frame.render_widget(
            Line::from(vec!["● ".fg(AMBER), label.bold()]),
            split(bottom, 1),
        );
    } else if view.status != Status::Watch && !view.status.reviewing() {
        if bottom > area.y + 3 {
            bottom -= 1;
            frame.render_widget(rule(), split(bottom, 1));
        }
        bottom -= 1;
        cursor = Some(editor(frame, &view, split(bottom, 1), AMBER));
        if bottom > area.y {
            bottom -= 1;
            frame.render_widget(rule(), split(bottom, 1));
        }
        if view.status == Status::Attached && bottom > area.y {
            bottom -= 1;
            frame.render_widget(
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
                frame.render_widget(Line::from(text).fg(AMBER).bold(), split(bottom, 1));
            }
        }
        if matches!(view.status, Status::Running | Status::Stopping) && bottom > area.y {
            bottom -= 1;
            frame.render_widget(activity(&view), split(bottom, 1));
        }
        if view.queued > 0 && bottom > area.y {
            bottom -= 1;
            frame.render_widget(
                Line::from(format!("{} {}", view.queued, lang.text("queued", "排队中"))).fg(AMBER),
                split(bottom, 1),
            );
        }
    }
    let mut top = area.y;
    let fresh = view.session.is_none()
        && view.lines.is_empty()
        && matches!(
            view.status,
            Status::Ready | Status::Editing | Status::Attached
        );
    if fresh && width >= 76 && bottom - top >= 10 && view.display.theme != Theme::Mono {
        let offset = u16::from(bottom - top >= 12);
        frame.render_widget(
            Paragraph::new(welcome(&view, width)),
            split(top + offset, 10),
        );
        return cursor;
    }
    for title in header(&view, width) {
        if top >= bottom || (top > area.y && top >= bottom.saturating_sub(1)) {
            break;
        }
        frame.render_widget(title, split(top, 1));
        top += 1;
    }
    if bottom - top >= 4 {
        let scroll = if view.scroll > 0 {
            lang.text(" history · PgDn ", " 历史 · PgDn ")
        } else {
            ""
        };
        frame.render_widget(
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
        frame.render_widget(
            Line::from(lang.text("Ask about this project", "询问本项目")).bold(),
            split(top + 1, 1),
        );
    } else {
        frame.render_widget(Paragraph::new(transcript(&view, body)), body);
    }
    cursor
}

#[cfg(test)]
mod tests;
