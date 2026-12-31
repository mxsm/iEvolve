//! One action that waits for a decision, with everything needed to judge it.
use super::editor;
use crate::{
    Theme,
    decision::Decision,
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
    decision: &Decision,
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
    decision: &Decision,
) -> Option<Position> {
    let l = view.display.language;
    let w = usize::from(area.width);
    let row = |y, h| Rect::new(area.x, y, area.width, h);
    let bottom = area.bottom();
    // Every choice stays readable. Shorten the words before the request.
    let labels = |short| decision.labels(l, short);
    let list = |labels: Vec<&'static str>| {
        let selected = (view.ready && !decision.explaining).then_some(decision.selected);
        crate::list::choices(labels, selected, w, view.display)
    };
    let mut choices = list(labels(false));
    // A pane has no header and is only as tall as it needs.
    let around = if view.inline { 8 } else { 14 };
    if w < 50 || choices.len() + around > usize::from(area.height) {
        choices = list(labels(true));
    }
    // The rule, the question and the keys, and three rows of the request.
    let fixed = choices.len() + 3;
    let can_read = w >= 32 && usize::from(area.height) >= fixed + 3;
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
    let wide = w >= 70 && usize::from(area.height) >= around + 4;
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
    let note = if !wide {
        None
    } else if command.is_some() {
        Some(l.text(
            "Runs locally with your file and network access.",
            "命令会以当前用户身份在本机运行，可访问文件和网络。",
        ))
    } else if decision.file_only {
        Some(l.text(
            "This approval covers one edit. Checks run separately.",
            "仅批准本次修改。验收检查将单独运行。",
        ))
    } else if file.is_some() {
        Some(l.text(
            "Verification commands require a separate decision.",
            "验证命令将单独请求批准。",
        ))
    } else {
        None
    };
    let split = bottom - (fixed + usize::from(note.is_some())) as u16;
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
                "Run locally with your file and network access?",
                "允许在本机使用你的文件和网络权限运行这条检查吗？",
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
    let mut next = split + 2;
    if let Some(note) = note {
        put(buf, Line::from(note).fg(MUTED), row(next, 1));
        next += 1;
    }
    let cursor = if decision.explaining {
        let title = l.text(
            "Why not? Enter sends, Esc goes back.",
            "为什么不允许？Enter 提交原因，Esc 返回。",
        );
        put(buf, Line::from(crate::text::start(title, w)), row(next, 1));
        editor(buf, view, row(next + 1, bottom - next - 2), AMBER)
    } else {
        // Show where the next key goes, also to screen readers.
        let selected = choices.iter().position(|(i, _)| *i == decision.selected);
        let y = next + selected.unwrap_or_default() as u16;
        let rows: Vec<_> = choices.into_iter().map(|(_, line)| line).collect();
        put(buf, Paragraph::new(rows), row(next, bottom - next - 1));
        Position::new(area.x, y)
    };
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
    let offset = decision.position.get().unwrap_or_default();
    let hidden = total.saturating_sub(offset + height);
    let mut flags = Vec::new();
    if decision.file_only && !wide {
        flags.push(l.text("One edit", "仅本次修改").to_string());
    }
    if command.is_some_and(|c| c.proxy) {
        flags.push(l.text("Download proxy", "下载代理").to_string());
    }
    if offset > 0 {
        flags.push(format!("↑ {offset}"));
    }
    if hidden > 0 {
        let lines = match (l, hidden) {
            (crate::Language::Chinese, n) => format!("↓ 还有 {n} 行 · PgDn"),
            (_, 1) => "↓ 1 more line · PgDn".into(),
            (_, n) => format!("↓ {n} more lines · PgDn"),
        };
        flags.push(lines);
    }
    if command.is_some() {
        flags.push(ievolve_core::CheckShell::native().name().to_string());
    }
    if !flags.is_empty() {
        let text = format!("{} ", crate::text::start(&flags.join(" · "), w - 1));
        put(buf, Line::from(text).fg(AMBER).bold(), row(split, 1));
    }
    let mut keys = vec![
        ("↑↓", l.text("Select", "选择")),
        ("Enter", l.text("Confirm", "确定")),
    ];
    if total > height {
        keys.push(("PgUp/PgDn", l.text("Scroll", "滚动")));
    }
    if let Some(doc) = review {
        let label = match (decision.full, doc.stats) {
            (true, _) => l.text("Diff", "差异"),
            (false, None) => "",
            (false, Some(_)) => l.text("Full", "原文"),
        };
        keys.push(("F2", label));
    } else if command.is_some() {
        let label = if decision.full {
            l.text("Command", "命令")
        } else {
            l.text("Raw", "原文")
        };
        keys.push(("F2", label));
    }
    if !decision.explaining {
        keys.push(("Tab", l.text("Refuse with a reason", "写明拒绝原因")));
        put(buf, key_line(&keys, w), row(bottom - 1, 1));
    }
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

/// The keys with their meaning, or fewer words if they do not fit.
fn key_line(keys: &[(&'static str, &'static str)], width: usize) -> Line<'static> {
    let line = |keys: &[(&'static str, &'static str)], words: bool| {
        let mut line = Line::default();
        for (key, label) in keys {
            if line.width() > 0 {
                line.push_span(if words { "   " } else { "  " });
            }
            line.push_span((*key).fg(AQUA));
            if words && !label.is_empty() {
                line.push_span(format!(" {label}").fg(MUTED));
            }
        }
        line
    };
    let long = line(keys, true);
    if long.width() <= width {
        long
    } else {
        line(keys, false)
    }
}
