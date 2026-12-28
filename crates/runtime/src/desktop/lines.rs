//! Plain-text rows for completed terminal outputs.
use super::Page;
use ievolve_core::RunError;

#[derive(Clone, Copy)]
enum State {
    Text,
    Escape,
    Intermediate,
    Csi,
    ControlString { osc: bool, escaped: bool },
}

impl State {
    // Suppress the entire control sequence, including any parameters or payload.
    // OSC accepts BEL as well as ST. Other control strings require ST.
    fn visible(&mut self, ch: char) -> bool {
        use State::*;
        *self = match (*self, ch) {
            (_, '\x18' | '\x1a' | '\u{9c}') => Text,
            (ControlString { escaped: true, .. }, '\\')
            | (ControlString { osc: true, .. }, '\x07') => Text,
            (ControlString { osc, .. }, _) => ControlString {
                osc,
                escaped: ch == '\x1b',
            },
            (_, '\x1b') => Escape,
            (Escape, '[') | (_, '\u{9b}') => Csi,
            (Escape, ']') | (_, '\u{9d}') => ControlString {
                osc: true,
                escaped: false,
            },
            (Escape, 'P' | 'X' | '^' | '_') | (_, '\u{90}' | '\u{98}' | '\u{9e}' | '\u{9f}') => {
                ControlString {
                    osc: false,
                    escaped: false,
                }
            }
            (_, '\r' | '\n') => {
                *self = Text;
                return true;
            }
            (Text, _) => return matches!(ch, '\t' | '\x08') || !ch.is_control(),
            _ if ch.is_control() => return false,
            (Escape | Intermediate, ' '..='/') => Intermediate,
            (Csi, ' '..='?') => Csi,
            _ => Text,
        };
        false
    }
}

fn read_line(chars: &mut impl Iterator<Item = char>, mut row: Option<&mut String>) -> bool {
    let mut length = 0_usize;
    let mut overwrite = false;
    for ch in chars {
        match ch {
            '\n' => return true,
            '\r' => {
                // Keep the last progress frame at EOF and treat CRLF as one break.
                overwrite = true;
                continue;
            }
            _ => {}
        }
        if overwrite {
            length = 0;
            if let Some(line) = &mut row {
                line.clear();
            }
            overwrite = false;
        }
        if ch == '\x08' {
            length = length.saturating_sub(1);
            if let Some(line) = &mut row {
                line.pop();
            }
        } else {
            length += 1;
            if let Some(line) = &mut row {
                line.push(ch);
            }
        }
    }
    length != 0
}

pub(super) fn terminal_lines(
    output: &[String],
    offset: usize,
    limit: usize,
) -> Result<Page<String>, RunError> {
    let mut page = Page {
        rows: Vec::new(),
        offset: u32::try_from(offset).map_err(|_| RunError {
            code: "invalid_page".into(),
        })?,
        total: 0,
    };
    for record in output {
        // A truncated escape or a missing trailing newline cannot affect the next command.
        let mut state = State::Text;
        let mut chars = record.chars().filter(|&ch| state.visible(ch));
        loop {
            let mut row = (page.total >= page.offset && page.rows.len() < limit).then(String::new);
            if !read_line(&mut chars, row.as_mut()) {
                break;
            }
            page.total = page.total.checked_add(1).ok_or_else(|| RunError {
                code: "output_too_large".into(),
            })?;
            if let Some(row) = row {
                page.rows.push(row);
            }
        }
    }
    Ok(page)
}

/// The text of one output as a terminal shows it. Removing control codes can
/// join a credential that they had split, so mask the result again.
pub(crate) fn displayed(output: &str) -> String {
    terminal_lines(&[output.to_owned()], 0, usize::MAX)
        .map(|page| page.rows.join("\n"))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_control_sequences_cannot_inject_titles_links_or_payloads() -> Result<(), RunError> {
        let output = [
            "\x1b]0;hidden title\x07\x1b[1;31mred\x1b[0m\x1b[?25l\n\
             \x1b]8;id=1;https://example.invalid\x1b\\link\x1b]8;;\x1b\\\n\
             \u{9d}0;hidden title\u{9c}\u{9b}4m世界\u{9b}0m\n\
             \x1bPprivate\x1b\\\x1b_hidden\x1b\\\x1b(Bok\x00\x7f\u{81}\t!\x1b]2;unfinished"
                .into(),
            "next output".into(),
        ];
        let page = terminal_lines(&output, 0, 8)?;
        assert_eq!(page.rows, ["red", "link", "世界", "ok\t!", "next output"]);
        assert_eq!(page.total, 5);
        assert!(
            page.rows
                .iter()
                .all(|row| { row.chars().all(|ch| !ch.is_control() || ch == '\t') })
        );
        Ok(())
    }

    #[test]
    fn progress_updates_and_unicode_backspaces_stay_on_their_line() -> Result<(), RunError> {
        let output = ["Loading 10%\rLoading 60%\r\x1b[2KDone\r\n\n\x08答🐈\x08案\r".into()];
        let page = terminal_lines(&output, 0, 10)?;
        assert_eq!(page.rows, ["Done", "", "答案"]);
        assert_eq!(page.total, 3);
        Ok(())
    }

    #[test]
    fn appending_outputs_keeps_read_pages_stable_and_reports_the_full_total() -> Result<(), RunError>
    {
        let mut output = vec!["first\nsecond".into(), "third".into()];
        let before = terminal_lines(&output, 1, 2)?;
        assert_eq!((before.offset, before.total), (1, 3));
        assert_eq!(before.rows, ["second", "third"]);
        output.push("fourth\n\nlast\n".into());
        let old_page = terminal_lines(&output, 1, 2)?;
        assert_eq!(old_page.total, 6);
        assert_eq!(old_page.rows, before.rows);
        assert_eq!(terminal_lines(&output, 3, 3)?.rows, ["fourth", "", "last"]);
        let end = terminal_lines(&output, 20, 1)?;
        assert_eq!((end.offset, end.total), (20, 6));
        assert!(end.rows.is_empty());
        Ok(())
    }

    #[test]
    fn skipped_lines_still_count_when_reading_one_row() -> Result<(), RunError> {
        let output = ["x\rupdated\r\n".repeat(10_000), "last".into()];
        let page = terminal_lines(&output, 9_999, 1)?;
        assert_eq!(page.total, 10_001);
        assert_eq!(page.rows, ["updated"]);
        assert_eq!(terminal_lines(&[], 0, 1)?.total, 0);
        Ok(())
    }
}
