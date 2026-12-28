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
            file.push_span(format!("   +{}", stat.added).fg(AQUA));
            file.push_span(format!("  -{}", stat.removed).fg(FAILURE));
        }
        if report.changed.len() == 1 && title.width() + file.width() + 2 <= width {
            title.push_span(" ".repeat(width - title.width() - file.width()));
            title.spans.extend(file.spans);
        } else if file.width() <= width {
            paths.push(file);
        } else {
            labeled(&mut paths, width, "", &name, MUTED);
            if let Some(stat) = stats {
                paths.push(Line::from(vec![
                    format!("+{}", stat.added).fg(AQUA),
                    format!("  -{}", stat.removed).fg(FAILURE),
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
            &format!("{}  ·  {}", missing.requirement, missing.command),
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
        }
        Entry::User { message, goal } => {
            let id = format!("#{message}");
            let text = goal.as_deref().unwrap_or_default();
            if !text.is_empty()
                && !text.contains('\n')
                && safe(text).width() + id.width() + 5 <= width
            {
                let gap = width - safe(text).width() - id.width() - 3;
                rows.push(Line::from(vec![
                    "❯  ".fg(AMBER).bold(),
                    safe(text).into_owned().bold(),
                    " ".repeat(gap).into(),
                    id.fg(MUTED),
                ]));
            } else {
                labeled(&mut rows, width, &format!("❯ {id}"), text, AMBER);
            }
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
                        format!("{}  ·  {}", check.requirement, check.command)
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
        Entry::Tool(tool) => {
            let (mark, color) = match tool.ok {
                Some(true) => ("✓", AQUA),
                Some(false) => ("×", FAILURE),
                None if tool.active_since().is_some() => ("●", AMBER),
                None => ("○", MUTED),
            };
            let command = tool.command.as_ref().filter(|c| !c.text.is_empty());
            let text = if let Some(command) = command {
                let line = command.text.lines().next().unwrap_or_default();
                format!("{} · {}", safe(&tool.name), safe(line))
            } else if tool.effects.is_empty() {
                safe(&tool.name).into_owned()
            } else {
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
            };
            let text = if tool.pending_check {
                format!("{text} · {}", l.text("pending verification", "待验证"))
            } else {
                text
            };
            labeled(&mut rows, width, &format!("├─ {mark}"), &text, color);
            if let Some(duration) = tool.elapsed {
                let time = timing(duration, tool.wait, l);
                if let Some(line) = rows.first_mut()
                    && line.width() + time.width() < width
                {
                    line.push_span(" ".repeat(width - line.width() - time.width()));
                    line.push_span(time.fg(MUTED));
                } else if !tool.wait.is_zero() {
                    labeled(&mut rows, width, "", &time, MUTED);
                }
            }
        }
    }
    rows
}
