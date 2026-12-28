use super::*;
use std::{cell::RefCell, rc::Rc};

/// A small terminal with a history. It understands what `Scrollback` writes
/// and rejects everything else.
struct Screen {
    /// Every row since the start. `true` marks a row that continues below.
    rows: Vec<(Vec<String>, bool)>,
    width: usize,
    height: usize,
    /// Relative to the top of the screen.
    cursor: (usize, usize),
    visible: bool,
    wraps: bool,
    bytes: usize,
}

impl Screen {
    fn new(width: usize, height: usize, wraps: bool) -> Self {
        Self {
            rows: vec![(vec![], false); height],
            width,
            height,
            cursor: (0, 0),
            visible: true,
            wraps,
            bytes: 0,
        }
    }

    fn top(&self) -> usize {
        self.rows.len() - self.height
    }

    fn feed(&mut self, text: &str) {
        self.bytes += text.len();
        let mut rest = text;
        while !rest.is_empty() {
            if let Some(tail) = rest.strip_prefix("\x1b[") {
                let Some(end) = tail.find(|c: char| c.is_ascii_alphabetic()) else {
                    panic!("unfinished sequence");
                };
                self.sequence(&tail[..end], tail.as_bytes()[end]);
                rest = &tail[end + 1..];
                continue;
            }
            let Some(c) = rest.chars().next() else {
                return;
            };
            rest = &rest[c.len_utf8()..];
            match c {
                '\r' => self.cursor.0 = 0,
                '\n' if self.cursor.1 + 1 == self.height => self.rows.push((vec![], false)),
                '\n' => self.cursor.1 += 1,
                c => self.put(c),
            }
        }
    }

    fn put(&mut self, c: char) {
        let width = c.to_string().width();
        let (x, y) = self.cursor;
        // A full row would leave a cursor that terminals treat differently.
        assert!(x + width < self.width, "row reaches the edge");
        let at = self.top() + y;
        let row = &mut self.rows[at].0;
        if row.len() < x + width {
            row.resize(x + width, " ".into());
        }
        if width == 0 {
            row[x - 1].push(c);
            return;
        }
        row[x] = c.into();
        if width == 2 {
            row[x + 1] = String::new();
        }
        self.cursor.0 += width;
    }

    /// Erase the rest of a row. As in tmux, a row still counts as continued
    /// below unless all of it is erased.
    fn erase(&mut self, at: usize) {
        self.rows[at].0.truncate(self.cursor.0);
        self.rows[at].1 &= self.cursor.0 > 0;
    }

    fn sequence(&mut self, args: &str, name: u8) {
        let at = self.top() + self.cursor.1;
        match (args, name) {
            (_, b'm') | ("?2026" | "?7", b'h' | b'l') => {}
            ("?25", b'h') => self.visible = true,
            ("?25", b'l') => self.visible = false,
            ("" | "0", b'K') => self.erase(at),
            ("" | "0", b'J') => {
                self.erase(at);
                for row in &mut self.rows[at + 1..] {
                    *row = (vec![], false);
                }
            }
            (count, b'A' | b'B' | b'G') => {
                let count: usize = count.parse().unwrap_or(0);
                assert!(count > 0, "zero counts as one");
                let bottom = self.height - 1;
                match name {
                    b'A' => self.cursor.1 = self.cursor.1.saturating_sub(count),
                    b'B' => self.cursor.1 = (self.cursor.1 + count).min(bottom),
                    _ => self.cursor.0 = (count - 1).min(self.width - 1),
                }
            }
            _ => panic!("unexpected sequence {args}{}", name as char),
        }
    }

    fn resize(&mut self, width: usize, height: usize) {
        let mut at = self.top() + self.cursor.1;
        let mut x = self.cursor.0;
        // Blank rows below the cursor do not take part.
        while self.rows.len() > at + 1 && self.rows.last().is_some_and(|row| row.0.is_empty()) {
            self.rows.pop();
        }
        if self.wraps {
            let mut rows: Vec<(Vec<String>, bool)> = vec![];
            let mut line: Vec<String> = vec![];
            let mut cursor = None;
            let old = at;
            for (i, (cells, more)) in std::mem::take(&mut self.rows).into_iter().enumerate() {
                if i == old {
                    cursor = Some(line.len() + x);
                }
                line.extend(cells);
                if more {
                    continue;
                }
                let line = std::mem::take(&mut line);
                if let Some(offset) = cursor.take() {
                    at = rows.len() + offset / width;
                    x = offset % width;
                }
                let count = line.len().div_ceil(width).max(1);
                let parts = line.chunks(width).map(<[_]>::to_vec);
                let parts = parts.chain((line.is_empty()).then(Vec::new));
                rows.extend(parts.enumerate().map(|(i, part)| (part, i + 1 < count)));
            }
            while rows.len() <= at {
                rows.push((vec![], false));
            }
            self.rows = rows;
        } else {
            for row in &mut self.rows {
                row.0.truncate(width);
            }
            x = x.min(width - 1);
        }
        (self.width, self.height) = (width, height);
        while self.rows.len() < height {
            self.rows.push((vec![], false));
        }
        // The cursor stays on the screen.
        while at < self.top() {
            self.rows.pop();
        }
        self.cursor = (x, at - self.top());
    }

    /// Unwrapped rows without trailing blanks.
    fn lines(&self) -> Vec<String> {
        let mut lines = vec![];
        let mut line = String::new();
        for (cells, more) in &self.rows {
            line.extend(cells.iter().map(String::as_str));
            if !more {
                lines.push(std::mem::take(&mut line).trim_end().to_owned());
            }
        }
        while lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        lines
    }
}

#[derive(Clone)]
struct Wire(Rc<RefCell<Screen>>, Vec<u8>);
impl Write for Wire {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.1.extend(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        let bytes = std::mem::take(&mut self.1);
        let text = std::str::from_utf8(&bytes).map_err(io::Error::other)?;
        self.0.borrow_mut().feed(text);
        Ok(())
    }
}

fn open(width: u16, height: u16, wraps: bool) -> (Rc<RefCell<Screen>>, Scrollback<Wire>) {
    let screen = Rc::new(RefCell::new(Screen::new(
        width.into(),
        height.into(),
        wraps,
    )));
    let back = Scrollback::new(
        Wire(screen.clone(), vec![]),
        Size::new(width, height),
        wraps,
    );
    (screen, back)
}

/// A pane with a rule, a draft and some rows below it.
fn pane(back: &Scrollback<Wire>, height: u16, mark: usize) -> (Buffer, Option<Position>) {
    let area = Rect::new(0, 0, back.width(), height);
    let mut buf = Buffer::empty(area);
    for y in 0..height {
        let text = match y {
            0 => "─".repeat(area.width.into()),
            1 => format!("❯ 草稿 {mark}"),
            _ => format!("pane {y}"),
        };
        Line::from(text).render(Rect::new(0, y, area.width, 1), &mut buf);
    }
    let cursor = Position::new(6.min(area.width.saturating_sub(1)), 1.min(height - 1));
    (buf, Some(cursor))
}

fn check(screen: &Screen, history: &[String], height: u16, context: &str) {
    let lines = screen.lines();
    let split = lines.len() - usize::from(height);
    assert_eq!(&lines[..split], history, "{context}");
    assert!(lines[split].starts_with("──"), "{context}: {lines:?}");
    assert!(lines[split + 1].contains("草稿"), "{context}");
}

#[test]
fn two_thousand_rows_arrive_once_and_in_order() -> io::Result<()> {
    for (width, height) in [(40, 10), (80, 24), (120, 50)] {
        let (screen, mut back) = open(width, height, true);
        let mut history = vec![];
        let mut step = 0;
        while history.len() < 2000 {
            step += 1;
            // Single rows, bursts that are taller than the screen, and nothing.
            let count = [1, 0, 3, 77, 1, 0, 12][step % 7];
            let rows: Vec<_> = (0..count)
                .map(|n| format!("line {} 第{n}行", history.len() + n))
                .collect();
            let tall = [4, 4, 6, 5, height, 3, 4][step % 7];
            let (buf, cursor) = pane(&back, tall, step);
            back.paint(rows.iter().cloned().map(Line::from).collect(), buf, cursor)?;
            history.extend(rows);
            check(&screen.borrow(), &history, tall, &format!("step {step}"));
        }
        back.close()?;
        let screen = screen.borrow();
        assert_eq!(screen.lines(), history);
        assert!(screen.visible && screen.cursor.0 == 0);
    }
    Ok(())
}

#[test]
fn a_new_size_keeps_the_history_and_leaves_no_stray_rows() -> io::Result<()> {
    for wraps in [true, false] {
        let (screen, mut back) = open(100, 30, wraps);
        let mut history = vec![];
        let sizes = [
            (60, 30),
            (100, 30),
            (41, 20),
            (79, 12),
            (120, 40),
            (119, 9),
            (50, 24),
        ];
        for (step, (width, height)) in sizes.into_iter().cycle().take(40).enumerate() {
            for part in 0..3 {
                let row = format!("step {step}.{part}");
                let (buf, cursor) = pane(&back, 4 + (part % 2), step);
                back.paint(vec![Line::from(row.clone())], buf, cursor)?;
                history.push(row);
            }
            screen.borrow_mut().resize(width.into(), height.into());
            back.resized(Size::new(width, height));
            let (buf, cursor) = pane(&back, 4, step);
            back.paint(vec![], buf, cursor)?;
            let context = format!("{wraps} {step} {width}x{height}");
            check(&screen.borrow(), &history, 4, &context);
        }
    }
    Ok(())
}

#[test]
fn an_unchanged_pane_writes_nothing_and_a_draft_writes_one_row() -> io::Result<()> {
    let (screen, mut back) = open(80, 24, true);
    let (buf, cursor) = pane(&back, 5, 1);
    back.paint(vec![Line::from("start")], buf, cursor)?;
    let before = screen.borrow().bytes;
    for _ in 0..100 {
        let (buf, cursor) = pane(&back, 5, 1);
        back.paint(vec![], buf, cursor)?;
    }
    assert_eq!(screen.borrow().bytes, before);
    let (buf, cursor) = pane(&back, 5, 2);
    back.paint(vec![], buf, cursor)?;
    assert!(screen.borrow().bytes - before < 100);
    assert!(screen.borrow().lines()[2].contains("草稿 2"));
    // A view without a draft hides the cursor.
    let (buf, _) = pane(&back, 5, 2);
    back.paint(vec![], buf, None)?;
    assert!(!screen.borrow().visible);
    back.close()?;
    assert!(screen.borrow().visible);
    assert_eq!(screen.borrow().lines(), ["start"]);
    Ok(())
}
