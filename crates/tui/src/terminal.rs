//! Takes over the terminal and gives it back.
use crate::{
    Options, Screen,
    app::App,
    scrollback::{self, Scrollback},
    view::{View, draw, intro, pane},
};
use crossterm::{
    cursor::Show,
    event::{
        self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyboardEnhancementFlags,
        PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
    },
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ievolve_runtime::CloudAccess;
use ratatui::{
    DefaultTerminal,
    backend::CrosstermBackend,
    layout::{Position, Size},
    text::Line,
};
use std::{
    io::{self, BufWriter, IsTerminal},
    sync::atomic::{AtomicBool, Ordering},
};

pub fn open(client: CloudAccess, options: Options) -> Result<(), Box<dyn std::error::Error>> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(options
            .display
            .language
            .text(
                "An interactive terminal is required.",
                "请在交互式终端中运行此命令。",
            )
            .into());
    }
    let mut app = App::launch(client, options)?;
    let mut surface = Surface::open(app.screen_choice())?;
    if surface.refused() {
        app.explain_full_screen();
    }
    app.submit_prompt();
    app.first_steps();
    let result = app.screen(&mut surface);
    let restored = surface.close();
    result?;
    restored?;
    if let Some(hint) = app.farewell() {
        println!("{hint}");
    }
    Ok(())
}

/// A page covers the conversation. The panic handler has to leave it first.
static COVERED: AtomicBool = AtomicBool::new(false);

/// What the interface draws on.
pub(crate) enum Surface {
    Full {
        terminal: DefaultTerminal,
        /// The terminal could not keep the conversation in its history.
        refused: bool,
    },
    History {
        main: Box<Scrollback<BufWriter<io::Stdout>>>,
        /// A temporary page over the conversation.
        page: Option<DefaultTerminal>,
    },
}

impl Surface {
    pub fn open(screen: Screen) -> io::Result<Self> {
        let mut refused = false;
        if screen == Screen::Scrollback {
            if let Some(surface) = Self::history()? {
                return Ok(surface);
            }
            refused = true;
        }
        let terminal = ratatui::try_init()?;
        execute!(io::stdout(), EnableBracketedPaste)?;
        find_keys();
        enter_keys()?;
        Ok(Self::Full { terminal, refused })
    }

    /// Return nothing if this terminal cannot place text reliably.
    fn history() -> io::Result<Option<Self>> {
        let size = terminal_size()?;
        if !places_text() || size.0 < 20 || size.1 < 8 {
            return Ok(None);
        }
        enable_raw_mode()?;
        let Ok((column, _)) = crossterm::cursor::position() else {
            disable_raw_mode()?;
            return Ok(None);
        };
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if COVERED.load(Ordering::Relaxed) {
                let _ = execute!(io::stdout(), LeaveAlternateScreen);
            }
            let _ = leave_keys();
            scrollback::abandon();
            let _ = execute!(io::stdout(), DisableBracketedPaste);
            let _ = disable_raw_mode();
            hook(info);
        }));
        execute!(io::stdout(), EnableBracketedPaste)?;
        if column > 0 {
            execute!(io::stdout(), crossterm::style::Print("\r\n"))?;
        }
        find_keys();
        enter_keys()?;
        // xterm cuts rows instead of wrapping them. It sets this variable.
        let reflows =
            std::env::var_os("XTERM_VERSION").is_none() || std::env::var_os("TMUX").is_some();
        let main = Scrollback::new(BufWriter::new(io::stdout()), size.into(), reflows);
        Ok(Some(Self::History {
            main: Box::new(main),
            page: None,
        }))
    }

    pub fn refused(&self) -> bool {
        matches!(self, Self::Full { refused: true, .. })
    }

    /// Another session starts here.
    pub fn restart(&mut self, clear: bool) -> io::Result<()> {
        match self {
            Self::Full { .. } => Ok(()),
            Self::History { main, .. } => main.restart(clear),
        }
    }

    pub fn inline(&self) -> bool {
        matches!(self, Self::History { page: None, .. })
    }

    pub fn size(&self) -> io::Result<Size> {
        match self {
            Self::Full { terminal, .. } => terminal.size(),
            Self::History { .. } => Ok(terminal_size()?.into()),
        }
    }

    /// Give the terminal to another program for a while.
    pub fn suspend<T>(&mut self, run: impl FnOnce() -> T) -> io::Result<T> {
        self.cover(false)?;
        leave_keys()?;
        execute!(io::stdout(), DisableBracketedPaste)?;
        match self {
            Self::Full { .. } => execute!(io::stdout(), LeaveAlternateScreen, Show)?,
            Self::History { main, .. } => main.close()?,
        }
        disable_raw_mode()?;
        let result = run();
        enable_raw_mode()?;
        match self {
            Self::Full { terminal, .. } => {
                execute!(io::stdout(), EnterAlternateScreen)?;
                terminal.clear()?;
            }
            Self::History { .. } => {
                if crossterm::cursor::position().is_ok_and(|(column, _)| column > 0) {
                    execute!(io::stdout(), crossterm::style::Print("\r\n"))?;
                }
            }
        }
        execute!(io::stdout(), EnableBracketedPaste)?;
        enter_keys()?;
        Ok(result)
    }

    /// Open or close the page that covers the conversation for a while.
    pub fn cover(&mut self, open: bool) -> io::Result<()> {
        let Self::History { page, .. } = self else {
            return Ok(());
        };
        if open && page.is_none() {
            execute!(io::stdout(), EnterAlternateScreen)?;
            COVERED.store(true, Ordering::Relaxed);
            enter_keys()?;
            *page = Some(ratatui::Terminal::new(CrosstermBackend::new(io::stdout()))?);
        } else if !open && page.take().is_some() {
            leave_keys()?;
            execute!(io::stdout(), LeaveAlternateScreen)?;
            COVERED.store(false, Ordering::Relaxed);
        }
        Ok(())
    }

    /// The width of a row in the history. Look for the pane first if the
    /// terminal has a new size.
    pub fn columns(&mut self) -> io::Result<usize> {
        let Self::History { main, .. } = self else {
            return Ok(0);
        };
        let size = Size::from(terminal_size()?);
        if size != main.size() {
            main.resized(size);
        }
        Ok(main.width().into())
    }

    /// Draw a frame. `finished` rows join the history for good. `live` rows
    /// can still change.
    pub fn draw(
        &mut self,
        previous: crate::Language,
        view: View<'_>,
        finished: Vec<Line<'static>>,
        live: &[Line<'static>],
    ) -> io::Result<()> {
        match self {
            Self::Full { terminal, .. }
            | Self::History {
                page: Some(terminal),
                ..
            } => present_frame(terminal, previous, view),
            Self::History { main, page: None } => {
                let (pane, cursor) = pane(&view, live, main.width(), main.size().height);
                let mut rows = finished;
                if main.fresh {
                    let mut title = intro(&view, main.width(), main.size().height);
                    if std::mem::take(&mut main.gap) {
                        title.insert(0, Line::default());
                    }
                    rows.splice(0..0, title);
                }
                main.paint(rows, pane, cursor)
            }
        }
    }

    /// Draw something other than a conversation on the whole screen.
    pub fn draw_page(
        &mut self,
        draw: impl FnOnce(&mut ratatui::Frame<'_>) -> Option<Position>,
    ) -> io::Result<()> {
        match self {
            Self::Full { terminal, .. }
            | Self::History {
                page: Some(terminal),
                ..
            } => place(terminal, draw),
            Self::History { page: None, .. } => Ok(()),
        }
    }

    pub fn close(&mut self) -> io::Result<()> {
        // Undo every step even if an earlier one fails.
        let paste = execute!(io::stdout(), DisableBracketedPaste);
        let screen = match self {
            Self::Full { .. } => {
                let keys = leave_keys();
                return ratatui::try_restore().and(paste).and(keys);
            }
            Self::History { .. } => self.cover(false),
        };
        let keys = leave_keys();
        let main = match self {
            Self::History { main, .. } => main.close(),
            Self::Full { .. } => Ok(()),
        };
        disable_raw_mode()
            .and(main)
            .and(screen)
            .and(paste)
            .and(keys)
    }
}

/// The terminal can tell Shift+Enter from Enter. Each of its two screens keeps
/// this setting for itself.
static EXTRA_KEYS: AtomicBool = AtomicBool::new(false);

fn find_keys() {
    let found = crossterm::terminal::supports_keyboard_enhancement().unwrap_or(false);
    EXTRA_KEYS.store(found, Ordering::Relaxed);
}

fn enter_keys() -> io::Result<()> {
    if EXTRA_KEYS.load(Ordering::Relaxed) {
        let flags = KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES;
        execute!(io::stdout(), PushKeyboardEnhancementFlags(flags))?;
    }
    Ok(())
}

fn leave_keys() -> io::Result<()> {
    if EXTRA_KEYS.load(Ordering::Relaxed) {
        execute!(io::stdout(), PopKeyboardEnhancementFlags)?;
    }
    Ok(())
}

/// Windows consoles before version 10 do not understand escape sequences.
fn places_text() -> bool {
    #[cfg(windows)]
    if !crossterm::ansi_support::supports_ansi() {
        return false;
    }
    std::env::var_os("TERM").is_none_or(|term| term != "dumb")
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
    place(term, |frame| draw(frame, view))
}

fn place<B: ratatui::backend::Backend>(
    term: &mut ratatui::Terminal<B>,
    draw: impl FnOnce(&mut ratatui::Frame<'_>) -> Option<Position>,
) -> Result<(), B::Error> {
    term.hide_cursor()?;
    let mut cursor = None;
    term.draw(|frame| cursor = draw(frame))?;
    if let Some(position) = cursor {
        term.set_cursor_position(position)?;
        term.show_cursor()?;
    }
    Ok(())
}

/// The width and height of the terminal in characters.
pub fn terminal_size() -> io::Result<(u16, u16)> {
    ratatui::crossterm::terminal::size()
}

/// Read one line without showing it. Return false if the user cancels. The
/// caller owns the buffer so that it can wipe it, and it never grows.
pub fn read_hidden(line: &mut Vec<u8>) -> io::Result<bool> {
    use event::{KeyCode, KeyEventKind, KeyModifiers};
    struct Raw;
    impl Drop for Raw {
        fn drop(&mut self) {
            let _ = ratatui::crossterm::terminal::disable_raw_mode();
        }
    }
    ratatui::crossterm::terminal::enable_raw_mode()?;
    let _raw = Raw;
    loop {
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind == KeyEventKind::Release {
            continue;
        }
        match key.code {
            KeyCode::Enter => return Ok(true),
            KeyCode::Esc => return Ok(false),
            KeyCode::Char('c' | 'd') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                return Ok(false);
            }
            KeyCode::Backspace => {
                line.pop();
            }
            // Spaces around a pasted key are easy to miss when nothing shows.
            KeyCode::Char(c) if c.is_whitespace() => {}
            KeyCode::Char(c) => {
                let mut bytes = [0; 4];
                let bytes = c.encode_utf8(&mut bytes).as_bytes();
                if line.len() + bytes.len() <= line.capacity() {
                    line.extend_from_slice(bytes);
                }
            }
            _ => {}
        }
    }
}
