//! Local presentation of a single pending, verified file replacement.
use crate::Language;
use ratatui::{
    style::{Color, Style, Stylize},
    text::{Line, Span},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

const ADD: Color = Color::Rgb(83, 222, 188);
const REMOVE: Color = Color::Rgb(255, 144, 132);
const MUTED: Color = Color::Rgb(147, 163, 182);
const RULE: Color = Color::Rgb(69, 85, 102);

#[derive(Clone, Copy)]
enum Kind {
    Same,
    Add,
    Remove,
    Caption,
}

struct Row {
    offset: usize,
    number: usize,
    kind: Kind,
}

/// Store text once. Construct styled spans only for rows requested by the viewport.
pub(crate) struct Review {
    /// Proposed additions and deletions. The full-text fallback has no estimates.
    pub stats: Option<(usize, usize)>,
    header: Vec<Line<'static>>,
    text: String,
    rows: Vec<Row>,
    digits: usize,
    width: usize,
}

impl Review {
    /// Pin a complete header when two or more code rows still fit. If the path
    /// itself fills the viewport, keep every row accessible via scrolling.
    pub fn viewport(&self, offset: Option<usize>, height: usize) -> (usize, Vec<Line<'static>>) {
        let pinned = if height >= self.header.len() + 2 {
            self.header.len()
        } else {
            0
        };
        let available = height - pinned;
        let first = offset.unwrap_or_else(|| {
            if pinned == 0 {
                return 0;
            }
            self.rows
                .iter()
                .position(|r| matches!(r.kind, Kind::Add | Kind::Remove))
                .unwrap_or_default()
                .saturating_sub(available.saturating_sub(2).min(2))
        });
        let start = first.min(self.len().saturating_sub(height));
        let mut lines = self.header[..pinned].to_vec();
        lines.extend(self.window(start + pinned, available));
        (start, lines)
    }

    pub fn len(&self) -> usize {
        self.header.len() + self.rows.len()
    }

    /// Zero-based display rows, counting the file header and continuation rows.
    pub fn window(&self, start: usize, height: usize) -> Vec<Line<'static>> {
        (start..start.saturating_add(height).min(self.len()))
            .map(|i| {
                if let Some(line) = self.header.get(i) {
                    return line.clone();
                }
                let i = i - self.header.len();
                let row = &self.rows[i];
                let end = self.rows.get(i + 1).map_or(self.text.len(), |r| r.offset);
                let text = self.text[row.offset..end].to_owned();
                let (sign, color) = match row.kind {
                    Kind::Same => (" ", None),
                    Kind::Add => ("+", Some(ADD)),
                    Kind::Remove => ("-", Some(REMOVE)),
                    Kind::Caption => return Line::from(text).fg(MUTED).bold(),
                };
                let gutter = if row.number == 0 {
                    " ".repeat(self.digits)
                } else {
                    format!("{:>width$}", row.number, width = self.digits)
                };
                let mut line = Line::from(vec![
                    gutter.fg(MUTED),
                    format!(" {sign} ").into(),
                    text.into(),
                ]);
                if let Some(color) = color {
                    line = line.fg(color);
                }
                line
            })
            .collect()
    }

    fn push(&mut self, kind: Kind, mut number: usize, text: &str) {
        let available = match kind {
            Kind::Caption => self.width,
            _ => self.width - self.digits - 3,
        };
        wrap(text, available, |part| {
            self.rows.push(Row {
                offset: self.text.len(),
                number,
                kind,
            });
            self.text.push_str(part);
            number = 0;
        });
    }

    fn code(&mut self, kind: Kind, number: usize, raw: &str, lang: Language) {
        let (body, ending) = if let Some(body) = raw.strip_suffix("\r\n") {
            (body, r"\r\n")
        } else if let Some(body) = raw.strip_suffix('\n') {
            (body, "")
        } else {
            (raw, lang.text(r" \ No final newline", r" \ 末尾无换行"))
        };
        let mut text = escaped(body);
        text.push_str(ending);
        self.push(kind, number, &text);
    }

    fn version(&mut self, label: &str, text: Option<&str>, lang: Language) {
        self.push(Kind::Caption, 0, label);
        match text {
            None => self.push(Kind::Caption, 0, lang.text("(absent)", "（不存在）")),
            Some("") => self.push(Kind::Caption, 0, lang.text("(empty file)", "（空文件）")),
            Some(source) => {
                for (i, raw) in source.split_inclusive('\n').enumerate() {
                    self.code(Kind::Same, i + 1, raw, lang);
                }
            }
        }
    }
}

pub(crate) fn review(
    path: &str,
    before: Option<&str>,
    after: &str,
    full: bool,
    width: usize,
    lang: Language,
) -> Review {
    let prior = before.unwrap_or_default();
    let count = |s: &str| s.split_inclusive('\n').count();
    let digits = count(prior).max(count(after)).to_string().len().max(3);
    let mut view = Review {
        stats: None,
        header: Vec::new(),
        text: String::new(),
        rows: Vec::new(),
        digits,
        width: width.min(usize::from(u16::MAX)),
    };
    // Leave room for at least one double-width glyph after the gutter.
    if view.width < digits + 5 {
        if width >= 2 {
            view.push(Kind::Caption, 0, lang.text("Resize", "请放大窗口"));
        }
        return view;
    }
    let edits = diff(prior, after);
    view.stats = edits.as_ref().map(|edits| {
        let added = edits
            .iter()
            .filter(|(k, _, _)| matches!(k, Kind::Add))
            .count();
        let removed = edits
            .iter()
            .filter(|(k, _, _)| matches!(k, Kind::Remove))
            .count();
        (added, removed)
    });
    wrap(&escaped(path), view.width, |part| {
        view.header.push(Line::from(part.to_owned()).bold())
    });
    if let Some((added, removed)) = view.stats {
        let changes = format!("+{added} -{removed}");
        let space = view.width.saturating_sub(changes.len());
        if let Some(last) = view.header.last_mut()
            && last.width() + 2 <= space
        {
            last.push_span(" ".repeat(space - last.width()));
            last.push_span(format!("+{added}").fg(ADD));
            last.push_span(format!(" -{removed}").fg(REMOVE));
        } else {
            wrap(&changes, view.width, |part| {
                view.header
                    .push(Line::from(part.to_owned()).right_aligned())
            });
        }
    }
    view.header
        .push(Line::from("─".repeat(view.width)).fg(RULE));
    if let Some(edits) = edits.filter(|_| !full) {
        if before.is_none() {
            view.push(Kind::Caption, 0, lang.text("New file", "新建文件"));
        }
        if after.is_empty() {
            view.push(Kind::Caption, 0, lang.text("Empty file", "空文件"));
        }
        for (kind, n, raw) in edits {
            view.code(kind, n, raw, lang);
        }
    } else {
        if view.stats.is_none() {
            view.push(
                Kind::Caption,
                0,
                lang.text("Large change · full text", "差异较大，显示完整原文"),
            );
        }
        view.version(lang.text("Before", "写入前"), before, lang);
        view.version(lang.text("After", "写入后"), Some(after), lang);
    }
    view
}

/// The added and removed lines with their numbers in the new and old text.
/// Large files return every line, first the old ones.
pub(crate) fn changed(before: &str, after: &str) -> Vec<(char, usize, String)> {
    // Name the line endings only if they are part of the change.
    let endings = |s: &str| (s.contains("\r\n"), s.replace("\r\n", "").contains('\n'));
    let mark = !before.is_empty() && !after.is_empty() && endings(before) != endings(after);
    let line = |raw: &str| {
        let body = raw.strip_suffix('\n').unwrap_or(raw);
        let (body, ending) = match body.strip_suffix('\r') {
            Some(body) if mark => (body, r"\r\n"),
            Some(body) => (body, ""),
            None => (body, ""),
        };
        escaped(body) + ending
    };
    match diff(before, after) {
        Some(edits) => edits
            .into_iter()
            .filter_map(|(kind, number, raw)| match kind {
                Kind::Add => Some(('+', number, line(raw))),
                Kind::Remove => Some(('-', number, line(raw))),
                _ => None,
            })
            .collect(),
        None => {
            let all = |sign, text: &str| {
                text.split_inclusive('\n')
                    .enumerate()
                    .map(|(i, raw)| (sign, i + 1, line(raw)))
                    .collect::<Vec<_>>()
            };
            [all('-', before), all('+', after)].concat()
        }
    }
}

// Escapes must be distinguishable from their literal spellings in the proposed file.
pub(crate) fn escaped(raw: &str) -> String {
    let body = raw.trim_end_matches(' ');
    let mut text = String::with_capacity(raw.len());
    for c in body.chars() {
        match c {
            '\\' => text.push_str(r"\\"),
            ' '..='~' => text.push(c),
            _ if c.is_control() => text.extend(c.escape_default()),
            _ if c.is_whitespace() || c.width() == Some(0) || c == '\u{ad}' => {
                text.extend(c.escape_unicode())
            }
            _ => text.push(c),
        }
    }
    for _ in body.len()..raw.len() {
        text.push_str(r"\x20");
    }
    text
}

fn wrap(text: &str, width: usize, mut emit: impl FnMut(&str)) {
    if text.is_ascii() {
        emit(&text[..width.min(text.len())]);
        for start in (width..text.len()).step_by(width) {
            emit(&text[start..(start + width).min(text.len())]);
        }
        return;
    }
    let (mut start, mut end, mut used) = (0, 0, 0);
    for g in Span::raw(text).styled_graphemes(Style::default()) {
        let cells = g.symbol.width();
        if used + cells > width && used != 0 {
            emit(&text[start..end]);
            start = end;
            used = 0;
        }
        used += cells;
        end += g.symbol.len();
    }
    emit(&text[start..]);
}

// Compare line endings as part of the original lines. Bound both the LCS table
// and the bytes inspected when many long lines have nearly identical prefixes.
fn diff<'a>(before: &'a str, after: &'a str) -> Option<Vec<(Kind, usize, &'a str)>> {
    const MAX_LINES: usize = 8192;
    let old: Vec<_> = before.split_inclusive('\n').take(MAX_LINES + 1).collect();
    let new: Vec<_> = after.split_inclusive('\n').take(MAX_LINES + 1).collect();
    if old.len().max(new.len()) > MAX_LINES {
        return None;
    }
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let a = &old[head..old.len() - tail];
    let b = &new[head..new.len() - tail];
    let stride = b.len() + 1;
    let cells = (a.len() + 1) * stride;
    let bytes = |lines: &[&str]| lines.iter().map(|s| s.len()).sum::<usize>();
    if cells > 512 * 1024
        || bytes(a)
            .saturating_mul(b.len())
            .min(bytes(b).saturating_mul(a.len()))
            > 8 * 1024 * 1024
    {
        return None;
    }
    let mut lcs = vec![0u16; cells];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            let k = i * stride + j;
            lcs[k] = if a[i] == b[j] {
                1 + lcs[k + stride + 1]
            } else {
                lcs[k + stride].max(lcs[k + 1])
            };
        }
    }
    let mut edits = Vec::new();
    for (i, line) in new[..head].iter().enumerate() {
        edits.push((Kind::Same, i + 1, *line));
    }
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        let k = i * stride + j;
        if i < a.len() && j < b.len() && a[i] == b[j] {
            edits.push((Kind::Same, head + j + 1, b[j]));
            i += 1;
            j += 1;
        } else if j == b.len() || (i < a.len() && lcs[k + stride] >= lcs[k + 1]) {
            edits.push((Kind::Remove, head + i + 1, a[i]));
            i += 1;
        } else {
            edits.push((Kind::Add, head + j + 1, b[j]));
            j += 1;
        }
    }
    for (i, line) in new.iter().enumerate().skip(new.len() - tail) {
        edits.push((Kind::Same, i + 1, *line));
    }
    Some(edits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Language::{Chinese, English};

    fn text(view: &Review) -> String {
        view.window(0, view.len())
            .iter()
            .map(Line::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn cart_replacement_aligns_numbers_signs_and_code_without_background_fills() {
        let old = include_str!("../../../tests/fixtures/js-cart/cart.js").replace("\r\n", "\n");
        let new = old.replace("totalCents(cart)", "totalCents(cart = [])");
        for width in [90, 112] {
            let view = review("cart.js", Some(&old), &new, false, width, Chinese);
            assert_eq!(view.stats, Some((1, 1)));
            let rows = view.window(0, 24);
            assert_eq!(rows[0].width(), width);
            assert!(rows[0].to_string().ends_with("+1 -1"));
            assert_eq!(
                rows[2].to_string(),
                "  1 - export function totalCents(cart) {"
            );
            assert_eq!(
                rows[3].to_string(),
                "  1 + export function totalCents(cart = []) {"
            );
            assert!(
                rows[4]
                    .to_string()
                    .starts_with("  2     return cart.reduce")
            );
            assert_eq!(rows[5].to_string(), "  3   }");
            assert_eq!(rows[2].style.fg, Some(REMOVE));
            assert_eq!(rows[3].style.fg, Some(ADD));
            assert!(rows.iter().all(|row| row.style.bg.is_none()));
        }
    }

    #[test]
    fn exact_versions_survive_repeated_lines_insertions_and_deletions() {
        let inputs = [
            "",
            "\n",
            "a\n",
            "a\nb\na\n",
            "b\na\na\n",
            "a\nb\r\na",
            "a\nb\n\n\na\n",
        ];
        for old in inputs {
            for new in inputs {
                let Some(changes) = diff(old, new) else {
                    panic!("unexpected budget limit")
                };
                let (mut left, mut right) = (String::new(), String::new());
                let (mut i, mut j) = (1, 1);
                for (kind, n, line) in changes {
                    if !matches!(kind, Kind::Add) {
                        left.push_str(line);
                        if matches!(kind, Kind::Remove) {
                            assert_eq!(i, n);
                        }
                        i += 1;
                    }
                    if !matches!(kind, Kind::Remove) {
                        right.push_str(line);
                        assert_eq!(j, n);
                        j += 1;
                    }
                }
                assert_eq!(left, old);
                assert_eq!(right, new);
            }
        }
    }

    #[test]
    fn new_empty_and_missing_files_are_distinct_in_both_views() {
        for full in [false, true] {
            let new = review("file", None, "", full, 40, English);
            let existing = review("file", Some(""), "", full, 40, English);
            assert_ne!(text(&new), text(&existing));
            assert_eq!(new.stats, Some((0, 0)));
            assert!(text(&new).to_lowercase().contains("empty file"));
            let created = review("file", None, "a\nb\n", full, 40, English);
            assert_eq!(created.stats, Some((2, 0)));
            let content = text(&created);
            if full {
                assert!(content.contains("Before\n(absent)\nAfter\n  1   a\n  2   b"));
            } else {
                assert!(content.contains("New file\n  1 + a\n  2 + b"));
            }
        }
    }

    #[test]
    fn escapes_are_unambiguous_and_preserve_line_endings_and_trailing_spaces() {
        for full in [false, true] {
            let raw = "a\t  \r\n\\t\n\x1b[2J\u{9b}\u{61c}\u{200b}\u{202e}\u{2066}\u{feff}";
            let view = review("name\n\x1b", Some("a\n"), raw, full, 120, English);
            let body = text(&view);
            assert!(body.contains(r"name\n\u{1b}"));
            assert!(body.contains(r"a\t\x20\x20\r\n"));
            assert!(body.contains(r"\\t"));
            assert!(body.contains(r"\u{1b}[2J\u{9b}\u{61c}\u{200b}\u{202e}\u{2066}\u{feff}"));
            assert!(body.contains("No final newline"));
        }
        let view = review("file", Some("a\n"), "a", false, 38, Chinese);
        assert_eq!(view.stats, Some((1, 1)));
        assert!(text(&view).contains("末尾无换行"));
    }

    #[test]
    fn paging_preserves_every_wide_cell_and_only_numbers_the_first_row() {
        let body = format!("{}终点\n", "中文abc".repeat(900));
        let view = review("长文件名.js", Some("old\n"), &body, false, 38, Chinese);
        let mut code = String::new();
        for top in (0..view.len()).step_by(5) {
            for line in view.window(top, 5) {
                assert!(line.width() <= 38);
                if line.style.fg == Some(ADD) {
                    let rendered = line.to_string();
                    assert!(rendered.starts_with(if code.is_empty() {
                        "  1 + "
                    } else {
                        "    + "
                    }));
                    code.push_str(&rendered[6..]);
                }
            }
        }
        assert_eq!(code, body.trim_end());
        assert!(view.window(usize::MAX, 8).is_empty());
        for width in 0..20 {
            let view = review(
                "长文件名.js",
                Some("old\n"),
                "中文测试\n",
                false,
                width,
                Chinese,
            );
            assert!(
                view.window(0, view.len())
                    .iter()
                    .all(|line| line.width() <= width)
            );
        }
    }

    #[test]
    fn budget_fallback_keeps_both_complete_versions_without_partial_counts() {
        let left = format!("{}FIRST-END\n", "a\n".repeat(800));
        let right = format!("{}SECOND-END\n", "b\n".repeat(800));
        let view = review("large", Some(&left), &right, false, 40, English);
        assert_eq!(view.stats, None);
        assert_eq!(view.len(), 2 + 1 + 2 + 2 * 801);
        assert!(text(&view).contains("FIRST-END\nAfter"));
        assert!(
            view.window(view.len() - 1, 5)[0]
                .to_string()
                .ends_with("SECOND-END")
        );
        let long = "x".repeat(64 * 1024);
        let old = format!("{long}a\n").repeat(12);
        let new = format!("{long}b\n").repeat(12);
        assert!(diff(&old, &new).is_none());
        let blank = "\n".repeat(10000);
        assert!(diff("", &blank).is_none());
        let prefix = "a\n".repeat(4000);
        assert_eq!(
            review(
                "file",
                Some(&prefix),
                &format!("{prefix}b\n"),
                false,
                40,
                English
            )
            .stats,
            Some((1, 0))
        );
    }
}
