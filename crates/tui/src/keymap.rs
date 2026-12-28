//! Every key binding. What an action does depends on the state of the interface.
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Quit,
    Enter,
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

const BINDINGS: &[(KeyCode, Held, Action)] = &[
    (
        KeyCode::Char('c'),
        Held::With(KeyModifiers::CONTROL),
        Action::Quit,
    ),
    (
        KeyCode::Char('v'),
        Held::With(KeyModifiers::CONTROL),
        Action::PasteImage,
    ),
    (
        KeyCode::Char('t'),
        Held::With(KeyModifiers::CONTROL),
        Action::Details,
    ),
    (
        KeyCode::Char('o'),
        Held::With(KeyModifiers::CONTROL),
        Action::Details,
    ),
    (KeyCode::F(2), Held::Any, Action::Original),
    (KeyCode::F(3), Held::Any, Action::Details),
    (
        KeyCode::F(4),
        Held::Exactly(KeyModifiers::NONE),
        Action::Language,
    ),
    (KeyCode::F(6), Held::Any, Action::PasteImage),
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
