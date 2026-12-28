//! Text that is safe to show and fits in terminal cells.
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::Widget,
};
use std::borrow::Cow;
use unicode_width::UnicodeWidthStr;

pub(crate) const AQUA: Color = Color::Rgb(83, 222, 188);
pub(crate) const MUTED: Color = Color::Rgb(147, 163, 182);
pub(crate) const RULE: Color = Color::Rgb(69, 85, 102);
pub(crate) const FAILURE: Color = Color::Rgb(255, 144, 132);

// Only the transcript renderer interprets newlines. Never forward terminal
// controls or Unicode direction overrides, even in a path or job description.
pub(crate) fn safe(text: &str) -> Cow<'_, str> {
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
pub(crate) fn wrap(text: &str, width: usize) -> Vec<&str> {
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

/// Like `wrap`, but words stay whole if they fit.
pub(crate) fn wrap_words(text: &str, width: usize) -> Vec<&str> {
    let mut rows = Vec::new();
    let mut rest = text;
    loop {
        let row = wrap(rest, width)[0];
        if row.len() == rest.len() {
            rows.push(row);
            return rows;
        }
        let split = |c: char| c.is_ascii_graphic();
        let inside = row.ends_with(split) && rest[row.len()..].starts_with(split);
        let end = match row.trim_end().rfind(' ') {
            Some(at) if inside && at > 0 => at,
            _ => row.len(),
        };
        rows.push(rest[..end].trim_end());
        rest = rest[end..].trim_start();
    }
}

pub(crate) fn tail(text: &str, width: usize) -> (&str, usize) {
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

pub(crate) fn clipped(s: &str, width: usize) -> String {
    if s.width() > width {
        format!("…{}", tail(s, width.saturating_sub(1)).0)
    } else {
        s.to_string()
    }
}

/// The start of a text, with an ellipsis if the rest does not fit.
pub(crate) fn start(s: &str, width: usize) -> String {
    if s.width() <= width {
        return s.to_owned();
    }
    let rows = wrap(s, width.saturating_sub(1).max(1));
    format!("{}…", rows.first().unwrap_or(&""))
}

pub(crate) fn labeled(
    rows: &mut Vec<Line<'static>>,
    width: usize,
    title: &str,
    text: &str,
    color: Color,
) {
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

/// Rows for text that continues below rows that are already written.
pub(crate) fn continued(width: usize, title: &str, text: &str) -> Vec<Line<'static>> {
    let mut rows = Vec::new();
    labeled(&mut rows, width, title, text, MUTED);
    if width < safe(title).width() + 5 {
        rows.remove(0);
    } else if let Some(label) = rows.first_mut().and_then(|row| row.spans.first_mut()) {
        label.content = " ".repeat(label.content.width()).into();
    }
    rows
}

pub(crate) fn put(buf: &mut Buffer, widget: impl Widget, area: Rect) {
    widget.render(area, buf);
}
