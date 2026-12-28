//! Keeps the conversation in the history of the terminal.
//!
//! Finished rows are printed once, like the output of any command, and scroll
//! away on their own. Only the pane below them is drawn again. The cursor only
//! moves relative to its place in the pane, because a terminal can shift the
//! whole text when its size changes. No scrolling regions or screen clears are
//! needed, so tmux and older consoles behave the same as other terminals.
use crossterm::{
    cursor::{Hide, MoveDown, MoveTo, MoveToColumn, MoveUp, Show},
    queue,
    style::{Attribute, Colors, Print, SetAttribute, SetColors},
    terminal::{
        BeginSynchronizedUpdate, Clear, ClearType, DisableLineWrap, EnableLineWrap,
        EndSynchronizedUpdate,
    },
};
use ratatui::{
    backend::IntoCrossterm,
    buffer::{Buffer, Cell},
    layout::{Position, Rect, Size},
    style::{Color, Modifier},
    text::Line,
    widgets::Widget,
};
use std::{
    io::{self, Write},
    sync::atomic::{AtomicU16, Ordering},
};
use unicode_width::UnicodeWidthStr;

/// How far the cursor is below the first row of the pane, for a panic handler
/// that cannot reach the state.
static DEPTH: AtomicU16 = AtomicU16::new(0);

pub(crate) struct Scrollback<W> {
    out: W,
    size: Size,
    pane: Buffer,
    /// Where the terminal cursor rests inside the pane.
    cursor: Position,
    visible: bool,
    /// Nothing was printed yet.
    pub fresh: bool,
    /// Leave a blank row above the next title.
    pub gap: bool,
    /// The terminal wraps earlier rows again when it becomes narrower.
    reflows: bool,
}

impl<W: Write> Scrollback<W> {
    pub fn new(out: W, size: Size, reflows: bool) -> Self {
        Self {
            out,
            size,
            pane: Buffer::empty(Rect::ZERO),
            cursor: Position::ORIGIN,
            visible: true,
            fresh: true,
            gap: false,
            reflows,
        }
    }

    pub fn size(&self) -> Size {
        self.size
    }

    /// Rows stay one cell short of the edge. A full row leaves the cursor in a
    /// state that terminals handle differently.
    pub fn width(&self) -> u16 {
        self.size.width.saturating_sub(1)
    }

    /// Find the pane again after the terminal wrapped it differently. The
    /// cursor moves together with the text around it.
    pub fn resized(&mut self, size: Size) {
        if self.reflows && size.width < self.size.width {
            let width = usize::from(size.width.max(1));
            let above: usize = (0..self.cursor.y)
                .map(|y| used(self.row(y)).div_ceil(width).max(1))
                .sum();
            let depth = above + usize::from(self.cursor.x) / width;
            self.cursor.y = u16::try_from(depth).unwrap_or(u16::MAX);
        }
        self.size = size;
        // Nothing on the screen can be trusted now. Draw every row again.
        self.pane = Buffer::empty(Rect::ZERO);
    }

    fn row(&self, y: u16) -> &[Cell] {
        row(&self.pane, y)
    }

    /// Print finished rows and draw the pane below them. Without a change this
    /// writes nothing.
    pub fn paint(
        &mut self,
        history: Vec<Line<'static>>,
        pane: Buffer,
        cursor: Option<Position>,
    ) -> io::Result<()> {
        let same = pane.area.height == self.pane.area.height && pane.area.width == self.width();
        let moved = cursor.unwrap_or(Position::ORIGIN) != self.cursor;
        if history.is_empty()
            && same
            && !moved
            && self.visible == cursor.is_some()
            && pane.content == self.pane.content
        {
            return Ok(());
        }
        // Some consoles use two cells for a symbol that counts as one here. Cut
        // such a row at the edge, so that it never takes a second row.
        queue!(self.out, BeginSynchronizedUpdate, Hide, DisableLineWrap)?;
        if history.is_empty() && same && pane.area.width == self.pane.area.width {
            for y in 0..pane.area.height {
                if row(&pane, y) != self.row(y) {
                    self.go(y)?;
                    write_row(&mut self.out, row(&pane, y))?;
                }
            }
        } else {
            self.go(0)?;
            let mut line = Buffer::empty(Rect::new(0, 0, self.width(), 1));
            for text in history {
                line.reset();
                text.render(line.area, &mut line);
                write_row(&mut self.out, &line.content)?;
                queue!(self.out, Print("\r\n"))?;
            }
            for y in 0..pane.area.height {
                if y > 0 {
                    queue!(self.out, Print("\r\n"))?;
                }
                write_row(&mut self.out, row(&pane, y))?;
            }
            queue!(self.out, Clear(ClearType::FromCursorDown))?;
            self.cursor.y = pane.area.height.saturating_sub(1);
        }
        let cursor_at = cursor.unwrap_or(Position::ORIGIN);
        self.go(cursor_at.y)?;
        queue!(self.out, MoveToColumn(cursor_at.x))?;
        self.cursor = cursor_at;
        self.visible = cursor.is_some();
        if self.visible {
            queue!(self.out, Show)?;
        }
        queue!(self.out, EnableLineWrap, EndSynchronizedUpdate)?;
        self.pane = pane;
        self.fresh = false;
        DEPTH.store(self.cursor.y, Ordering::Relaxed);
        self.out.flush()
    }

    /// Print the title again before the next rows. The history stays, also if
    /// the screen becomes empty.
    pub fn restart(&mut self, clear: bool) -> io::Result<()> {
        self.fresh = true;
        self.gap = !clear;
        if clear {
            queue!(self.out, Clear(ClearType::All), MoveTo(0, 0))?;
            self.pane = Buffer::empty(Rect::ZERO);
            self.cursor = Position::ORIGIN;
            self.out.flush()?;
        }
        Ok(())
    }

    /// Move to the start of a row in the pane.
    fn go(&mut self, y: u16) -> io::Result<()> {
        // A distance of zero would move by one row.
        if y < self.cursor.y {
            queue!(self.out, MoveUp(self.cursor.y - y))?;
        } else if y > self.cursor.y {
            queue!(self.out, MoveDown(y - self.cursor.y))?;
        }
        self.cursor.y = y;
        queue!(self.out, MoveToColumn(0))
    }

    /// Remove the pane and leave the cursor below the history.
    pub fn close(&mut self) -> io::Result<()> {
        self.go(0)?;
        queue!(self.out, Clear(ClearType::FromCursorDown), Show)?;
        self.pane = Buffer::empty(Rect::ZERO);
        self.out.flush()
    }
}

/// Remove the pane after a panic.
pub(crate) fn abandon() {
    let mut out = io::stdout();
    let depth = DEPTH.load(Ordering::Relaxed);
    if depth > 0 {
        let _ = queue!(out, MoveUp(depth));
    }
    let _ = crossterm::execute!(
        out,
        MoveToColumn(0),
        Clear(ClearType::FromCursorDown),
        EnableLineWrap,
        Show
    );
}

fn row(buf: &Buffer, y: u16) -> &[Cell] {
    let width = usize::from(buf.area.width);
    let start = usize::from(y) * width;
    buf.content.get(start..start + width).unwrap_or_default()
}

/// The cells up to the last one that shows something.
fn used(cells: &[Cell]) -> usize {
    cells
        .iter()
        .rposition(|cell| {
            cell.symbol() != " "
                || cell.bg != Color::Reset
                || cell
                    .modifier
                    .intersects(Modifier::REVERSED | Modifier::UNDERLINED)
        })
        .map_or(0, |last| last + cells[last].symbol().width().max(1))
}

fn write_row(out: &mut impl Write, cells: &[Cell]) -> io::Result<()> {
    // Clear the whole row first. tmux otherwise remembers that the old text
    // continued on the next row and joins the two when its size changes.
    queue!(out, Clear(ClearType::UntilNewLine))?;
    let end = used(cells).min(cells.len());
    let plain = (Color::Reset, Color::Reset, Modifier::empty());
    let mut style = plain;
    let mut x = 0;
    while x < end {
        let cell = &cells[x];
        let next = (cell.fg, cell.bg, cell.modifier);
        if next != style {
            if style != plain {
                queue!(out, SetAttribute(Attribute::Reset))?;
            }
            for (modifier, attribute) in [
                (Modifier::BOLD, Attribute::Bold),
                (Modifier::DIM, Attribute::Dim),
                (Modifier::ITALIC, Attribute::Italic),
                (Modifier::UNDERLINED, Attribute::Underlined),
                (Modifier::REVERSED, Attribute::Reverse),
            ] {
                if cell.modifier.contains(modifier) {
                    queue!(out, SetAttribute(attribute))?;
                }
            }
            if (cell.fg, cell.bg) != (Color::Reset, Color::Reset) {
                let colors = Colors::new(cell.fg.into_crossterm(), cell.bg.into_crossterm());
                queue!(out, SetColors(colors))?;
            }
            style = next;
        }
        queue!(out, Print(cell.symbol()))?;
        x += cell.symbol().width().max(1);
    }
    if style != plain {
        queue!(out, SetAttribute(Attribute::Reset))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
