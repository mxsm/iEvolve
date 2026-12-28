//! Lists the sessions to choose from.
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
use ievolve_runtime::{CloudAccess, Origin, StoredSession, Summary, desktop::Activity};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::Stylize,
    text::Line,
};
use std::{
    io,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, TryRecvError, channel},
    thread,
    time::{Duration, SystemTime},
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

/// Windows adds a prefix to canonical paths that `cd` and other tools refuse.
pub fn readable(path: &Path) -> String {
    let path = path.to_string_lossy();
    path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned()
}

pub fn ago(time: Duration) -> String {
    match time.as_secs() {
        0..60 => "just now".into(),
        s @ 60..3600 => format!("{} min ago", s / 60),
        s @ 3600..86400 => format!("{} h ago", s / 3600),
        s => format!("{} days ago", s / 86400),
    }
}

/// The first message of a session, and who sent it if that was not a person.
pub fn title(summary: &Summary) -> String {
    let origin = match &summary.origin {
        Origin::Interface => String::new(),
        Origin::Command => " (exec)".into(),
        Origin::Agent(name) => format!(" ({name})"),
    };
    format!("{}{origin}", summary.title)
}

fn entry(session: &StoredSession, summary: &Summary, project: &Path, now: SystemTime) -> String {
    let age = ago(now.duration_since(session.updated).unwrap_or_default());
    let mut text = format!("{age:<12}  {}", title(summary));
    if !matches!(session.activity, Activity::Stopped) {
        text.push_str(" · open elsewhere");
    }
    if session.project != project {
        text.push_str(" · ");
        text.push_str(&readable(&session.project));
    }
    text
}

/// The rows for these sessions, as seen from a project. A damaged session does
/// not hide the others.
pub fn rows(
    client: CloudAccess,
    sessions: Vec<StoredSession>,
    project: PathBuf,
) -> impl Iterator<Item = SessionRow> + Send + 'static {
    let now = SystemTime::now();
    let rows = sessions.into_iter().enumerate();
    rows.filter_map(move |(number, session)| {
        let summary = client.session_summary(&session).ok()??;
        let text = entry(&session, &summary, &project, now);
        Some(SessionRow { number, text })
    })
}

/// Let the user choose a session. Return nothing if the user closes the list.
pub fn choose_session(
    display: DisplayOptions,
    rows: impl Iterator<Item = SessionRow> + Send + 'static,
) -> io::Result<Option<usize>> {
    let mut surface = Surface::open(Screen::Full)?;
    let result = choose(&mut surface, &mut Keyboard::default(), display, rows);
    surface.close().and(result)
}

/// The rows arrive one by one because reading them takes time.
pub(crate) fn choose(
    surface: &mut Surface,
    keyboard: &mut Keyboard,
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
    sessions.run(surface, keyboard, display)
}

impl Sessions {
    fn run(
        &mut self,
        surface: &mut Surface,
        keyboard: &mut Keyboard,
        display: DisplayOptions,
    ) -> io::Result<Option<usize>> {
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

    #[test]
    fn a_choice_names_the_state_and_another_project() {
        let show = |project: &str, activity, title: &str, origin| {
            let session = StoredSession {
                project: project.into(),
                id: "1".into(),
                created_at: 0,
                updated: SystemTime::UNIX_EPOCH,
                activity,
            };
            let summary = Summary {
                title: title.into(),
                origin,
            };
            let now = SystemTime::UNIX_EPOCH + Duration::from_secs(120);
            entry(&session, &summary, Path::new("one"), now)
        };
        let text = show("one", Activity::Waiting, "Fix the cart", Origin::Command);
        assert!(text.starts_with("2 min ago     Fix") && text.ends_with("(exec) · open elsewhere"));
        let text = show("two", Activity::Stopped, "Port it", Origin::Interface);
        assert_eq!(text, "2 min ago     Port it · two");
    }

    #[test]
    fn times_are_short() {
        for (seconds, expected) in [
            (59, "just now"),
            (60, "1 min ago"),
            (86_399, "23 h ago"),
            (172_800, "2 days ago"),
        ] {
            assert_eq!(ago(Duration::from_secs(seconds)), expected);
        }
    }
}
