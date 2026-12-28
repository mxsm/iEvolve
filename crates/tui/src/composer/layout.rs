//! Places a draft on rows of the terminal.
use crate::text::safe;
use std::borrow::Cow;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// One row of a draft. `start` and `end` are positions in the draft, without
/// the line break. `text` is what the row shows.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

fn shown(glyph: &str) -> Cow<'_, str> {
    match glyph {
        "\t" => Cow::Borrowed("    "),
        glyph => safe(glyph),
    }
}

/// Break the draft at line ends and wherever a row is full. The width counts
/// terminal cells, so Chinese characters and most emoji take two.
pub(crate) fn rows(text: &str, width: usize) -> Vec<Row> {
    let mut rows = vec![];
    let mut start = 0;
    for line in text.split('\n') {
        let mut row = Row {
            start,
            end: start,
            text: String::new(),
        };
        let mut cells = 0;
        for glyph in line.graphemes(true) {
            let glyph_shown = shown(glyph);
            let size = glyph_shown.width();
            if cells > 0 && cells + size > width {
                let next = Row {
                    start: row.end,
                    end: row.end,
                    text: String::new(),
                };
                rows.push(std::mem::replace(&mut row, next));
                cells = 0;
            }
            row.text.push_str(&glyph_shown);
            row.end += glyph.len();
            cells += size;
        }
        start = row.end + 1;
        rows.push(row);
    }
    rows
}

/// The row of the cursor and the cells before it.
pub(crate) fn place(rows: &[Row], text: &str, cursor: usize) -> (usize, usize) {
    let index = rows.iter().rposition(|row| row.start <= cursor);
    let index = index.unwrap_or_default();
    let start = rows.get(index).map_or(0, |row| row.start);
    let before = text[start..cursor].graphemes(true);
    (index, before.map(|glyph| shown(glyph).width()).sum())
}

/// The position in the draft that is closest to a cell of a row.
pub(crate) fn position(row: &Row, text: &str, cells: usize) -> usize {
    let mut at = row.start;
    let mut used = 0;
    for glyph in text[row.start..row.end].graphemes(true) {
        used += shown(glyph).width();
        if used > cells {
            break;
        }
        at += glyph.len();
    }
    at
}

/// Keep line breaks and tabs, but no other control characters.
pub(crate) fn clean(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace(|c: char| c.is_control() && !matches!(c, '\n' | '\t'), "")
}
