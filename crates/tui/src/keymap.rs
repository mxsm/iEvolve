//! Every key binding. What an action does depends on the state of the interface.
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    /// Ctrl+C: stop a task, clear the draft or leave.
    Interrupt,
    /// Ctrl+D: leave, or delete the next character.
    Leave,
    Enter,
    /// Break the line without sending.
    Newline,
    Tab,
    Escape,
    PageUp,
    PageDown,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    Backspace,
    Delete,
    DeleteWord,
    DeleteToStart,
    DeleteToEnd,
    /// Search earlier messages.
    Search,
    /// Change the draft in another program.
    OpenEditor,
    PasteImage,
    /// Switch between a summary and the original of a pending action.
    Original,
    /// Show or hide the details of the conversation.
    Details,
    Language,
    Type(char),
}

/// The modifiers that a binding needs.
enum Held {
    /// The key works with any modifier.
    Any,
    /// Other modifiers may be held as well.
    With(KeyModifiers),
    Exactly(KeyModifiers),
}

const CTRL: Held = Held::With(KeyModifiers::CONTROL);

const BINDINGS: &[(KeyCode, Held, Action)] = &[
    (KeyCode::Char('c'), CTRL, Action::Interrupt),
    (KeyCode::Char('d'), CTRL, Action::Leave),
    (KeyCode::Char('j'), CTRL, Action::Newline),
    (KeyCode::Char('a'), CTRL, Action::Home),
    (KeyCode::Char('e'), CTRL, Action::End),
    (KeyCode::Char('w'), CTRL, Action::DeleteWord),
    (KeyCode::Char('u'), CTRL, Action::DeleteToStart),
    (KeyCode::Char('k'), CTRL, Action::DeleteToEnd),
    (KeyCode::Char('r'), CTRL, Action::Search),
    (KeyCode::Char('g'), CTRL, Action::OpenEditor),
    (KeyCode::Char('v'), CTRL, Action::PasteImage),
    (KeyCode::Char('t'), CTRL, Action::Details),
    (KeyCode::Char('o'), CTRL, Action::Details),
    // Windows Terminal keeps Ctrl+V for text.
    (
        KeyCode::Char('v'),
        Held::Exactly(KeyModifiers::ALT),
        Action::PasteImage,
    ),
    (KeyCode::F(2), Held::Any, Action::Original),
    (KeyCode::F(3), Held::Any, Action::Details),
    (
        KeyCode::F(4),
        Held::Exactly(KeyModifiers::NONE),
        Action::Language,
    ),
    (KeyCode::F(6), Held::Any, Action::PasteImage),
    (
        KeyCode::Enter,
        Held::Exactly(KeyModifiers::SHIFT),
        Action::Newline,
    ),
    // Some terminals can be set up to send this for Shift+Enter.
    (
        KeyCode::Enter,
        Held::Exactly(KeyModifiers::ALT),
        Action::Newline,
    ),
    (KeyCode::Enter, Held::Any, Action::Enter),
    (KeyCode::Tab, Held::Any, Action::Tab),
    (KeyCode::Esc, Held::Any, Action::Escape),
    (KeyCode::PageUp, Held::Any, Action::PageUp),
    (KeyCode::PageDown, Held::Any, Action::PageDown),
    (KeyCode::Up, Held::Any, Action::Up),
    (KeyCode::Down, Held::Any, Action::Down),
    (KeyCode::Left, Held::Any, Action::Left),
    (KeyCode::Right, Held::Any, Action::Right),
    (KeyCode::Home, Held::Any, Action::Home),
    (KeyCode::End, Held::Any, Action::End),
    (KeyCode::Backspace, Held::Any, Action::Backspace),
    (KeyCode::Delete, Held::Any, Action::Delete),
];

pub(crate) fn action(key: KeyEvent) -> Option<Action> {
    // AltGr arrives as both keys. Many layouts need it for `@` or `{`.
    const ALT_GR: KeyModifiers = KeyModifiers::CONTROL.union(KeyModifiers::ALT);
    if let KeyCode::Char(c) = key.code
        && key.modifiers.contains(ALT_GR)
        && !c.is_control()
        && !c.is_ascii_alphanumeric()
    {
        return Some(Action::Type(c));
    }
    let bound = BINDINGS.iter().find(|(code, held, _)| {
        *code == key.code
            && match held {
                Held::Any => true,
                Held::With(modifiers) => key.modifiers.contains(*modifiers),
                Held::Exactly(modifiers) => key.modifiers == *modifiers,
            }
    });
    if let Some((_, _, action)) = bound {
        return Some(*action);
    }
    match key.code {
        KeyCode::Char(c)
            if !c.is_control()
                && !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
        {
            Some(Action::Type(c))
        }
        _ => None,
    }
}
