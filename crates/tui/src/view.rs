use crate::transcript::Entry;
use crate::{DisplayOptions, Status, Theme};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::Paragraph,
};
use std::borrow::Cow;
use unicode_width::UnicodeWidthStr;

const AQUA: Color = Color::Rgb(83, 222, 188);
use crate::motion::{AMBER, MotionFrame};
const MUTED: Color = Color::Rgb(147, 163, 182);
const RULE: Color = Color::Rgb(69, 85, 102);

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
    pub menu: Option<crate::input::Menu>,
    pub lines: &'a [Entry],
    pub input: &'a str,
    pub cursor: usize,
    pub jobs: &'a [String],
    pub queued: usize,
    pub display: DisplayOptions,
    pub scroll: usize,
    pub audit: bool,
}

// Only the transcript renderer interprets newlines. Never forward terminal
// controls or Unicode direction overrides, even in a path or job description.
pub(super) fn safe(text: &str) -> Cow<'_, str> {
    let escape = |c: char| {
        c.is_control()
            || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{206f}' | '\u{feff}')
    };
    if !text.chars().any(escape) {
        return Cow::Borrowed(text);
    }
    let mut out = String::new();
    for ch in text.chars() {
        if escape(ch) {
            out.extend(ch.escape_default());
        } else {
            out.push(ch);
        }
    }
    Cow::Owned(out)
}

// Split on terminal cells, preserving indentation and grapheme clusters.
fn wrap(text: &str, width: usize) -> Vec<&str> {
    let span = Span::raw(text);
    let (mut start, mut end, mut cells) = (0, 0, 0);
    let mut rows = Vec::new();
    for glyph in span.styled_graphemes(Style::default()) {
        let size = glyph.symbol.width();
        if cells > 0 && cells + size > width {
            rows.push(&text[start..end]);
            start = end;
            cells = 0;
        }
        cells += size;
        end += glyph.symbol.len();
    }
    rows.push(&text[start..]);
    rows
}

fn tail(text: &str, width: usize) -> (&str, usize) {
    let mut cells = text.width();
    let mut start = 0;
    for glyph in Span::raw(text).styled_graphemes(Style::default()) {
        if cells <= width {
            break;
        }
        start += glyph.symbol.len();
        cells = cells.saturating_sub(glyph.symbol.width());
    }
    (&text[start..], cells)
}

fn project_name(path: &str) -> String {
    let name = path
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(path);
    safe(name).into_owned()
}

fn clipped(s: &str, width: usize) -> String {
    if s.width() > width {
        format!("…{}", tail(s, width.saturating_sub(1)).0)
    } else {
        s.to_string()
    }
}

fn atom(nucleus: Color) -> Vec<Line<'static>> {
    const PIXELS: [&[u8; 16]; 14] = [
        b"    ##    ##    ",
        b"   #  #  #  #   ",
        b"   #   ##   #   ",
        b"   #  ####  #   ",
        b"  ####    ####  ",
        b" #  #      #  # ",
        b"#   #  **  #   #",
        b"#   #  **  #   #",
        b" #  #      #  # ",
        b"  ####    ####  ",
        b"   #  ####  #   ",
        b"   #   ##   #   ",
        b"   #  #  #  #   ",
        b"    ##    ##    ",
    ];
    PIXELS
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            let mut line = Line::default();
            for (&a, &b) in pair[0].iter().zip(pair[1]) {
                let span = match (a, b) {
                    (b'*', _) => "█".fg(nucleus),
                    (b'#', b'#') => "█".fg(AQUA),
                    (b'#', _) => "▀".fg(AQUA),
                    (_, b'#') => "▄".fg(AQUA),
                    _ => " ".into(),
                };
                line.push_span(span);
            }
            line
        })
        .collect()
}

fn welcome(view: &View<'_>, width: usize) -> Vec<Line<'static>> {
    let l = view.display.language;
    let mut rows = atom(view.motion.nucleus);
    rows[0].push_span("   iEvolve".fg(AQUA).bold());
    rows[0].push_span(concat!("  v", env!("CARGO_PKG_VERSION")).fg(MUTED));
    let permission = match view.mode {
        "ask" => l.text("ask · confirm each action", "ask · 逐次确认"),
        "auto" => l.text("auto · automatic", "auto · 自动"),
        "plan" => l.text("plan · propose first", "plan · 先出计划"),
        _ => l.text("read-only · no edits", "read-only · 只读"),
    };
    for (i, key, value) in [
        (2, l.text("Project", "项目"), safe(view.project)),
        (4, l.text("Model", "模型"), safe(view.model)),
        (6, l.text("Mode", "权限"), Cow::Borrowed(permission)),
    ] {
        rows[i].push_span(format!("   {key}{}", " ".repeat(9 - key.width())).fg(MUTED));
        rows[i].push_span(clipped(&value, width.saturating_sub(28)));
    }
    let name = project_name(view.project);
    let title = if view.mode == "read-only" {
        format!("{}{}", l.text("Ask about ", "询问项目 "), name)
    } else if l == crate::Language::Chinese {
        format!("今天想在 {name} 里做什么？")
    } else {
        format!("What would you like to do in {name}?")
    };
    let tip = if name == "js-cart" && view.mode != "read-only" {
        l.text(
            "Try  Make totalCents() return 0 without arguments",
            "试试  让 totalCents() 在没有参数时返回 0",
        )
    } else {
        l.text(
            "Try  Explain how this project works",
            "试试  介绍一下这个项目的工作原理",
        )
    };
    rows.extend([
        Line::default(),
        Line::from(title).bold(),
        Line::from(tip).fg(MUTED),
    ]);
    rows
}

fn header(view: &View<'_>, width: usize) -> Vec<Line<'static>> {
    let l = view.display.language;
    let watch = view.status == Status::Watch;
    let role = if watch {
        l.text("watch", "旁观")
    } else {
        l.text("controller", "控制端")
    };
    let mode = if watch || view.status.reviewing() {
        "read-only"
    } else {
        view.mode
    };
    let state = if watch {
        String::new()
    } else {
        format!(" · {}", view.status.label(l))
    };
    let full = format!("{role}{state} · {mode}");
    let right = if full.width() + 13 <= width {
        full
    } else {
        format!("{role} {mode}")
    };
    // U+2723 has a text presentation. U+2733 can become a two-cell emoji in Windows Terminal.
    let brand = if view.display.theme == Theme::Mono || width < 40 {
        "iEvolve"
    } else {
        "✣  iEvolve"
    };
    let mut first = Line::from(brand.fg(AQUA).bold());
    let full_path = safe(view.project);
    let name = if full_path.width() + safe(view.model).width() + first.width() + right.width() + 10
        <= width
    {
        full_path.into_owned()
    } else {
        project_name(view.project)
    };
    if first.width() + right.width() + name.width() + 5 <= width {
        first.push_span(format!("  {name}").fg(MUTED));
    }
    let model = safe(view.model);
    let inline = first.width() + right.width() + model.width() + 5 <= width;
    if inline {
        let gap = width.saturating_sub(first.width() + right.width() + model.width() + 3);
        first.push_span(format!("{}{model}", " ".repeat(gap)).fg(MUTED));
    }
    first.push_span(" ".repeat(width.saturating_sub(first.width() + right.width()).max(1)));
    first.push_span(right.fg(if watch || view.status.prompt(l).is_some() {
        AMBER
    } else {
        AQUA
    }));
    let mut rows = vec![first];
    if !inline {
        rows.push(Line::from(clipped(&model, width)).fg(MUTED));
    }
    if let Some(id) = view.session {
        let id = safe(id);
        let key = l.text("session  ", "会话  ");
        let label = if width >= id.width() + key.width() {
            key
        } else {
            ""
        };
        let value = format!("{label}{id}");
        rows.extend(
            wrap(&value, width)
                .into_iter()
                .map(|s| Line::from(s.to_owned()).fg(MUTED)),
        );
    } else {
        rows.push(Line::from(clipped(&safe(view.project), width)).fg(MUTED));
    }
    for (index, job) in view.jobs.iter().enumerate() {
        let key = if index == 0 {
            format!("{} {}  ", l.text("jobs", "任务"), view.jobs.len())
        } else {
            "        ".into()
        };
        rows.push(Line::from(vec![
            key.fg(AQUA).bold(),
            safe(job).into_owned().into(),
        ]));
    }
    rows
}

const FAILURE: Color = Color::Rgb(255, 144, 132);

fn effect(e: &ievolve_core::Effect, l: crate::Language) -> String {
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

fn labeled(rows: &mut Vec<Line<'static>>, width: usize, title: &str, text: &str, color: Color) {
    let clean = safe(title);
    let gutter = if title.is_empty() || width < clean.width() + 5 {
        0
    } else {
        clean.width() + 2
    };
    if gutter == 0 && !title.is_empty() {
        rows.push(Line::from(clean.to_string()).fg(color).bold());
    }
    let first = rows.len();
    for line in text.split('\n') {
        let clean_text = safe(line);
        for part in wrap(&clean_text, width.saturating_sub(gutter)) {
            let label = if gutter == 0 {
                String::new()
            } else if rows.len() == first {
                format!("{clean}  ")
            } else {
                " ".repeat(gutter)
            };
            rows.push(Line::from(vec![
                label.fg(color).bold(),
                Span::raw(part.to_string()),
            ]));
        }
    }
}

fn verdict(v: ievolve_core::Verdict, lang: crate::Language) -> (&'static str, Color) {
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

fn report_lines(
    report: &crate::transcript::Report,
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

fn timing(total: std::time::Duration, wait: std::time::Duration, l: crate::Language) -> String {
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

fn entry_rows(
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
        Entry::Text(text) => labeled(
            &mut rows,
            width,
            l.text("● Model note", "● 模型说明"),
            text,
            MUTED,
        ),
        Entry::Thinking(text) => labeled(&mut rows, width, l.text("Thinking", "思考"), text, MUTED),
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

fn hints(view: &View<'_>, width: usize) -> Vec<Line<'static>> {
    let l = view.display.language;
    if width < 56
        && let Some(message) = view.undo
        && matches!(view.status, Status::Ready | Status::Editing)
    {
        return vec![Line::from(vec![
            "Enter ".fg(AQUA),
            l.text("send", "发送").fg(MUTED),
            "   PgUp   ".fg(MUTED),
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
            "F3",
            if view.audit {
                ("summary", "摘要")
            } else {
                ("details", "详情")
            },
        ));
    }
    keys.extend([
        ("PgUp/PgDn", ("scroll", "滚动")),
        ("Ctrl+C", ("quit", "退出")),
    ]);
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

fn editor(frame: &mut Frame<'_>, view: &View<'_>, row: Rect, tint: Color) -> Position {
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
    frame.render_widget(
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

/// Group the whole locale change, including cursor restoration, into one
/// synchronized update. Ordinary frames keep their existing output path.
pub(crate) fn present_frame<W: std::io::Write>(
    term: &mut ratatui::Terminal<ratatui::backend::CrosstermBackend<W>>,
    previous: crate::Language,
    view: View<'_>,
) -> std::io::Result<()> {
    use crossterm::terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate};
    if previous == view.display.language {
        return present(term, view);
    }
    #[cfg(windows)]
    if !crossterm::ansi_support::supports_ansi() {
        return present(term, view);
    }
    crossterm::queue!(term.backend_mut(), BeginSynchronizedUpdate)?;
    let painted = present(term, view);
    // End the update on a failed paint too, so the next frame is visible.
    let ended = crossterm::execute!(term.backend_mut(), EndSynchronizedUpdate);
    painted.and(ended)
}

// Ratatui shows the cursor before moving it. Keep it hidden across the
// buffer diff, then restore it at the editor, never at the last changed cell.
pub(crate) fn present<B: ratatui::backend::Backend>(
    term: &mut ratatui::Terminal<B>,
    view: View<'_>,
) -> Result<(), B::Error> {
    term.hide_cursor()?;
    let mut cursor = None;
    term.draw(|frame| cursor = draw(frame, view))?;
    if let Some(position) = cursor {
        term.set_cursor_position(position)?;
        term.show_cursor()?;
    }
    Ok(())
}

fn draw(frame: &mut Frame<'_>, view: View<'_>) -> Option<Position> {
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

fn commands(frame: &mut Frame<'_>, area: Rect, menu: &crate::input::Menu, display: DisplayOptions) {
    let l = display.language;
    let width = usize::from(area.width);
    let rows = usize::from(area.height.saturating_sub(2));
    let first = (menu.selected + 1).saturating_sub(rows);
    let mut lines = Vec::new();
    for (i, &name) in menu.names.iter().enumerate().skip(first).take(rows) {
        let description = match name {
            "model" => l.text("Switch model and reasoning effort", "切换模型与推理强度"),
            "permissions" => l.text("Change permissions", "修改权限模式"),
            "plan" => l.text("Plan before editing", "先出计划，再改文件"),
            "lang" => l.text("Switch language · en / zh-CN", "切换语言 · en / zh-CN"),
            "memory" => l.text("View project memory", "查看项目记忆"),
            #[cfg(feature = "learning")]
            "packs" => l.text("View project packs and history", "查看项目能力包和历史记录"),
            "remember" => l.text("Remember a project requirement", "记住一条项目要求"),
            "review" => l.text("Review Git changes read-only", "只读审查 Git 变更"),
            "skills" => l.text("Browse available skills", "浏览可用技能"),
            "compact" => l.text("Compact this session", "压缩当前会话"),
            "undo" => l.text("Restore the state before a message", "回到指定消息之前"),
            "fork" => l.text("Branch from a message", "从指定消息创建分支"),
            _ => "",
        };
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
    frame.render_widget(Paragraph::new(lines), area);
}

fn activity(view: &View<'_>) -> Line<'static> {
    use ievolve_runtime::Phase;
    let l = view.display.language;
    let label = if view.status == Status::Stopping {
        l.text("Stopping", "正在停止").to_string()
    } else if !view.motion.hide_tool
        && let Some(tool) = view.lines.iter().rev().find_map(|e| match e {
            Entry::Tool(t) if t.active_since().is_some() => Some(t),
            _ => None,
        })
    {
        format!("{} {}", l.text("Running", "正在执行"), safe(&tool.name))
    } else if view.streaming {
        l.text("Responding", "正在回复").into()
    } else {
        match view.phase {
            Phase::Working => l.text("Working", "处理中"),
            Phase::WaitingForModel => l.text("Waiting for model", "等待模型响应"),
            Phase::Repairing => l.text("Repairing", "正在修复"),
            Phase::Verifying => l.text("Verifying", "正在验证"),
        }
        .into()
    };
    let mark = view.motion.spinner.unwrap_or("●");
    let elapsed = view
        .motion
        .elapsed
        .map(|s| {
            let total = l.text("total", "总计");
            match view.motion.stage_seconds {
                Some(active) => format!(
                    "  ·  {} {active}s  ·  {total} {s}s",
                    l.text("stage", "阶段")
                ),
                None => format!("  ·  {total} {s}s"),
            }
        })
        .unwrap_or_default();
    Line::from(vec![
        format!("{mark} ").fg(AMBER),
        label.bold(),
        elapsed.fg(MUTED),
    ])
}

fn retry_context(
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
                if check.is_none_or(|cmd| crate::review::escaped(&result.check.command) == cmd) =>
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

fn retry_rows(context: &str, width: usize, limit: usize) -> Vec<Line<'static>> {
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

fn approval(
    frame: &mut Frame<'_>,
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
        frame.render_widget(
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
        let doc = crate::review::review(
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
    frame.render_widget(hints, row(bottom - 1, 1));
    frame.render_widget(Line::from("─".repeat(w)).fg(RULE), row(bottom - 2, 1));
    let cursor = editor(frame, view, row(bottom - 3, 1), AMBER);
    let split = bottom - if wide { 8 } else { 6 };
    frame.render_widget(Line::from("─".repeat(w)).fg(AMBER), row(split, 1));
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
    frame.render_widget(ask, row(split + 1, 1));
    let note = if wide {
        l.text(
            " grants this request only. Anything else declines.",
            " 仅批准本次操作，其他回答均拒绝。",
        )
    } else {
        l.text(" only to allow", " 才允许")
    };
    frame.render_widget(
        Line::from(vec![
            l.text("Type ", "手动输入 ").fg(MUTED),
            "yes".fg(AMBER).bold(),
            note.fg(MUTED),
        ]),
        row(split + 2, 1),
    );
    if wide && command.is_some() {
        frame.render_widget(
            Line::from(l.text(
                "Declining covers this command. Later commands ask one by one.",
                "拒绝只针对这条命令，之后的命令会逐条询问。",
            ))
            .fg(MUTED),
            row(split + 3, 1),
        );
    }
    if wide && file.is_some() {
        frame.render_widget(
            Line::from(l.text(
                "Verification commands require a separate decision.",
                "验证命令将单独请求批准。",
            ))
            .fg(MUTED),
            row(split + 3, 1),
        );
    }
    let mut top = area.y;
    if wide {
        if let Some(first) = header(view, w).into_iter().next() {
            frame.render_widget(first, row(top, 1));
        }
        top += 1;
        frame.render_widget(Line::from("─".repeat(w)).fg(RULE), row(top, 1));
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
            frame.render_widget(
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
                frame.render_widget(line, row(top, 1));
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
            frame.render_widget(line, row(top, 1));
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
            frame.render_widget(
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
    frame.render_widget(Paragraph::new(rows), row(top, split - top));
    Some(cursor)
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
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend, style::Color};
    use std::io;

    const ID: &str = "0123456789abcdef0123456789abcdef";
    fn sample<'a>() -> View<'a> {
        View {
            project: "project",
            model: "gpt-6.1-terra · medium · OpenAI",
            session: Some(ID),
            mode: "ask",
            status: Status::Running,
            undo: None,
            decision: None,
            motion: MotionFrame::default(),
            phase: ievolve_runtime::Phase::Working,
            streaming: false,
            lines: &[],
            input: "",
            cursor: 0,
            jobs: &[],
            queued: 0,
            images: true,
            attached: 1,
            menu: None,
            display: Default::default(),
            scroll: 0,
            audit: false,
        }
    }
    #[test]
    fn language_switch_groups_the_entire_approval_repaint() -> io::Result<()> {
        use crate::Language::{Chinese, English};
        use ratatui::{TerminalOptions, Viewport, backend::CrosstermBackend};
        for (previous, language) in [(English, Chinese), (Chinese, English), (Chinese, Chinese)] {
            let mut bytes = Vec::new();
            {
                let mut term = Terminal::with_options(
                    CrosstermBackend::new(&mut bytes),
                    TerminalOptions {
                        viewport: Viewport::Fixed(Rect::new(0, 0, 96, 26)),
                    },
                )?;
                let mut view = sample();
                view.display.language = language;
                view.status = Status::Approval;
                view.input = "ye";
                view.cursor = 2;
                let d = crate::decision::Decision::new(None, Default::default());
                view.decision = Some(&d);
                present_frame(&mut term, previous, view)?;
            }
            let output = String::from_utf8(bytes).map_err(io::Error::other)?;
            #[cfg(windows)]
            if !crossterm::ansi_support::supports_ansi() {
                assert!(!output.contains("?2026"));
                continue;
            }
            assert!(output.contains("ye") && output.contains("Enter"));
            if previous == language {
                assert!(!output.contains("?2026"));
            } else {
                assert!(output.starts_with("\x1b[?2026h\x1b[?25l"));
                assert!(output.ends_with("\x1b[?25h\x1b[?2026l"));
                assert_eq!(output.matches("?2026").count(), 2);
            }
        }
        Ok(())
    }

    #[test]
    fn animated_repaints_restore_the_editor_and_watch_hides_it() -> io::Result<()> {
        let mut term = Terminal::new(TestBackend::new(96, 26)).map_err(io::Error::other)?;
        let mut position = None;
        for glyph in ["⠋", "⠙", "⠹"] {
            let mut view = sample();
            view.motion.spinner = Some(glyph);
            view.input = "中文";
            view.cursor = view.input.len();
            present(&mut term, view).map_err(io::Error::other)?;
            let backend = term.backend();
            assert!(backend.cursor_visible());
            let p = backend.cursor_position();
            assert_eq!(*position.get_or_insert(p), p);
            assert_eq!(backend.buffer()[(p.x - 2, p.y)].symbol(), "文");
        }
        present(
            &mut term,
            View {
                status: Status::Watch,
                ..sample()
            },
        )
        .map_err(io::Error::other)?;
        assert!(!term.backend().cursor_visible());
        Ok(())
    }

    #[test]
    fn command_approval_keeps_scope_and_raw_details() -> io::Result<()> {
        use crate::decision::{Command, Decision};
        let parse = |s: &str| {
            Command::parse(&ievolve_core::AgentEvent::ApprovalRequested {
                request: s.into(),
                effects: vec![ievolve_core::Effect::Unknown],
            })
        };
        let mut d = Decision::new(None, crate::decision::Details::new("raw request", &[]));
        d.command = parse(
            "run_check {\"command\":\"grep cart.js\"}\nAllow the download proxy for this command? example.org",
        );
        let show = |d: &Decision| {
            screen(
                96,
                26,
                View {
                    status: Status::Approval,
                    decision: Some(d),
                    ..sample()
                },
            )
            .map(|x| x.0)
        };
        let text = show(&d)?;
        for part in [
            "grep cart.js",
            "Unknown impact",
            "example.org",
            "F2 Raw",
            "check in the sandbox",
        ] {
            assert!(text.contains(part), "{text}");
        }
        d.toggle();
        assert!(show(&d)?.contains("raw request"));
        assert!(parse(r#"run_check {"command":"a","extra":true}"#).is_none());
        assert!(parse(r#"shell {"command":"a"}"#).is_none());
        let cmd = parse(r#"shell {"command":"a\nb","background":true}"#)
            .ok_or_else(|| io::Error::other("command"))?;
        assert!(cmd.background && cmd.text == r"a\nb");
        Ok(())
    }

    #[test]
    fn completed_audit_is_expandable_without_hiding_failures() -> io::Result<()> {
        let lines = [
            Entry::User {
                message: 1,
                goal: Some("keep me".into()),
            },
            Entry::from("Review  escaped request"),
            Entry::from("Usage  123 in"),
            Entry::from("Error  check failed"),
        ];
        for audit in [true, false] {
            let (text, _) = screen(
                96,
                24,
                View {
                    lines: &lines,
                    audit,
                    status: Status::Ready,
                    ..sample()
                },
            )?;
            assert_eq!(text.contains("escaped request"), audit);
            assert_eq!(text.contains("123 in"), audit);
            assert!(
                text.contains("keep me") && text.contains("check failed") && text.contains("F3")
            );
            assert_eq!(
                history_rows(&lines, 96, Default::default(), audit),
                if audit { 4 } else { 2 }
            );
        }
        Ok(())
    }

    #[test]
    fn pack_actions_and_unproven_benefit_stay_visible_live_and_on_replay() -> io::Result<()> {
        use crate::Language::{Chinese, English};
        use crate::transcript::Transcript;
        let event: ievolve_core::AgentEvent = serde_json::from_value(serde_json::json!({"Pack": {
            "id": "compat",
            "version": 2,
            "content_sha": "a".repeat(64),
            "moment": "before_finish",
            "reason": "path",
            "action": "require_evidence",
            "result": "pending",
            "effect_claim": "unproven"
        }}))?;
        let mut live = Transcript::default();
        let mut replay = Transcript::default();
        live.apply_live(event.clone(), std::time::Instant::now());
        replay.apply(event);
        assert_eq!(live.lines, replay.lines);
        for language in [English, Chinese] {
            for audit in [false, true] {
                let mut view = sample();
                view.lines = &replay.lines;
                view.display.language = language;
                view.audit = audit;
                view.status = Status::Ready;
                let (text, _) = screen(80, 24, view)?;
                for part in [
                    language.text("Pack  compat v2", "能力包  compat v2"),
                    language.text("Benefit unproven", "效果尚未证实"),
                    "before_finish",
                    language.text("reason path", "原因 path"),
                    "require_evidence → pending",
                ] {
                    assert!(text.contains(part), "{part}\n{text}");
                }
            }
        }
        Ok(())
    }

    #[test]
    fn history_and_audit_follow_the_language_without_rewriting_payloads() -> io::Result<()> {
        use crate::Language::{Chinese, English};
        use ievolve_core::{AgentEvent::*, Effect};
        let mut chat = crate::transcript::Transcript::default();
        chat.apply(Checkpoint { message: 4 });
        chat.apply(Rewound { message: 4 });
        chat.pending_goal = Some("User  Effects".into());
        for event in [
            Checkpoint { message: 4 },
            MemoryLoaded {
                run: 7,
                entries: vec![2, 3],
            },
            MemoryCited {
                run: 7,
                entries: vec![3],
            },
            Text("Assistant  Effects".into()),
            Notice("Notice  Effects".into()),
            ApprovalRequested {
                request: "run\nEffects  original".into(),
                effects: vec![Effect::Unknown],
            },
            Usage {
                tokens: ievolve_core::Usage {
                    input: 7,
                    output: 3,
                    ..Default::default()
                },
                usd_micros: Some(42),
            },
            Unknown {
                protocol: "test".into(),
                payload: String::new(),
            },
        ] {
            chat.apply(event);
        }
        chat.push_localized("Commands", "Run /model".into(), "运行 /model".into());
        for language in [English, Chinese, English] {
            for audit in [false, true] {
                let (text, _) = screen(
                    96,
                    32,
                    View {
                        lines: &chat.lines,
                        display: DisplayOptions {
                            language,
                            ..Default::default()
                        },
                        audit,
                        status: Status::Ready,
                        ..sample()
                    },
                )?;
                for part in [
                    "User  Effects",
                    "Assistant  Effects",
                    "Notice  Effects",
                    language.text("Restored before message #4", "已恢复到消息 #4 之前"),
                    language.text(
                        "Memory  Run 7 · loaded [2, 3]",
                        "记忆  第 7 轮 · 已加载 [2, 3]",
                    ),
                    language.text("Run 7 · used [3]", "第 7 轮 · 已引用 [3]"),
                    language.text("Unknown event", "未知事件"),
                    language.text("Commands  Run /model", "命令  运行 /model"),
                ] {
                    assert!(text.contains(part), "{part}\n{text}");
                }
                for part in [
                    language.text(
                        r#"Review  "run\nEffects  original""#,
                        r#"审查  "run\nEffects  original""#,
                    ),
                    language.text("Effects  [Unknown]", "影响  [Unknown]"),
                    language.text("Usage  7 in  ·  3 out", "用量  输入 7  ·  输出 3"),
                    "$0.000042",
                ] {
                    assert_eq!(text.contains(part), audit, "{part}\n{text}");
                }
            }
        }
        Ok(())
    }

    #[test]
    fn waiting_longer_does_not_increase_displayed_work() {
        use std::time::Duration;
        let work = Duration::from_millis(30);
        for seconds in [1, 11] {
            let wait = Duration::from_secs(seconds);
            assert_eq!(
                timing(work + wait, wait, crate::Language::English),
                format!("work 30 ms · approval wait {seconds}.0s")
            );
        }
        assert_eq!(
            timing(work, Duration::ZERO, crate::Language::English),
            "total 30 ms"
        );
    }

    #[test]
    fn compact_mark_uses_one_cell_and_leaves_a_gap() {
        for width in [40, 80, 96, 120] {
            let line = header(&sample(), width).remove(0);
            assert!(line.to_string().starts_with("✣  iEvolve"));
            assert!(line.width() <= width);
        }
        assert_eq!("✣".width(), 1);
        assert!(header(&sample(), 32)[0].to_string().starts_with("iEvolve"));
        let mut mono = sample();
        mono.display.theme = Theme::Mono;
        assert!(header(&mono, 96)[0].to_string().starts_with("iEvolve"));
    }

    #[test]
    fn approval_pins_current_goal_and_download_scope_above_long_requests() -> io::Result<()> {
        use crate::decision::{Command, Decision};
        let lines = [
            Entry::User {
                message: 1,
                goal: Some("obsolete".into()),
            },
            Entry::User {
                message: 2,
                goal: Some("只改默认参数".repeat(30)),
            },
            Entry::from("Usage  tokens"),
        ];
        let mut d = Decision::new(
            None,
            crate::decision::Details::new(&"raw ".repeat(350), &[]),
        );
        d.command = Command::parse(&ievolve_core::AgentEvent::ApprovalRequested {
            request: format!(
                "run_check {{\"command\":\"{}\"}}\nAllow the download proxy for this command? example.org",
                "echo ".repeat(250)
            ),
            effects: vec![ievolve_core::Effect::Unknown],
        });
        for (w, h) in [(40, 12), (96, 24)] {
            for full in [false, true] {
                d.full = full;
                d.position.set(Some(5));
                let (text, b) = screen(
                    w,
                    h,
                    View {
                        lines: &lines,
                        status: Status::Approval,
                        decision: Some(&d),
                        ..sample()
                    },
                )?;
                assert!(
                    text.contains("只改默认参数")
                        && text.contains("Download proxy")
                        && text.contains("yes")
                        && b.cursor_visible(),
                    "{text}"
                );
                assert!(!text.contains("obsolete") && !text.contains("tokens"));
            }
        }
        Ok(())
    }

    fn screen(w: u16, h: u16, view: View<'_>) -> io::Result<(String, TestBackend)> {
        let mut term = Terminal::new(TestBackend::new(w, h)).map_err(io::Error::other)?;
        present(&mut term, view).map_err(io::Error::other)?;
        let backend = term.backend();
        let rows = backend
            .buffer()
            .content()
            .chunks(usize::from(w))
            .map(|row| {
                let mut skip = 0;
                row.iter()
                    .filter_map(|c| {
                        if skip > 0 {
                            skip -= 1;
                            return None;
                        }
                        skip = c.symbol().width().saturating_sub(1);
                        Some(c.symbol())
                    })
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect::<Vec<_>>();
        Ok((rows.join("\n"), backend.clone()))
    }

    #[test]
    fn phase_is_explicit_and_suppressed_by_questions() -> io::Result<()> {
        use ievolve_runtime::Phase;
        for (phase, label) in [
            (Phase::Working, "Working"),
            (Phase::WaitingForModel, "Waiting for model"),
            (Phase::Verifying, "Verifying"),
            (Phase::Repairing, "Repairing"),
        ] {
            let (text, _) = screen(96, 24, View { phase, ..sample() })?;
            assert!(text.contains(label) && text.contains("steer"), "{text}");
            let (prompt, _) = screen(
                96,
                24,
                View {
                    phase,
                    status: Status::Question,
                    ..sample()
                },
            )?;
            assert!(!prompt.contains(label) && !prompt.contains("yes"));
        }
        Ok(())
    }

    #[test]
    fn keyboard_menu_and_review_survive_display_changes() -> io::Result<()> {
        use crate::decision::Decision;
        use crate::input::{Editor, Intent};
        use crossterm::event::KeyCode;
        let mut input = Editor::default();
        for key in [KeyCode::Char('/'), KeyCode::Down] {
            assert_eq!(
                input.key_with_skills(key.into(), false, false, false, false, |_| false),
                Intent::None
            );
        }
        let cart = include_str!("../../../tests/fixtures/js-cart/cart.js");
        let decision = Decision::new(
            Some(ievolve_runtime::ReplacementPreview {
                path: "cart.js".into(),
                before: Some(cart.into()),
                after: cart.replace("totalCents(cart)", "totalCents(cart = [])"),
            }),
            Default::default(),
        );
        for (w, h) in [(1, 1), (8, 3), (40, 12), (80, 24), (96, 24), (120, 32)] {
            for language in [crate::Language::Chinese, crate::Language::English] {
                for theme in [Theme::Terminal, Theme::Dark, Theme::Mono] {
                    let display = DisplayOptions {
                        language,
                        theme,
                        ..Default::default()
                    };
                    let (commands, backend) = screen(
                        w,
                        h,
                        View {
                            display,
                            project: "~/code/js-cart",
                            session: None,
                            status: Status::Editing,
                            input: &input.text,
                            cursor: input.cursor,
                            menu: input.menu(),
                            ..sample()
                        },
                    )?;
                    assert!(
                        backend.cursor_visible()
                            && backend.cursor_position().x < w
                            && backend.cursor_position().y < h
                    );
                    if w >= 40 {
                        assert!(
                            commands.contains("❯ /permissions")
                                && commands.contains("/review")
                                && commands.contains(&format!(
                                    "{} ",
                                    input.menu().map_or(0, |m| m.names.len())
                                )),
                            "{commands}"
                        );
                    }
                    let (text, b) = screen(
                        w,
                        h,
                        View {
                            status: Status::Approval,
                            decision: Some(&decision),
                            display,
                            ..sample()
                        },
                    )?;
                    assert_eq!(decision.readable.get(), w >= 40);
                    if w >= 40 {
                        assert!(
                            text.contains("cart.js")
                                && text.contains("+1 -1")
                                && text.contains("yes"),
                            "{text}"
                        );
                        assert!(
                            b.cursor_visible()
                                && b.cursor_position().x < w
                                && b.cursor_position().y < h
                        );
                    }
                    let (_, observer) = screen(
                        w,
                        h,
                        View {
                            status: Status::Watch,
                            display,
                            ..sample()
                        },
                    )?;
                    assert!(!observer.cursor_visible());
                }
            }
        }
        Ok(())
    }

    #[test]
    #[cfg(feature = "learning")]
    fn packs_menu_explains_the_project_views_in_both_languages() -> io::Result<()> {
        for language in [crate::Language::English, crate::Language::Chinese] {
            let mut view = sample();
            view.display.language = language;
            view.menu = Some(crate::input::Menu {
                names: vec!["packs"],
                selected: 0,
            });
            let (text, _) = screen(80, 24, view)?;
            assert!(text.contains("❯ /packs"));
            assert!(
                text.contains(
                    language.text("View project packs and history", "查看项目能力包和历史记录")
                ),
                "{text}"
            );
        }
        Ok(())
    }

    #[test]
    fn menu_advertises_tab_completion_in_both_languages() -> io::Result<()> {
        for language in [crate::Language::English, crate::Language::Chinese] {
            for w in [24, 40, 60, 96] {
                let (text, _) = screen(
                    w,
                    16,
                    View {
                        session: None,
                        status: Status::Editing,
                        input: "/m",
                        cursor: 2,
                        display: DisplayOptions {
                            language,
                            ..Default::default()
                        },
                        menu: Some(crate::input::Menu {
                            names: vec!["model", "memory"],
                            selected: 1,
                        }),
                        ..sample()
                    },
                )?;
                assert!(
                    text.lines().any(|line| line.contains("Tab")
                        && line.contains("Enter")
                        && line.contains("Esc")),
                    "{text}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn picker_reserves_the_input_and_tracks_the_visible_choice() -> io::Result<()> {
        for (w, h) in [(96, 24), (40, 12), (1, 1)] {
            let (text, b) = screen(
                w,
                h,
                View {
                    session: None,
                    status: Status::Editing,
                    input: "/m",
                    cursor: 2,
                    menu: Some(crate::input::Menu {
                        names: vec!["model", "memory"],
                        selected: 1,
                    }),
                    ..sample()
                },
            )?;
            assert!(b.cursor_visible() && b.cursor_position().x < w && b.cursor_position().y < h);
            if w >= 40 {
                assert!(
                    text.contains("❯ /memory") && text.contains("2 commands"),
                    "{text}"
                );
            }
        }
        Ok(())
    }
    #[test]
    fn attachment_is_visible_before_the_first_message() -> io::Result<()> {
        for w in [40, 96] {
            let (text, _) = screen(
                w,
                24,
                View {
                    session: None,
                    status: Status::Attached,
                    ..sample()
                },
            )?;
            assert!(
                text.contains("1 image attached") && text.contains("Esc"),
                "{text}"
            );
        }
        Ok(())
    }
    #[test]
    fn fresh_header_fits_terminal_cells_and_hides_unsupported_paste() -> io::Result<()> {
        for (w, h) in [(96, 24), (120, 32), (80, 24), (40, 12)] {
            let (text, b) = screen(
                w,
                h,
                View {
                    status: Status::Ready,
                    session: None,
                    project: "~/code/js-cart",
                    images: false,
                    ..sample()
                },
            )?;
            assert!(
                text.contains("ask") && text.contains("js-cart") && !text.contains("F6"),
                "{text}"
            );
            assert_eq!(text.contains("totalCents()"), w >= 80);
            assert!(b.cursor_visible());
            if w >= 80 {
                assert!(text.contains(env!("CARGO_PKG_VERSION")) && text.contains("██"));
            }
        }
        Ok(())
    }
    #[test]
    fn typed_states_survive_translation_and_theme_changes() -> io::Result<()> {
        for status in [
            Status::Ready,
            Status::Running,
            Status::Reviewing,
            Status::StoppingReview,
            Status::Stopping,
            Status::Question,
            Status::Approval,
            Status::Watch,
        ] {
            let display = DisplayOptions {
                language: crate::Language::Chinese,
                theme: Theme::Mono,
                ..Default::default()
            };
            let (text, b) = screen(
                110,
                24,
                View {
                    status,
                    display,
                    project: "D:/工作/cart",
                    ..sample()
                },
            )?;
            assert!(
                text.contains(status.label(display.language)) && text.contains("cart"),
                "{text}"
            );
            assert_eq!(text.contains("yes"), status == Status::Approval);
            assert!(
                b.buffer()
                    .content()
                    .iter()
                    .all(|c| c.fg == Color::Reset && c.bg == Color::Reset)
            );
        }
        Ok(())
    }

    #[test]
    fn review_has_cancel_and_scroll_without_conversation_controls() -> io::Result<()> {
        let (ready, _) = screen(
            80,
            20,
            View {
                status: Status::Ready,
                ..sample()
            },
        )?;
        assert!(ready.contains("/review"));
        let (text, backend) = screen(
            80,
            20,
            View {
                status: Status::Reviewing,
                ..sample()
            },
        )?;
        assert!(
            text.contains("reviewing · read-only")
                && text.contains("Esc")
                && text.contains("scroll")
        );
        assert!(!backend.cursor_visible());
        assert!(!text.contains("steer") && !text.contains("send") && !text.contains("queue"));
        Ok(())
    }

    #[test]
    fn switching_language_keeps_the_draft_in_the_same_cell() -> io::Result<()> {
        for width in [40, 72, 80, 96, 100, 120] {
            for status in [Status::Editing, Status::Running, Status::Question] {
                let mut position = None;
                for language in [crate::Language::English, crate::Language::Chinese] {
                    let draft = "草稿 draft";
                    let (text, backend) = screen(
                        width,
                        24,
                        View {
                            display: DisplayOptions {
                                language,
                                ..Default::default()
                            },
                            input: draft,
                            cursor: "草稿".len(),
                            lines: &["You  first".into()],
                            images: false,
                            status,
                            ..sample()
                        },
                    )?;
                    assert!(text.contains(draft));
                    let p = backend.cursor_position();
                    assert_eq!(*position.get_or_insert(p), p, "{width} {status:?}");
                    if width >= 80 && status == Status::Editing {
                        assert!(
                            text.contains(language.text("F4 中文", "F4 English")),
                            "{text}"
                        );
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn header_identifies_the_selected_model_and_shows_the_idle_switch_command() -> io::Result<()> {
        for width in [44, 100] {
            let (text, _) = screen(
                width,
                20,
                View {
                    status: Status::Ready,
                    ..sample()
                },
            )?;
            assert!(
                text.contains(sample().model) && text.contains("/model"),
                "{text}"
            );
        }
        let (text, _) = screen(
            72,
            20,
            View {
                status: Status::Watch,
                model: "qwen3:1.7b · none · local",
                ..sample()
            },
        )?;
        assert!(
            text.contains("qwen3:1.7b") && !text.contains("/model"),
            "{text}"
        );
        Ok(())
    }

    #[test]
    fn controller_shows_context_jobs_queue_and_keys_without_filling_the_background()
    -> io::Result<()> {
        let (text, backend) = screen(
            100,
            20,
            View {
                queued: 2,
                jobs: &["worker-47".into()],
                lines: &[
                    "You  check the parser".into(),
                    "Agent  Looking at the tests".into(),
                    "Tool  read src/lib.rs".into(),
                ],
                ..sample()
            },
        )?;
        for value in [
            "iEvolve",
            ID,
            "controller",
            "running",
            "ask",
            "project",
            "worker-47",
            "2 queued",
            "check the parser",
            "Looking at the tests",
            "read src/lib.rs",
            "Enter",
            "Tab",
            "Esc",
            "Ctrl+C",
            "PgUp/PgDn",
        ] {
            assert!(text.contains(value), "{value:?}\n{text}");
        }
        assert!(
            backend
                .buffer()
                .content()
                .iter()
                .all(|c| c.bg == Color::Reset)
        );
        assert!(backend.cursor_visible());
        let (idle, _) = screen(
            80,
            20,
            View {
                status: Status::Ready,
                ..sample()
            },
        )?;
        assert!(idle.contains("/ commands") && idle.contains("F6"), "{idle}");
        Ok(())
    }

    #[test]
    fn each_background_job_remains_identifiable_and_empty_session_has_guidance() -> io::Result<()> {
        let jobs = (0..4)
            .map(|n| format!("job-{n} {}", "command ".repeat(20)))
            .collect::<Vec<_>>();
        let (text, _) = screen(
            72,
            17,
            View {
                jobs: &jobs,
                ..sample()
            },
        )?;
        for i in 0..4 {
            assert!(text.contains(&format!("job-{i}")), "{text}");
        }
        let (start, _) = screen(
            80,
            20,
            View {
                session: None,
                status: Status::Ready,
                mode: "read-only",
                ..sample()
            },
        )?;
        assert!(start.contains("Ask about"), "{start}");
        Ok(())
    }

    #[test]
    fn watch_has_no_command_cursor_or_active_approval_prompt() -> io::Result<()> {
        let (text, backend) = screen(
            60,
            12,
            View {
                status: Status::Watch,

                ..sample()
            },
        )?;
        assert!(
            text.contains("watch") && text.contains(ID) && text.contains("Ctrl+C"),
            "{text}"
        );
        assert!(
            !text.contains("type yes") && !text.contains("controller") && !text.contains("Enter")
        );
        assert!(!backend.cursor_visible());
        Ok(())
    }

    #[test]
    fn approval_opens_on_late_changes_and_keeps_the_header() -> io::Result<()> {
        for n in [20usize, 200] {
            for language in [crate::Language::Chinese, crate::Language::English] {
                let before = format!("begin\n{}old\n", "middle\n".repeat(n - 2));
                let mut d = crate::decision::Decision::new(
                    Some(ievolve_runtime::ReplacementPreview {
                        path: "cart.js".into(),
                        after: before.replace("old", "new"),
                        before: Some(before),
                    }),
                    Default::default(),
                );
                let render = |d: &crate::decision::Decision| {
                    screen(
                        80,
                        20,
                        View {
                            status: Status::Approval,
                            decision: Some(d),
                            display: DisplayOptions {
                                language,
                                ..Default::default()
                            },
                            ..sample()
                        },
                    )
                    .map(|s| s.0)
                };
                let first = render(&d)?;
                for part in ["cart.js", "+1 -1", "- old", "+ new", "yes", &n.to_string()] {
                    assert!(first.contains(part), "{first}");
                }
                for _ in 0..60 {
                    d.scroll(5);
                }
                assert!(render(&d)?.contains("begin"));
                d.toggle();
                assert!(render(&d)?.contains("begin"));
                d.toggle();
                assert_eq!(first, render(&d)?);
            }
        }
        Ok(())
    }

    #[test]
    fn active_and_wall_clock_labels_are_distinct_in_both_languages() {
        for language in [crate::Language::Chinese, crate::Language::English] {
            let mut view = sample();
            view.display.language = language;
            view.motion.stage_seconds = Some(3);
            view.motion.elapsed = Some(104);
            let text = activity(&view).to_string();
            assert!(text.contains(language.text("stage 3s", "阶段 3s")));
            assert!(text.contains(language.text("total 104s", "总计 104s")));
        }
    }

    #[test]
    fn short_report_keeps_repair_evidence_and_project_count() -> io::Result<()> {
        use ievolve_core::{AgentEvent::*, Check, CheckResult, Effect, Verdict};
        let mut chat = crate::transcript::Transcript::default();
        let check = Check {
            requirement: "cart".into(),
            command: "node --test --test-reporter=./brief.mjs cart.test.js".into(),
        };
        let pass = CheckResult {
            check: check.clone(),
            verdict: Verdict::Passed,
            output: serde_json::json!({"exit":0,"output":"3/3 passed\n"}).to_string(),
            duration_ms: 1,
            started_ms: 0,
        };
        chat.apply(Checkpoint { message: 1 });
        chat.apply(Acceptance(vec![check]));
        chat.apply(Checked(CheckResult {
            verdict: Verdict::Failed,
            output: serde_json::json!({"exit":1,"output":"FAIL omitted\n2/3 passed\n"}).to_string(),
            ..pass.clone()
        }));
        let effects = vec![Effect::Write("cart.js".into())];
        chat.apply(ToolStarted {
            id: "write".into(),
            name: "edit".into(),
            effects: effects.clone(),
        });
        chat.apply(ApprovalRequested {
            request: "Replace \"cart.js\"\nBefore Some(\"cart = null\")\nAfter \"cart = []\""
                .into(),
            effects,
        });
        chat.apply(ToolFinished {
            id: "write".into(),
            ok: true,
        });
        chat.apply(Checked(pass.clone()));
        chat.apply(Summary {
            changed: vec!["cart.js".into()],
            checks: vec![pass],
            verdict: Verdict::Passed,
        });
        for language in [crate::Language::English, crate::Language::Chinese] {
            for (w, h) in [(40, 12), (96, 24)] {
                let (text, _) = screen(
                    w,
                    h,
                    View {
                        lines: &chat.lines,
                        status: Status::Ready,
                        display: DisplayOptions {
                            language,
                            ..Default::default()
                        },
                        ..sample()
                    },
                )?;
                for token in ["1/1", "2/3", "null → []", "3/3"] {
                    assert!(text.contains(token), "{text}");
                }
                if w >= 96 {
                    assert!(text.contains("Node · 3/3"));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn retry_approvals_keep_the_exception_and_decision_visible() -> io::Result<()> {
        use crate::decision::{Command, Decision};
        use ievolve_core::{Check, CheckResult, Verdict};
        let command = "node --test --test-reporter=./brief.mjs cart.test.js";
        let error = "TypeError: Cannot read properties of null (reading 'reduce')";
        let lines = [Entry::Checked(CheckResult {
            check: Check { requirement: "Cart behavior".into(), command: command.into() },
            started_ms: 0, duration_ms: 1, verdict: Verdict::Failed,
            output: serde_json::json!({"exit":1,"output":format!("FAIL omitted | {error}\n2/3 passed\n")}).to_string(),
        }, Default::default())];
        let file = Decision::new(
            Some(ievolve_runtime::ReplacementPreview {
                path: "cart.js".into(),
                before: Some("cart = null".into()),
                after: "cart = []".into(),
            }),
            Default::default(),
        );
        let mut rerun = Decision::new(None, Default::default());
        rerun.command = Some(Command {
            check: true,
            background: false,
            proxy: false,
            text: command.into(),
        });
        for language in [crate::Language::English, crate::Language::Chinese] {
            for decision in [&file, &rerun] {
                let mut view = sample();
                view.status = Status::Approval;
                view.lines = &lines;
                view.decision = Some(decision);
                view.display.language = language;
                let (text, backend) = screen(96, 26, view)?;
                for item in [error, "2/3", "yes", "Enter", "F2"] {
                    assert!(text.contains(item), "{text}");
                }
                assert!(backend.cursor_visible());
                if decision.command.is_some() {
                    assert!(text.contains(command));
                    assert!(text.contains(language.text("attempt 2", "第 2 次")));
                } else {
                    assert!(text.contains("cart = null") && text.contains("cart = []"));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn retry_context_marks_clipping_without_splitting_wide_or_combining_text() {
        let text = format!("第 2 次 · 2/3\n{}", "错误e\u{301}".repeat(40));
        for limit in 1..=4 {
            let rows = retry_rows(&text, 32, limit);
            assert_eq!(rows.len(), limit);
            assert!(rows.iter().all(|row| row.width() <= 32));
            assert!(rows.last().is_some_and(|r| r.to_string().ends_with('…')));
            for row in rows {
                assert!(!row.to_string().trim_end_matches('…').ends_with('e'));
            }
        }
        assert!(retry_rows(&text, 32, 0).is_empty());
    }

    #[test]
    fn retry_approval_is_bound_to_the_command_and_turn() {
        use crate::decision::{Command, Decision};
        use ievolve_core::{Check, CheckResult, Verdict};
        let receipt = CheckResult {
            check: Check {
                requirement: "cart".into(),
                command: "node --test".into(),
            },
            started_ms: 0,
            duration_ms: 1,
            verdict: Verdict::Failed,
            output: "FAIL cart | TypeError".into(),
        };
        let mut lines = vec![Entry::Checked(receipt, Default::default())];
        for l in [crate::Language::English, crate::Language::Chinese] {
            let d = Decision::new(
                Some(ievolve_runtime::ReplacementPreview {
                    path: "cart.js".into(),
                    before: None,
                    after: "code".into(),
                }),
                Default::default(),
            );
            let reason = retry_context(&lines, &d, l, 90).unwrap_or_default();
            assert!(reason.contains("TypeError") && reason.contains(l.text("Repair", "修复")));
            let mut d = Decision::new(None, Default::default());
            d.command = Some(Command {
                check: true,
                background: false,
                proxy: false,
                text: "node --test".into(),
            });
            assert!(
                retry_context(&lines, &d, l, 90)
                    .unwrap_or_default()
                    .contains(l.text("attempt 2", "第 2 次"))
            );
            lines.push(Entry::User {
                message: 2,
                goal: None,
            });
            assert!(retry_context(&lines, &d, l, 90).is_none());
            lines.pop();
            if let Some(cmd) = d.command.as_mut() {
                cmd.text = "node other.js".into();
            }
            assert!(retry_context(&lines, &d, l, 90).is_none());
        }
    }

    #[test]
    fn failure_excerpt_preserves_the_original_for_audit() {
        let r = ievolve_core::CheckResult{
            check:ievolve_core::Check{requirement:"cart".into(), command:"node --test --test-reporter=./brief.mjs cart.test.js".into()},
            started_ms:0,duration_ms:1,verdict:ievolve_core::Verdict::Failed,
            output:serde_json::json!({"exit":1,"output":"FAIL cart | TypeError\u{1b}[0m\nsource code\n2/3 passed\n"}).to_string(),
        };
        let entry = Entry::Checked(r, Default::default());
        for language in [crate::Language::English, crate::Language::Chinese] {
            let render = |audit| {
                entry_rows(
                    &entry,
                    150,
                    DisplayOptions {
                        language,
                        ..Default::default()
                    },
                    audit,
                )
                .iter()
                .map(ToString::to_string)
                .collect::<String>()
            };
            let summary = render(false);
            assert!(summary.contains("2/3") && summary.contains("TypeError"));
            assert!(!summary.contains("source code") && !summary.contains('\u{1b}'));
            assert!(render(true).contains("source code"));
        }
    }

    #[test]
    fn early_claim_cannot_verify_a_write() -> io::Result<()> {
        use ievolve_core::{AgentEvent::*, Check, CheckResult, Effect, Verdict};
        let mut chat = crate::transcript::Transcript::default();
        chat.apply(Checkpoint { message: 1 });
        chat.apply(Text("Already fixed".into()));
        chat.apply(ToolStarted {
            id: "a".into(),
            name: "edit".into(),
            effects: vec![Effect::Write("cart.js".into())],
        });
        for stage in 0..3 {
            if stage == 1 {
                chat.apply(ToolFinished {
                    id: "a".into(),
                    ok: true,
                });
            }
            if stage == 2 {
                chat.apply(Checked(CheckResult {
                    check: Check {
                        command: "node --test".into(),
                        requirement: "cart".into(),
                    },
                    started_ms: 0,
                    duration_ms: 7,
                    verdict: Verdict::Failed,
                    output: "failure".into(),
                }));
            }
            for l in [crate::Language::English, crate::Language::Chinese] {
                let (text, _) = screen(
                    96,
                    24,
                    View {
                        lines: &chat.lines,
                        display: DisplayOptions {
                            language: l,
                            ..Default::default()
                        },
                        ..sample()
                    },
                )?;
                assert!(
                    text.contains(l.text("Model note", "模型说明"))
                        && text.contains("Already fixed")
                );
                assert_eq!(
                    text.contains(l.text("pending verification", "待验证")),
                    stage == 1
                );
                assert_eq!(
                    text.contains(l.text("Check failed", "检查失败")),
                    stage == 2
                );
                assert!(!text.contains(l.text("Check passed", "检查通过")));
            }
        }
        Ok(())
    }

    #[test]
    fn final_report_keeps_the_first_failure_and_counts_the_last_check_only() -> io::Result<()> {
        use ievolve_core::{AgentEvent::*, Check, CheckResult, Verdict};
        let check = Check {
            requirement: "cart default".into(),
            command: "grep -Fq 'totalCents(cart = [])' cart.js".into(),
        };
        let pass = CheckResult {
            check: check.clone(),
            started_ms: 0,
            duration_ms: 93,
            output: String::new(),
            verdict: Verdict::Passed,
        };
        let mut chat = crate::transcript::Transcript::default();
        chat.apply(Checkpoint { message: 1 });
        chat.apply(Acceptance(vec![check]));
        chat.apply(Checked(CheckResult {
            verdict: Verdict::Failed,
            output: "missing_empty_array".into(),
            ..pass.clone()
        }));
        chat.apply(Checked(pass.clone()));
        chat.apply(Summary {
            changed: vec!["cart.js".into()],
            checks: vec![pass],
            verdict: Verdict::Passed,
        });
        let (text, _) = screen(
            96,
            24,
            View {
                status: Status::Ready,
                undo: chat.undo_message(),
                lines: &chat.lines,
                ..sample()
            },
        )?;
        assert!(!text.contains("+1"));
        let stats = ievolve_runtime::LineStats {
            path: "cart.js".into(),
            added: 1,
            removed: 1,
        };
        chat.line_stats(2, vec![stats.clone()]);
        let (other, _) = screen(
            96,
            24,
            View {
                lines: &chat.lines,
                ..sample()
            },
        )?;
        assert!(!other.contains("+1"));
        chat.line_stats(1, vec![stats]);
        let (live, _) = screen(
            96,
            24,
            View {
                lines: &chat.lines,
                ..sample()
            },
        )?;
        assert!(live.contains("+1  -1"), "{live}");
        let (small, _) = screen(
            40,
            12,
            View {
                status: Status::Ready,
                lines: &chat.lines,
                undo: chat.undo_message(),
                ..sample()
            },
        )?;
        assert!(
            small.contains("1/1") && small.contains("/undo 1"),
            "{small}"
        );
        for value in [
            "missing_empty_array",
            "93 ms",
            "1/1",
            "grep -Fq",
            "/undo 1",
            "Project checks passed",
        ] {
            assert!(text.contains(value), "{value} {text}");
        }
        Ok(())
    }
    #[test]
    fn switching_language_refreshes_the_pending_review_at_the_same_width() -> io::Result<()> {
        use crate::Language::{Chinese, English};
        use crate::decision::{Decision, Details};
        let show = |decision: &Decision, language| {
            screen(
                96,
                24,
                View {
                    status: Status::Approval,
                    decision: Some(decision),
                    input: "ye",
                    cursor: 2,
                    display: DisplayOptions {
                        language,
                        ..Default::default()
                    },
                    ..sample()
                },
            )
            .map(|x| x.0)
        };
        let mut file = Decision::new(
            Some(ievolve_runtime::ReplacementPreview {
                path: "cart.js".into(),
                before: None,
                after: "original Effects".into(),
            }),
            Default::default(),
        );
        file.toggle();
        let raw = Decision::new(
            None,
            Details::new("echo\nEffects  original", &[ievolve_core::Effect::Unknown]),
        );
        for language in [English, Chinese, English] {
            let text = show(&file, language)?;
            for part in [
                "original Effects",
                language.text("F2 Diff", "F2 差异"),
                language.text("Before", "写入前"),
                language.text("No final newline", "末尾无换行"),
            ] {
                assert!(text.contains(part), "{part}\n{text}");
            }
            let text = show(&raw, language)?;
            assert!(text.contains(r"echo\nEffects  original"), "{text}");
            assert!(
                text.contains(language.text("Effects  [Unknown]", "影响  [Unknown]")),
                "{text}"
            );
            assert!(file.full && file.readable.get() && raw.readable.get());
        }
        Ok(())
    }

    #[test]
    fn decisions_scroll_without_moving_the_reply_and_disable_tiny_approvals() -> io::Result<()> {
        use crate::decision::Decision;
        let mut d = Decision::new(
            Some(ievolve_runtime::ReplacementPreview {
                path: "cart.js".into(),
                before: Some("first\n".into()),
                after: format!("{}last value\n", "中间行\n".repeat(40)),
            }),
            Default::default(),
        );
        let draw_decision = |decision: &Decision, w, h| {
            screen(
                w,
                h,
                View {
                    status: Status::Approval,
                    decision: Some(decision),
                    display: DisplayOptions {
                        theme: Theme::Mono,
                        ..Default::default()
                    },
                    ..sample()
                },
            )
        };
        let (text, b) = draw_decision(&d, 40, 12)?;
        assert!(
            d.readable.get() && text.contains("cart.js") && text.contains("- first"),
            "{text}"
        );
        for _ in 0..25 {
            d.scroll(-5);
        }
        let (end, after) = draw_decision(&d, 40, 12)?;
        assert!(end.contains("+ last value") && end.contains("yes"), "{end}");
        assert_eq!(b.cursor_position(), after.cursor_position());
        for _ in 0..25 {
            d.scroll(5);
        }
        assert_eq!(draw_decision(&d, 40, 12)?.0, text);
        d.toggle();
        assert!(d.full && d.cache.borrow().is_none());
        let (_, tiny) = draw_decision(&d, 20, 5)?;
        assert!(!d.readable.get() && !tiny.cursor_visible());
        let fallback = Decision::new(
            None,
            crate::decision::Details::new(
                "command\twith definition",
                &[ievolve_core::Effect::Unknown],
            ),
        );
        let (text, _) = draw_decision(&fallback, 96, 24)?;
        assert!(
            text.contains("Effects  [Unknown]") && !text.contains("F2"),
            "{text}"
        );
        Ok(())
    }

    #[test]
    fn approval_can_be_scrolled_by_display_row_and_is_escaped() -> io::Result<()> {
        let raw = "before\x1b[2J\u{202e}\u{061c}\u{9b}\r\u{2066}after";
        let details = [format!("Review  {raw}\n{}\nlast action", "more ".repeat(200)).into()];
        for scroll in [0, 1, usize::MAX] {
            let (text, _) = screen(
                48,
                14,
                View {
                    project: raw,
                    lines: &details,
                    scroll,
                    status: Status::Approval,

                    input: raw,
                    cursor: raw.len(),
                    jobs: &[raw.into()],
                    ..sample()
                },
            )?;
            assert!(
                !text.contains(['\x1b', '\u{202e}', '\u{061c}', '\u{9b}', '\r', '\u{2066}']),
                "{text:?}"
            );
            assert!(text.contains("Approval · type yes to allow"), "{text}");
            assert_eq!(text.contains("last action"), scroll == 0, "{text}");
            assert_eq!(text.contains("Review"), scroll == usize::MAX, "{text}");
        }
        Ok(())
    }

    #[test]
    fn narrow_window_keeps_unicode_input_and_cursor_visible() -> io::Result<()> {
        let input = format!("{}结束!", "中文".repeat(100));
        for w in [1, 2, 8, 20, 40, 52, 120] {
            for h in [1, 4, 12, 24] {
                let (text, backend) = screen(
                    w,
                    h,
                    View {
                        input: &input,
                        cursor: input.len() - 1,
                        ..sample()
                    },
                )?;
                let cursor = backend.cursor_position();
                assert!(backend.cursor_visible() && cursor.x < w && cursor.y < h);
                if w >= 20 {
                    assert!(text.contains('结') && text.contains('束'), "{text}");
                    assert_eq!(backend.buffer()[cursor].symbol(), "!", "{text}");
                }
                if w >= 40 && h >= 12 {
                    assert!(text.contains(ID), "{text}");
                }
            }
        }
        Ok(())
    }
}
