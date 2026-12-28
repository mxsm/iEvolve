//! One action that waits for a decision, with everything needed to judge it.
use super::editor;
use crate::{
    Theme,
    history::{Entry, entry_rows},
    motion::AMBER,
    status::header,
    text::{AQUA, FAILURE, MUTED, RULE, clipped, put, safe, wrap},
    view::View,
};
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::{Color, Stylize},
    text::Line,
    widgets::Paragraph,
};
use unicode_width::UnicodeWidthStr;

pub(crate) fn retry_context(
    lines: &[Entry],
    decision: &crate::decision::Decision,
    l: crate::Language,
    width: usize,
) -> Option<String> {
    use ievolve_core::Verdict;
    let check = match (&decision.file, &decision.command) {
        (Some(_), _) => None,
        (_, Some(cmd)) if cmd.check && !cmd.proxy => Some(cmd.text.as_str()),
        _ => return None,
    };
    let mut failures = lines
        .iter()
        .rev()
        .take_while(|e| !matches!(e, Entry::User { .. } | Entry::Summary(_)))
        .filter_map(|e| match e {
            Entry::Checked(result, _)
                if check
                    .is_none_or(|cmd| crate::overlay::escaped(&result.check.command) == cmd) =>
            {
                Some(result)
            }
            _ => None,
        });
    let latest = failures.next()?;
    if latest.verdict != Verdict::Failed {
        return None;
    }
    let attempt = 1 + failures
        .filter(|r| r.check == latest.check && r.verdict == Verdict::Failed)
        .count();
    let info = crate::checks::evidence(latest);
    let label = match (check, l) {
        (Some(_), crate::Language::English) => {
            format!("Recheck · attempt {} · previous failure", attempt + 1)
        }
        (Some(_), crate::Language::Chinese) => {
            format!("重新验证 · 第 {} 次 · 上次失败", attempt + 1)
        }
        (None, crate::Language::English) => format!("Repair after failure {attempt}"),
        (None, crate::Language::Chinese) => format!("修复第 {attempt} 次失败"),
    };
    let count = info
        .counts
        .map_or_else(String::new, |(p, n)| format!(" · {p}/{n}"));
    let cause = info
        .reason
        .split_once(" | ")
        .map_or(info.reason.as_str(), |(_, reason)| reason);
    let detail = if cause.is_empty() {
        &latest.check.requirement
    } else {
        cause
    };
    let detail = safe(detail);
    let heading = format!("{label}{count}");
    let separator = if heading.width() + 3 + detail.width() <= width {
        " · "
    } else {
        "\n"
    };
    Some(format!("{heading}{separator}{detail}"))
}

pub(crate) fn retry_rows(context: &str, width: usize, limit: usize) -> Vec<Line<'static>> {
    let mut parts = context
        .lines()
        .flat_map(|line| wrap(line, width))
        .peekable();
    let mut rows = Vec::new();
    while rows.len() < limit
        && let Some(part) = parts.next()
    {
        let text = if rows.len() + 1 == limit && parts.peek().is_some() {
            let prefix = wrap(part, width.saturating_sub(1))
                .into_iter()
                .next()
                .unwrap_or_default();
            format!("{prefix}…")
        } else {
            part.to_owned()
        };
        rows.push(Line::from(text).fg(AMBER).bold());
    }
    rows
}

pub(crate) fn approval(
    buf: &mut Buffer,
    view: &View<'_>,
    area: Rect,
    decision: &crate::decision::Decision,
) -> Option<Position> {
    let l = view.display.language;
    let w = usize::from(area.width);
    let row = |y, h| Rect::new(area.x, y, area.width, h);
    let bottom = area.bottom();
    let can_read = w >= 32 && area.height >= 10;
    decision.readable.set(can_read);
    if !can_read {
        let message = l.text(
            "Resize for approval · Esc stops",
            "放大窗口后审批 · Esc 停止",
        );
        put(
            buf,
            Paragraph::new(
                wrap(message, w)
                    .into_iter()
                    .map(|part| Line::from(part.to_string()).fg(AMBER))
                    .collect::<Vec<_>>(),
            ),
            area,
        );
        return None;
    }
    let wide = w >= 70 && area.height >= 18;
    let file = decision.file.as_ref();
    let command = decision.command.as_ref().filter(|_| file.is_none());
    let mut cache = decision.cache.borrow_mut();
    if let Some(file) = file
        && cache
            .as_ref()
            .is_none_or(|(width, language, _)| *width != w || *language != l)
    {
        let doc = crate::overlay::review(
            &file.path,
            file.before.as_deref(),
            &file.after,
            decision.full,
            w,
            l,
        );
        *cache = Some((w, l, doc));
    }
    let review = cache.as_ref().map(|(_, _, doc)| doc);
    let keys = if wide {
        l.text(
            "Enter Submit    PgUp/PgDn Scroll    Esc Stop",
            "Enter 提交    PgUp/PgDn 滚动    Esc 停止",
        )
    } else {
        "Enter  PgUp/PgDn  Esc"
    };
    let mut hints = Line::from(keys).fg(MUTED);
    if let Some(doc) = review {
        let hint = if decision.full {
            l.text("  F2 Diff", "  F2 差异")
        } else if doc.stats.is_none() {
            "  F2"
        } else {
            l.text("  F2 Full", "  F2 原文")
        };
        hints.push_span(hint.fg(AQUA));
    }
    if command.is_some() {
        let toggle = if decision.full {
            l.text("F2 Command", "F2 命令")
        } else {
            l.text("F2 Raw", "F2 原文")
        };
        if !wide {
            hints = Line::from(
                l.text("Enter  PgUp/Dn  Esc", "Enter  PgUp/Dn  Esc")
                    .fg(MUTED),
            );
        }
        hints.push_span(format!("  {toggle}").fg(AQUA));
    }
    put(buf, hints, row(bottom - 1, 1));
    put(buf, Line::from("─".repeat(w)).fg(RULE), row(bottom - 2, 1));
    let cursor = editor(buf, view, row(bottom - 3, 1), AMBER);
    let split = bottom - if wide { 8 } else { 6 };
    put(buf, Line::from("─".repeat(w)).fg(AMBER), row(split, 1));
    let question = if let Some(file) = file {
        let path = clipped(&safe(&file.path), w.saturating_sub(26));
        if l == crate::Language::Chinese {
            format!("允许写入 {path} 吗？")
        } else {
            format!("Allow write to {path}?")
        }
    } else if let Some(cmd) = command {
        match (cmd.check, cmd.background, wide) {
            (true, _, true) => l.text(
                "Allow this check in the sandbox?",
                "允许在沙箱中运行这条检查吗？",
            ),
            (true, _, false) => l.text("Run check?", "运行检查吗？"),
            (_, true, _) => l.text("Run in background?", "允许后台运行吗？"),
            _ => l.text("Run this command?", "允许运行这条命令吗？"),
        }
        .to_owned()
    } else {
        l.text("Allow this action?", "允许此操作吗？").to_owned()
    };
    let mut ask = Line::from(vec!["?  ".fg(AMBER).bold(), question.bold()]);
    let waiting = if command.is_some() {
        l.text("Unknown impact", "影响未知")
    } else {
        l.text("Awaiting approval", "等待确认")
    };
    if ask.width() + waiting.width() + 1 < w {
        ask.push_span(" ".repeat(w - ask.width() - waiting.width()));
        ask.push_span(waiting.fg(AMBER));
    }
    put(buf, ask, row(split + 1, 1));
    let note = if wide {
        l.text(
            " grants this request only. Anything else declines.",
            " 仅批准本次操作，其他回答均拒绝。",
        )
    } else {
        l.text(" only to allow", " 才允许")
    };
    put(
        buf,
        Line::from(vec![
            l.text("Type ", "手动输入 ").fg(MUTED),
            "yes".fg(AMBER).bold(),
            note.fg(MUTED),
        ]),
        row(split + 2, 1),
    );
    if wide && command.is_some() {
        put(
            buf,
            Line::from(l.text(
                "Declining covers this command. Later commands ask one by one.",
                "拒绝只针对这条命令，之后的命令会逐条询问。",
            ))
            .fg(MUTED),
            row(split + 3, 1),
        );
    }
    if wide && file.is_some() {
        put(
            buf,
            Line::from(l.text(
                "Verification commands require a separate decision.",
                "验证命令将单独请求批准。",
            ))
            .fg(MUTED),
            row(split + 3, 1),
        );
    }
    let mut top = area.y;
    if wide && !view.inline {
        if let Some(first) = header(view, w).into_iter().next() {
            put(buf, first, row(top, 1));
        }
        top += 1;
        put(buf, Line::from("─".repeat(w)).fg(RULE), row(top, 1));
        top += 1;
    }
    let summary = command.filter(|_| !decision.full).map(|cmd| {
        format!(
            "{}\n{}",
            l.text(
                "Unknown impact · Review the full command",
                "影响未知 · 请核对完整命令"
            ),
            cmd.text
        )
    });
    let details;
    let fallback = if review.is_none() {
        details = summary.unwrap_or_else(|| decision.details.text(l));
        details
            .split('\n')
            .flat_map(|line| wrap(line, w))
            .collect::<Vec<_>>()
    } else {
        vec![]
    };
    let total = review.map_or(fallback.len(), |r| r.len());
    // Keep the actual task in view even if the diff fills the viewport.
    // Never carry an action or request over a turn boundary.
    if let Some((
        index,
        Entry::User {
            message,
            goal: Some(goal),
        },
    )) = view
        .lines
        .iter()
        .enumerate()
        .rev()
        .find(|(_, e)| matches!(e, Entry::User { .. }))
        && !goal.is_empty()
        // The history of the terminal shows the task right above a short pane.
        && (!view.inline || area.y == 0)
        && split.saturating_sub(top) >= 4
    {
        let room = split - top;
        let limit = if wide && room >= 6 { 2 } else { 1 };
        let prefix = format!("❯ #{message}  ");
        let goal = safe(goal);
        let body_width = w.saturating_sub(prefix.width() + 1).max(1);
        let parts = wrap(&goal, body_width);
        for (i, part) in parts.iter().take(limit).enumerate() {
            let start = if i == 0 {
                prefix.clone()
            } else {
                " ".repeat(prefix.width())
            };
            let more = if i + 1 == limit && parts.len() > limit {
                "…"
            } else {
                ""
            };
            put(
                buf,
                Line::from(vec![start.fg(AMBER).bold(), format!("{part}{more}").bold()]),
                row(top, 1),
            );
            top += 1;
        }
        if wide {
            let count = (split - top)
                .saturating_sub(u16::try_from(total).unwrap_or(u16::MAX))
                .min(2);
            let mut recent = view.lines[index + 1..]
                .iter()
                .rev()
                .filter(|e| matches!(e, Entry::Tool(_)))
                .filter_map(|e| entry_rows(e, w, view.display, false).into_iter().next())
                .take(usize::from(count))
                .collect::<Vec<_>>();
            recent.reverse();
            for line in recent {
                put(buf, line, row(top, 1));
                top += 1;
            }
        }
    }
    // Leave the decision and its complete scrollable payload accessible on short screens.
    let context_height = split.saturating_sub(top).saturating_sub(4).min(4);
    if context_height > 0
        && let Some(context) = retry_context(view.lines, decision, l, w)
    {
        for line in retry_rows(&context, w, usize::from(context_height)) {
            put(buf, line, row(top, 1));
            top += 1;
        }
    }
    if command.is_some() && wide {
        top = top
            .max(split.saturating_sub(u16::try_from(total).unwrap_or(u16::MAX).saturating_add(1)));
    }
    let height = usize::from(split - top);
    let start = decision
        .position
        .get()
        .unwrap_or_default()
        .min(total.saturating_sub(height));
    if command.is_some() {
        let mut flags = Vec::new();
        if command.is_some_and(|c| c.proxy) {
            flags.push(l.text("Download proxy", "下载代理").to_string());
        }
        if total > height {
            flags.push(format!("{}–{}/{}", start + 1, start + height, total));
        }
        if !flags.is_empty() {
            put(
                buf,
                Line::from(flags.join(" · ")).fg(AMBER).bold(),
                row(split, 1),
            );
        }
    }
    let mut rows = match review {
        Some(doc) => {
            let (offset, rows) = doc.viewport(decision.position.get(), height);
            decision.position.set(Some(offset));
            rows
        }
        None => {
            decision.position.set(Some(start));
            fallback
                .into_iter()
                .skip(start)
                .take(height)
                .map(|part| Line::from(part.to_string()))
                .collect()
        }
    };
    if view.display.theme == Theme::Dark {
        for line in &mut rows {
            if matches!(line.style.fg, Some(AQUA | FAILURE)) {
                line.push_span(" ".repeat(w.saturating_sub(line.width())));
            }
            match line.style.fg {
                Some(AQUA) => line.style = line.style.bg(Color::Rgb(22, 48, 40)),
                Some(FAILURE) => line.style = line.style.bg(Color::Rgb(59, 31, 37)),
                _ => {}
            }
        }
    }
    put(buf, Paragraph::new(rows), row(top, split - top));
    Some(cursor)
}
