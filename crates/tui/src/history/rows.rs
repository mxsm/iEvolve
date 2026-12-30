//! Each item turns into rows for a width. It does not know where they appear.
use super::Entry;
use crate::{
    DisplayOptions, Theme,
    motion::AMBER,
    text::{AQUA, FAILURE, MUTED, continued, labeled, safe},
};
use ratatui::{
    style::{Color, Stylize},
    text::Line,
};
use unicode_width::UnicodeWidthStr;

pub(crate) fn effect(e: &ievolve_core::Effect, l: crate::Language) -> String {
    use ievolve_core::Effect::*;
    match e {
        Read(path) => format!(
            "{} {}",
            l.text("Read", "读取"),
            safe(&path.to_string_lossy())
        ),
        Write(path) => format!(
            "{} {}",
            l.text("Write", "写入"),
            safe(&path.to_string_lossy())
        ),
        Execute { program, args } => format!(
            "{} {} {}",
            l.text("Run", "执行"),
            safe(program),
            safe(&args.join(" "))
        ),
        Connect { host, port } => format!("{} {}:{port}", l.text("Connect", "连接"), safe(host)),
        Unknown => l.text("Unknown effect", "未知影响").into(),
    }
}

pub(crate) fn verdict(v: ievolve_core::Verdict, lang: crate::Language) -> (&'static str, Color) {
    use ievolve_core::Verdict::*;
    match v {
        Passed => (lang.text("✓ Project checks passed", "✓ 项目检查通过"), AQUA),
        Failed => (
            lang.text("× Project checks failed", "× 项目检查失败"),
            FAILURE,
        ),
        NotVerified => (lang.text("○ Not verified", "○ 未验证"), AMBER),
    }
}

pub(crate) fn report_lines(
    report: &crate::history::Report,
    width: usize,
    l: crate::Language,
) -> Vec<Line<'static>> {
    let mut rows = Vec::new();
    let (passed, total) = report.counts();
    let (label, color) = verdict(report.display_verdict(), l);
    let count = if total > 0 {
        format!("   {passed}/{total}")
    } else {
        String::new()
    };
    let mut title = Line::from(format!("{label}{count}")).fg(color).bold();
    let mut paths = vec![];
    for path in &report.changed {
        let name = safe(path);
        let mut file = Line::from(name.to_string().bold());
        let stats = report.stats.iter().find(|s| s.path == *path);
        if let Some(stat) = stats {
            file.push_span(format!("  +{}", stat.added).fg(AQUA));
            file.push_span(format!(" -{}", stat.removed).fg(FAILURE));
        }
        if report.changed.len() == 1 && title.width() + file.width() + 2 <= width {
            title.push_span("  ");
            title.spans.extend(file.spans);
        } else if file.width() <= width {
            paths.push(file);
        } else {
            labeled(&mut paths, width, "", &name, MUTED);
            if let Some(stat) = stats {
                paths.push(Line::from(vec![
                    format!("+{}", stat.added).fg(AQUA),
                    format!(" -{}", stat.removed).fg(FAILURE),
                ]));
            }
        }
    }
    if title.width() > width {
        labeled(&mut rows, width, "", &format!("{label}{count}"), color);
    } else {
        rows.push(title);
    }
    if report.display_verdict() == ievolve_core::Verdict::Passed
        && let Some(repair) = &report.repair
    {
        let count = |counts: Option<(u32, u32)>| {
            counts.map_or_else(String::new, |(p, t)| format!("{p}/{t} "))
        };
        let edit = repair.edit.as_deref().unwrap_or(l.text("Edited", "已修改"));
        let trail = format!(
            "{}{} → {edit} → {}{}",
            count(repair.failed),
            l.text("Failed", "失败"),
            count(repair.passed),
            l.text("Passed", "通过")
        );
        labeled(&mut rows, width, "", &trail, AQUA);
    }
    rows.extend(paths);
    for receipt in &report.checks {
        if let Some((p, n)) = crate::checks::evidence(receipt).counts {
            rows.push(
                Line::from(format!(
                    "  Node · {p}/{n} {}",
                    l.text("tests passed", "用例通过")
                ))
                .fg(MUTED),
            );
        }
        let (mark, tint) = match receipt.verdict {
            ievolve_core::Verdict::Passed => ("✓", AQUA),
            ievolve_core::Verdict::Failed => ("×", FAILURE),
            ievolve_core::Verdict::NotVerified => ("○", AMBER),
        };
        labeled(&mut rows, width, mark, &receipt.check.requirement, tint);
        labeled(&mut rows, width, "  $", &receipt.check.command, MUTED);
    }
    for missing in report.missing() {
        labeled(
            &mut rows,
            width,
            "○",
            &format!(
                "{}  ·  {}  ·  {}",
                missing.requirement,
                missing.shell.name(),
                missing.command
            ),
            AMBER,
        );
    }
    if total > 0 {
        let note = l.text(
            "Only the listed checks are covered.",
            "仅覆盖上面列出的检查。",
        );
        rows.push(Line::from(note).fg(MUTED));
    }
    rows
}

pub(crate) fn timing(
    total: std::time::Duration,
    wait: std::time::Duration,
    l: crate::Language,
) -> String {
    let format_duration = |d: std::time::Duration| {
        if d.as_millis() < 1000 {
            format!("{} ms", d.as_millis())
        } else {
            format!("{:.1}s", d.as_secs_f32())
        }
    };
    if wait.is_zero() {
        return format!("{} {}", l.text("total", "总计"), format_duration(total));
    }
    let work = format_duration(total.saturating_sub(wait));
    let wait = format_duration(wait);
    format!(
        "{} {work} · {} {wait}",
        l.text("work", "处理"),
        l.text("approval wait", "等待授权")
    )
}

/// Lines of output and changed lines under a finished call. The transcript
/// page has the rest.
const OUTPUT: usize = 5;
const CHANGED: usize = 8;
const FILES: usize = 5;
/// The indent of rows below a call.
const INDENT: &str = "      ";

/// What a call does, on one line if possible.
fn call(tool: &super::Tool, l: crate::Language) -> String {
    if let Some(command) = tool.command.as_ref().filter(|c| !c.text.is_empty()) {
        let verb = match tool.name.as_str() {
            "shell" => l.text("Run", "执行"),
            name => name,
        };
        return format!("{} {}", safe(verb), command.text);
    }
    if tool.effects.is_empty() {
        return safe(&tool.name).into_owned();
    }
    let effects = tool
        .effects
        .iter()
        .map(|e| effect(e, l))
        .collect::<Vec<_>>()
        .join(" · ");
    if tool.effects.contains(&ievolve_core::Effect::Unknown) {
        format!("{} · {effects}", safe(&tool.name))
    } else {
        effects
    }
}

fn tool_rows(
    tool: &super::Tool,
    width: usize,
    display: DisplayOptions,
    audit: bool,
) -> Vec<Line<'static>> {
    let l = display.language;
    let mut rows = Vec::new();
    let (mark, color) = match tool.ok {
        Some(true) => ("✓", AQUA),
        Some(false) => ("×", FAILURE),
        None if tool.active_since().is_some() => ("●", AMBER),
        None => ("○", MUTED),
    };
    let title = format!("├─ {mark}");
    let ran = tool.command.as_ref().is_some_and(|c| !c.text.is_empty());
    let mut facts = Line::default();
    if let ([edit], false) = (tool.edits.as_slice(), ran) {
        edit.count(&mut facts);
    }
    // Printed rows cannot drop this note later. There, the report follows.
    if tool.pending_check && display.screen == crate::Screen::Full {
        let note = l.text("pending verification", "待验证");
        facts.push_span(format!(" · {note}"));
    }
    let result = tool.command.as_ref().and_then(|c| c.result.as_ref());
    if let Some(exit) = result.and_then(|r| r.exit).filter(|code| *code != 0) {
        facts.push_span(format!(" · {} {exit}", l.text("exit", "退出码")).fg(FAILURE));
    }
    if let Some(duration) = tool.elapsed {
        facts.push_span(format!(" · {}", timing(duration, tool.wait, l)).fg(MUTED));
    }
    let what = call(tool, l);
    let mut lines = what.lines();
    let first = lines.next().unwrap_or_default();
    let room = width.saturating_sub(title.width() + 2);
    if ran && !audit {
        // Keep the start of the command and the facts on one line.
        let more = if lines.next().is_some() { " …" } else { "" };
        let left = room.saturating_sub(facts.width() + more.len());
        let left = if left < 16 {
            room - more.len().min(room)
        } else {
            left
        };
        let text = crate::text::start(&safe(first), left.max(1)) + more;
        labeled(&mut rows, width, &title, &text, color);
    } else {
        labeled(&mut rows, width, &title, &what, color);
    }
    if facts.width() > 0 {
        match rows.last_mut() {
            Some(row) if row.width() + facts.width() <= width => row.spans.extend(facts.spans),
            _ => {
                let text = facts.to_string();
                let text = text.trim_start_matches([' ', '·']);
                let indent = if width < 24 { "" } else { INDENT };
                for part in crate::text::wrap(text, width.saturating_sub(indent.len()).max(1)) {
                    rows.push(Line::from(format!("{indent}{part}")).fg(MUTED));
                }
            }
        }
    }
    // A row under the call. The first one is connected to it.
    let start = rows.len();
    let mut body = |line: Line<'static>| {
        let gutter = if rows.len() == start {
            "   └─ "
        } else {
            INDENT
        };
        let mut spans = vec![gutter.fg(MUTED)];
        let style = line.style;
        spans.extend(line.spans.into_iter().map(|span| span.patch_style(style)));
        rows.push(Line::from(spans));
    };
    let room = width.saturating_sub(INDENT.len()).max(1);
    if let Some(result) = result {
        let output: Vec<_> = result.output.lines().collect();
        let first = if audit {
            0
        } else {
            output.len().saturating_sub(OUTPUT)
        };
        let hidden = result.hidden + first;
        if hidden > 0 {
            let note = match (audit, l) {
                (true, crate::Language::English) => {
                    format!("… {hidden} earlier lines were not kept")
                }
                (true, crate::Language::Chinese) => format!("… 更早的 {hidden} 行没有保留"),
                (false, crate::Language::English) => format!("… {hidden} earlier lines · Ctrl+T"),
                (false, crate::Language::Chinese) => format!("… 前面还有 {hidden} 行 · Ctrl+T"),
            };
            for part in crate::text::wrap(&note, room) {
                body(Line::from(part.to_owned()).fg(MUTED));
            }
        }
        for line in &output[first..] {
            let line = safe(line);
            if audit {
                for part in crate::text::wrap(&line, room) {
                    body(Line::from(part.to_owned()));
                }
            } else {
                body(Line::from(crate::text::start(&line, room)));
            }
        }
    }
    let files = if audit { usize::MAX } else { FILES };
    for edit in tool.edits.iter().take(files) {
        // The first line already names the file that an edit tool changed.
        if ran || tool.edits.len() > 1 {
            body(edit.title());
            if !audit {
                continue;
            }
        }
        let (lines, hidden) = edit.rows(room, (!audit).then_some(CHANGED));
        for line in lines {
            body(line);
        }
        if hidden > 0 {
            let page = if audit { "/diff" } else { "Ctrl+T" };
            let note = format!("{} · {page}", crate::changes::more(hidden, l));
            body(Line::from(crate::text::start(&note, room)).fg(MUTED));
        }
    }
    if let Some(more) = tool.edits.len().checked_sub(files).filter(|n| *n > 0) {
        let note = match l {
            crate::Language::English => format!("… {more} more files · Ctrl+T"),
            crate::Language::Chinese => format!("… 另有 {more} 个文件 · Ctrl+T"),
        };
        body(Line::from(note).fg(MUTED));
    }
    rows
}

fn reply_title(entry: &Entry, l: crate::Language) -> &'static str {
    if matches!(entry, Entry::Thinking(_)) {
        l.text("Thinking", "思考")
    } else {
        l.text("● Model note", "● 模型说明")
    }
}

/// The rows of an entry whose text is partly written already. Only a reply can
/// be split, and only at the end of a line.
pub(super) fn part(
    entry: &Entry,
    bytes: std::ops::Range<usize>,
    width: usize,
    display: DisplayOptions,
) -> Vec<Line<'static>> {
    let Some(text) = entry.text() else {
        return entry_rows(entry, width, display, false);
    };
    let part = &text[bytes.start..bytes.end.min(text.len())];
    let title = reply_title(entry, display.language);
    if bytes.start > 0 {
        if part.is_empty() {
            return vec![];
        }
        return continued(width, title, part);
    }
    let mut rows = Vec::new();
    labeled(&mut rows, width, title, part, MUTED);
    rows
}

pub(crate) fn entry_rows(
    entry: &Entry,
    width: usize,
    display: DisplayOptions,
    audit: bool,
) -> Vec<Line<'static>> {
    let mut rows = Vec::new();
    let l = display.language;
    match entry {
        Entry::Label { label, .. } if !audit && matches!(label.as_str(), "Review" | "Usage") => {}
        Entry::Label { label, text } => {
            let color = match label.as_str() {
                "Error" => FAILURE,
                "Review" | "Question" | "Stopped" => AMBER,
                "Agent" | "Changes" | "Fork" | "Model" => AQUA,
                _ => MUTED,
            };
            let key = match label.as_str() {
                "Agent" => l.text("Agent", "智能体"),
                "Changes" => l.text("Changes", "变更"),
                "Commands" => l.text("Commands", "命令"),
                "Fork" => l.text("Fork", "分支"),
                "Review" => l.text("Review", "审查"),
                "Question" => l.text("Question", "提问"),
                "Error" => l.text("Error", "错误"),
                "Stopped" => l.text("Stopped", "已停止"),
                "Model" => l.text("Model", "模型"),
                "Memory" => l.text("Memory", "记忆"),
                "Pack" => l.text("Pack", "能力包"),
                "Usage" => l.text("Usage", "用量"),
                "Plan" => l.text("Plan", "计划"),
                "You" => l.text("You", "你"),
                "Summary" => l.text("Summary", "摘要"),
                "Notice" => l.text("Notice", "提示"),
                _ => label,
            };
            labeled(&mut rows, width, key, &text.render(l), color);
            if !audit && label == "Summary" && rows.len() > OUTPUT + 1 {
                let hidden = rows.len() - OUTPUT;
                rows.truncate(OUTPUT);
                rows.push(
                    Line::from(match l {
                        crate::Language::English => format!("… {hidden} more rows · Ctrl+T"),
                        crate::Language::Chinese => format!("… 另有 {hidden} 行 · Ctrl+T"),
                    })
                    .fg(MUTED),
                );
            }
        }
        Entry::User { message, goal } => {
            let text = goal.as_deref().unwrap_or_default().replace('\t', "    ");
            labeled(&mut rows, width, &format!("❯ #{message}"), &text, AMBER);
            if display.theme == Theme::Dark {
                for row in &mut rows {
                    row.style = row.style.bg(Color::Rgb(34, 36, 42));
                }
            }
        }
        Entry::Text(text) | Entry::Thinking(text) => {
            labeled(&mut rows, width, reply_title(entry, l), text, MUTED)
        }
        Entry::Acceptance(checks) => {
            for check in checks {
                labeled(
                    &mut rows,
                    width,
                    l.text("Planned", "计划检查"),
                    &if audit {
                        format!(
                            "{}  ·  {}  ·  {}",
                            check.requirement,
                            check.shell.name(),
                            check.command
                        )
                    } else {
                        check.requirement.clone()
                    },
                    MUTED,
                );
            }
        }
        Entry::Checked(result, wait) => {
            let (state, color) = match result.verdict {
                ievolve_core::Verdict::Passed => (l.text("✓ Check passed", "✓ 检查通过"), AQUA),
                ievolve_core::Verdict::Failed => (l.text("× Check failed", "× 检查失败"), FAILURE),
                ievolve_core::Verdict::NotVerified => (l.text("○ Not verified", "○ 未验证"), AMBER),
            };
            let failure = (!audit && result.verdict == ievolve_core::Verdict::Failed)
                .then(|| crate::checks::evidence(result));
            let title = match failure.as_ref().and_then(|e| e.counts) {
                Some((p, n)) => format!("├─ {state} · {p}/{n}"),
                None => format!("├─ {state}"),
            };
            labeled(
                &mut rows,
                width,
                &title,
                &format!(
                    "{}  ·  {}",
                    result.check.requirement,
                    timing(
                        std::time::Duration::from_millis(result.duration_ms),
                        *wait,
                        l
                    )
                ),
                color,
            );
            if let Some(proof) = &result.evidence {
                let status = |v| match v {
                    ievolve_core::Verdict::Passed => l.text("passed", "通过"),
                    ievolve_core::Verdict::Failed => l.text("failed", "失败"),
                    ievolve_core::Verdict::NotVerified => l.text("not verified", "未验证"),
                };
                if let Some(first) = &proof.original {
                    labeled(
                        &mut rows,
                        width,
                        "   ·",
                        &format!(
                            "{} {} · {} {}",
                            l.text("Original tests", "原测试"),
                            status(first.verdict),
                            l.text("Proposed tests", "候选测试"),
                            status(proof.candidate.verdict)
                        ),
                        color,
                    );
                }
                if let Some(files) = &proof.files {
                    for (label, paths) in [
                        (l.text("Review required", "需复核"), &files.review),
                        (l.text("Changed tests", "已改测试"), &files.changed),
                        (l.text("Added tests", "新增测试"), &files.added),
                        (l.text("New helpers", "新增辅助文件"), &files.helpers),
                    ] {
                        if !paths.is_empty() {
                            labeled(
                                &mut rows,
                                width,
                                "   ·",
                                &format!("{label} {paths:?}"),
                                MUTED,
                            );
                        }
                    }
                }
            }
            if !audit && result.verdict == ievolve_core::Verdict::Passed {
                return rows;
            }
            if let Some(evidence) = failure {
                if !evidence.reason.is_empty() {
                    labeled(&mut rows, width, "   └─", &evidence.reason, FAILURE);
                }
                return rows;
            }
            labeled(&mut rows, width, "   $", &result.check.command, MUTED);
            if !result.output.is_empty() {
                let start = rows.len();
                labeled(&mut rows, width, "   └─", &result.output, color);
                if result.verdict != ievolve_core::Verdict::Passed {
                    for row in &mut rows[start..] {
                        row.style = row.style.fg(color);
                    }
                }
            }
        }
        Entry::Summary(report) => rows = report_lines(report, width, l),
        Entry::Tool(tool) => rows = tool_rows(tool, width, display, audit),
    }
    rows
}
