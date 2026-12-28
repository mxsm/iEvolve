//! Takes over the terminal and gives it back.
use crate::{
    Options,
    app::App,
    view::{View, draw},
};
use crossterm::{
    event::{self, DisableBracketedPaste, EnableBracketedPaste, Event},
    execute,
};
use ievolve_runtime::CloudAccess;
use std::io::{self, IsTerminal};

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
    let mut terminal = ratatui::try_init()?;
    let result = execute!(io::stdout(), EnableBracketedPaste).and_then(|_| {
        app.submit_prompt();
        app.screen(&mut terminal)
    });
    let disable = execute!(io::stdout(), DisableBracketedPaste);
    let restore = ratatui::try_restore();
    result?;
    disable?;
    Ok(restore?)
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
    term.hide_cursor()?;
    let mut cursor = None;
    term.draw(|frame| cursor = draw(frame, view))?;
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
