use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::Paragraph,
};
use std::borrow::Cow;
use unicode_width::UnicodeWidthStr;

const AQUA: Color = Color::Rgb(83, 222, 188);
const AMBER: Color = Color::Rgb(255, 170, 95);
const MUTED: Color = Color::Rgb(147, 163, 182);
const RULE: Color = Color::Rgb(69, 85, 102);

pub(crate) struct View<'a> {
    pub project: &'a str,
    pub model: &'a str,
    pub session: Option<&'a str>,
    pub mode: &'a str,
    pub status: &'a str,
    pub lines: &'a [String],
    pub input: &'a str,
    pub cursor: usize,
    pub jobs: &'a [String],
    pub queued: usize,
    pub prompt: Option<&'a str>,
    pub scroll: usize,
}

// Only the transcript renderer interprets newlines. Never forward terminal
// controls or Unicode direction overrides, even in a path or job description.
fn safe(text: &str) -> Cow<'_, str> {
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

fn header(view: &View<'_>, width: usize) -> Vec<Line<'static>> {
    let watch = view.status == "watch";
    let role = if watch { "watch" } else { "controller" };
    let tint = if watch || view.prompt.is_some() {
        AMBER
    } else {
        AQUA
    };
    let state = if watch {
        "read-only".to_owned()
    } else {
        let status = if view.prompt.is_some_and(|p| p.starts_with("Question")) {
            "question"
        } else {
            view.status
        };
        format!("{} · {}", safe(status), safe(view.mode))
    };
    let full = role.width() + state.width() + 12 <= width;
    let right = if full {
        format!("{role} · {state}")
    } else {
        role.to_owned()
    };
    let model = safe(view.model);
    let inline = model.width() + right.width() + 12 <= width;
    let tag = if inline {
        format!("  {model}")
    } else {
        String::new()
    };
    let gap = width.saturating_sub(7 + tag.width() + right.width()).max(1);
    let mut rows = vec![Line::from(vec![
        "iEvolve".fg(AQUA).bold(),
        tag.fg(MUTED),
        " ".repeat(gap).into(),
        right.fg(tint),
    ])];
    let mut project = safe(view.project).into_owned();
    let budget = if full {
        width
    } else {
        width.saturating_sub(state.width() + 2)
    };
    if project.width() > budget {
        project = format!("…{}", tail(&project, budget.saturating_sub(1)).0);
    }
    if !full {
        project = format!("{state}  {project}");
    }
    if let Some(id) = view.session {
        let id = safe(id);
        let label = if width >= id.width() + 9 {
            "session  "
        } else {
            ""
        };
        let space = width.saturating_sub(id.width() + label.width());
        if space > project.width() + 2 {
            rows.push(Line::from(vec![
                label.fg(MUTED),
                id.into_owned().into(),
                " ".repeat(space - project.width()).into(),
                project.fg(MUTED),
            ]));
        } else {
            rows.extend(
                wrap(&format!("{label}{id}"), width)
                    .into_iter()
                    .map(|s| Line::from(s.to_owned()).fg(MUTED)),
            );
            rows.push(Line::from(project).fg(MUTED));
        }
    } else {
        rows.push(Line::from(project).fg(MUTED));
    }
    if !inline {
        rows.push(Line::from(model.into_owned()).fg(MUTED));
    }
    for (index, job) in view.jobs.iter().enumerate() {
        let label = if index == 0 {
            format!("jobs {}  ", view.jobs.len())
        } else {
            "        ".to_string()
        };
        rows.push(Line::from(vec![
            label.fg(AQUA).bold(),
            safe(job).into_owned().into(),
        ]));
    }
    rows
}

fn transcript(view: &View<'_>, area: Rect) -> Vec<Line<'static>> {
    let height = usize::from(area.height);
    let width = usize::from(area.width);
    let needed = height.saturating_add(view.scroll);
    let mut rows = vec![];
    // Walk backwards so a streaming update need not reflow the whole session.
    'entries: for entry in view.lines.iter().rev() {
        let (name, text) = entry.split_once("  ").unwrap_or(("", entry));
        let color = match name {
            "You" => Some(Color::White),
            "Agent" | "Changes" | "Fork" | "Model" => Some(AQUA),
            "Review" | "Question" | "Stopped" => Some(AMBER),
            "Tool" if text == "failed" => Some(Color::LightRed),
            "Error" => Some(Color::LightRed),
            "Tool" | "Check" | "Plan" | "Usage" | "Thinking" => Some(MUTED),
            _ => None,
        };
        let gutter = if color.is_some() && width > 18 { 10 } else { 0 };
        let text = if gutter == 0 { entry } else { text };
        let mut lines = text.rsplit('\n').peekable();
        while let Some(line) = lines.next() {
            let clean = safe(line);
            for (i, row) in wrap(&clean, width - gutter).into_iter().enumerate().rev() {
                if rows.len() == needed {
                    break 'entries;
                }
                let mut spans = vec![];
                if gutter > 0 {
                    let title = if i == 0 && lines.peek().is_none() {
                        name
                    } else {
                        ""
                    };
                    spans.push(format!("{title:<10}").fg(color.unwrap_or(MUTED)).bold());
                }
                spans.push(Span::raw(row.to_owned()));
                rows.push(Line::from(spans));
            }
        }
    }
    let offset = view.scroll.min(rows.len().saturating_sub(height));
    rows.into_iter().skip(offset).take(height).rev().collect()
}

fn hints(view: &View<'_>, width: usize) -> Vec<Line<'static>> {
    let mut keys = match (view.status, view.prompt) {
        ("watch", _) => vec![],
        (_, Some(_)) => vec![("Enter", "answer"), ("Esc", "stop")],
        ("image attached", _) => vec![("Enter", "send with text"), ("Esc", "remove image")],
        ("ready", _) => vec![
            ("Enter", "send"),
            ("/model", ""),
            ("/memory", ""),
            ("/undo N", ""),
            ("/fork N", ""),
            ("/compact", ""),
            ("/skills", ""),
            ("F6", "paste image"),
        ],
        _ => vec![("Enter", "send"), ("Tab", "queue"), ("Esc", "stop")],
    };
    keys.extend([("PgUp/PgDn", "scroll"), ("Ctrl+C", "quit")]);
    let mut rows = vec![];
    let mut line = Line::default();
    for (key, action) in keys {
        if line.width() > 0 && line.width() + key.width() + action.width() + 3 > width {
            rows.push(line);
            line = Line::default();
        }
        if line.width() > 0 {
            line.push_span("  ");
        }
        line.push_span(key.fg(AQUA));
        if !action.is_empty() {
            line.push_span(format!(" {action}").fg(MUTED));
        }
    }
    rows.push(line);
    rows
}

fn editor(frame: &mut Frame<'_>, view: &View<'_>, row: Rect, tint: Color) {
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
        "› "
    };
    frame.render_widget(
        Line::from(vec![
            prefix.fg(tint).bold(),
            Span::raw(visible),
            Span::raw(safe(right)),
        ]),
        row,
    );
    frame.set_cursor_position((row.x + (margin + cells) as u16, row.y));
}

pub(crate) fn draw(frame: &mut Frame<'_>, view: View<'_>) {
    let mut area = frame.area();
    if area.is_empty() {
        return;
    }
    if area.width >= 24 {
        area.x += 1;
        area.width -= 2;
    }
    let width = usize::from(area.width);
    let watch = view.status == "watch";
    let tint = if view.prompt.is_some() { AMBER } else { AQUA };
    let split = |y, height| Rect::new(area.x, y, area.width, height);
    let mut bottom = area.bottom();
    let keys = hints(&view, width);
    let footer = (keys.len() as u16).min(area.height / 5);
    bottom -= footer;
    frame.render_widget(Paragraph::new(keys), split(bottom, footer));
    if !watch {
        bottom -= 1;
        editor(frame, &view, split(bottom, 1), tint);
        let label = safe(view.prompt.unwrap_or("Message"));
        let queue = if view.queued == 0 {
            String::new()
        } else {
            format!("  {} queued", view.queued)
        };
        let parts = wrap(&label, width);
        for text in parts.iter().rev() {
            if bottom == area.y {
                break;
            }
            bottom -= 1;
            frame.render_widget(
                Line::from(vec![
                    text.to_string().fg(tint).bold(),
                    " ".into(),
                    "─"
                        .repeat(width.saturating_sub(text.width() + queue.width() + 1))
                        .fg(RULE),
                    queue.clone().fg(AMBER),
                ]),
                split(bottom, 1),
            );
        }
    }
    let mut top = area.y;
    for title in header(&view, width) {
        if top >= bottom.saturating_sub(1) {
            break;
        }
        frame.render_widget(title, split(top, 1));
        top += 1;
    }
    if bottom - top >= 4 {
        let scroll = if view.scroll > 0 {
            " history · PgDn "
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
    if view.lines.is_empty() && view.status == "ready" && body.height >= 4 && width >= 40 {
        let message = if view.mode == "read-only" {
            "Ask about this project"
        } else {
            "Ask a question or describe a change"
        };
        let y = top + body.height / 3;
        frame.render_widget(Line::from(message).centered().bold(), split(y, 1));
        frame.render_widget(
            Line::from("Type below and press Enter")
                .centered()
                .fg(MUTED),
            split(y + 1, 1),
        );
    } else {
        frame.render_widget(Paragraph::new(transcript(&view, body)), body);
    }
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
            status: "running",
            lines: &[],
            input: "",
            cursor: 0,
            jobs: &[],
            queued: 0,
            prompt: None,
            scroll: 0,
        }
    }
    fn screen(w: u16, h: u16, view: View<'_>) -> io::Result<(String, TestBackend)> {
        let mut term = Terminal::new(TestBackend::new(w, h)).map_err(io::Error::other)?;
        term.draw(|f| draw(f, view)).map_err(io::Error::other)?;
        let backend = term.backend();
        let rows = backend
            .buffer()
            .content()
            .chunks(usize::from(w))
            .map(|row| {
                row.iter()
                    .map(|c| c.symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect::<Vec<_>>();
        Ok((rows.join("\n"), backend.clone()))
    }

    #[test]
    fn header_identifies_the_selected_model_and_shows_the_idle_switch_command() -> io::Result<()> {
        for width in [44, 100] {
            let (text, _) = screen(
                width,
                20,
                View {
                    status: "ready",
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
                status: "watch",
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
                status: "ready",
                ..sample()
            },
        )?;
        assert!(
            idle.contains("/undo N") && idle.contains("/fork N"),
            "{idle}"
        );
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
                status: "ready",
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
                status: "watch",
                prompt: Some("type yes"),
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
    fn approval_can_be_scrolled_by_display_row_and_is_escaped() -> io::Result<()> {
        let raw = "before\x1b[2J\u{202e}\u{061c}\u{9b}\r\u{2066}after";
        let details = [format!(
            "Review  {raw}\n{}\nlast action",
            "more ".repeat(200)
        )];
        for scroll in [0, 1, usize::MAX] {
            let (text, _) = screen(
                48,
                14,
                View {
                    project: raw,
                    lines: &details,
                    scroll,
                    status: "approval",
                    prompt: Some("Approval · type yes to allow"),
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
