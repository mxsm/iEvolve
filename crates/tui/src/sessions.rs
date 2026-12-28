//! Chooses a session before the interface opens.
use crate::{
    DisplayOptions, Screen, Theme,
    app::choices::moved,
    composer::Editor,
    keyboard::{Keyboard, Waiting},
    keymap::{self, Action},
    list::{Kind, List, one_row},
    motion::AMBER,
    pane::columns,
    terminal::Surface,
    text::{MUTED, put},
};
use crossterm::event::{Event, KeyEventKind};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::Stylize,
    text::Line,
};
use std::{
    io,
    sync::mpsc::{Receiver, TryRecvError, channel},
    thread,
    time::Duration,
};

/// One session as a row of text, with the number that the caller gave it.
pub struct SessionRow {
    pub number: usize,
    pub text: String,
}

#[derive(Default)]
struct Sessions {
    rows: Vec<SessionRow>,
    more: Option<Receiver<SessionRow>>,
    filter: Editor,
    selected: usize,
}

enum Outcome {
    Open(usize),
    Close,
    Stay,
}

impl Sessions {
    fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Some(more) = &self.more {
            match more.try_recv() {
                Ok(row) => self.rows.push(row),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => self.more = None,
            }
            changed = true;
        }
        changed
    }

    /// Every word has to match.
    fn found(&self) -> Vec<&SessionRow> {
        let filter = self.filter.text.to_lowercase();
        let matches = |row: &&SessionRow| {
            let text = row.text.to_lowercase();
            filter.split_whitespace().all(|word| text.contains(word))
        };
        self.rows.iter().filter(matches).collect()
    }

    fn key(&mut self, action: Option<Action>, pressed: bool) -> Outcome {
        let count = self.found().len();
        if let Some(selected) = moved(action, self.selected, count) {
            self.selected = selected;
            return Outcome::Stay;
        }
        match action {
            Some(Action::Escape | Action::Interrupt) => return Outcome::Close,
            Some(Action::Leave) if self.filter.text.is_empty() => return Outcome::Close,
            Some(Action::Enter) if pressed => {
                if let Some(row) = self.found().get(self.selected) {
                    return Outcome::Open(row.number);
                }
            }
            None | Some(Action::Enter | Action::Newline) => {}
            Some(action) => {
                self.filter.edit(action);
                self.filter.files = None;
                self.selected = 0;
            }
        }
        Outcome::Stay
    }

    fn draw(&self, frame: &mut Frame<'_>, display: DisplayOptions) -> Option<Position> {
        let area = frame.area();
        let buf = frame.buffer_mut();
        if area.height < 4 || area.width < 8 {
            return None;
        }
        let row = |y, height| Rect::new(area.x, area.y + y, area.width, height);
        let l = display.language;
        let mut input = Line::from("❯ ".fg(AMBER).bold());
        let filter = &self.filter.text;
        // The end of a long filter is more useful than its start.
        let room = columns(area.width.into()).1;
        let shown = crate::text::clipped(filter, room);
        let cursor = Position::new(area.x + 2 + Line::from(&*shown).width() as u16, area.y);
        if filter.is_empty() {
            input.push_span(l.text("Type to search", "输入文字筛选").fg(MUTED));
        } else {
            input.push_span(shown);
        }
        put(buf, input, row(0, 1));
        let rows = self
            .found()
            .into_iter()
            .map(|row| one_row(&row.text).into());
        let mut list = List::new(Kind::Sessions, rows.collect(), self.selected);
        list.loading = self.more.is_some();
        list.draw(buf, row(1, area.height - 1), display);
        if display.theme == Theme::Mono {
            use ratatui::style::{Color, Style};
            buf.set_style(area, Style::new().fg(Color::Reset).bg(Color::Reset));
        }
        Some(cursor)
    }
}

/// Let the user choose a session. The rows arrive one by one because reading
/// them takes time. Return nothing if the user closes the list.
pub fn choose_session(
    display: DisplayOptions,
    rows: impl Iterator<Item = SessionRow> + Send + 'static,
) -> io::Result<Option<usize>> {
    let (tx, more) = channel();
    // Dropping the list ends this thread.
    thread::spawn(move || {
        for row in rows {
            if tx.send(row).is_err() {
                break;
            }
        }
    });
    let mut sessions = Sessions {
        more: Some(more),
        ..Sessions::default()
    };
    let mut surface = Surface::open(Screen::Full)?;
    let result = sessions.run(&mut surface, display);
    surface.close().and(result)
}

impl Sessions {
    fn run(&mut self, surface: &mut Surface, display: DisplayOptions) -> io::Result<Option<usize>> {
        let mut keyboard = Keyboard::default();
        let mut dirty = true;
        loop {
            dirty |= self.poll();
            if dirty {
                surface.draw_page(|frame| self.draw(frame, display))?;
                dirty = false;
            }
            let wait = if self.more.is_some() { 50 } else { 30_000 };
            if !keyboard.poll(Duration::from_millis(wait))? {
                continue;
            }
            dirty = true;
            match keyboard.read(Waiting::Draft)? {
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    let pressed = key.kind == KeyEventKind::Press;
                    match self.key(keymap::action(key), pressed) {
                        Outcome::Open(number) => return Ok(Some(number)),
                        Outcome::Close => return Ok(None),
                        Outcome::Stay => {}
                    }
                }
                Event::Paste(text) => {
                    for c in one_row(&text).chars().filter(|c| !c.is_control()) {
                        self.filter.edit(Action::Type(c));
                    }
                    self.filter.files = None;
                    self.selected = 0;
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Sessions {
        let row = |(number, text): (usize, &str)| SessionRow {
            number,
            text: text.into(),
        };
        let rows = ["Fix the cart", "修复购物车", "Explain the cart"];
        Sessions {
            rows: rows.into_iter().enumerate().map(row).collect(),
            ..Sessions::default()
        }
    }

    #[test]
    fn typing_narrows_the_list_and_enter_opens_the_right_session() {
        let mut sessions = sample();
        for c in "CART ex".chars() {
            sessions.key(Some(Action::Type(c)), true);
        }
        assert!(matches!(
            sessions.key(Some(Action::Enter), true),
            Outcome::Open(2)
        ));
        sessions.key(Some(Action::Type('!')), true);
        // Without a result, nothing opens.
        assert!(matches!(
            sessions.key(Some(Action::Enter), true),
            Outcome::Stay
        ));
        assert!(matches!(
            sessions.key(Some(Action::Escape), true),
            Outcome::Close
        ));
        let mut sessions = sample();
        sessions.key(Some(Action::Up), true);
        assert_eq!(sessions.selected, 2);
        // A held Enter from the shell opens nothing.
        assert!(matches!(
            sessions.key(Some(Action::Enter), false),
            Outcome::Stay
        ));
    }

    #[test]
    fn the_list_fits_every_window() -> Result<(), Box<dyn std::error::Error>> {
        use ratatui::{Terminal, backend::TestBackend};
        for (w, h) in [(1, 1), (8, 4), (40, 8), (100, 30)] {
            let mut sessions = sample();
            sessions.filter.set("车".into(), false);
            let mut terminal = Terminal::new(TestBackend::new(w, h))?;
            let mut cursor = None;
            terminal.draw(|frame| cursor = sessions.draw(frame, DisplayOptions::default()))?;
            assert!(cursor.is_none_or(|at| at.x < w && at.y < h));
            let text = format!("{}", terminal.backend()).replace(' ', "");
            assert_eq!(text.contains("❯修复购物车"), w >= 40, "{text}");
            assert!(!text.contains("Fix"));
        }
        Ok(())
    }
}
