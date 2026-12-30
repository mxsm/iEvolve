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
    Pause,
    /// Go on to the next permission mode.
    NextMode,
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
        KeyCode::F(7),
        Held::Exactly(KeyModifiers::NONE),
        Action::Pause,
    ),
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
    (KeyCode::BackTab, Held::Any, Action::NextMode),
    (
        KeyCode::Tab,
        Held::Exactly(KeyModifiers::SHIFT),
        Action::NextMode,
    ),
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

/// The keys and what they do, in English and Chinese.
pub(crate) const SHORTCUTS: &[(&str, &str, &str)] = &[
    (
        "Enter",
        "Send, or add to the running task",
        "发送，或补充给正在运行的任务",
    ),
    ("Tab", "Send after the running task", "排到当前任务之后发送"),
    ("Shift+Enter  Ctrl+J", "Break the line", "换行"),
    ("Shift+Tab", "Change the permission mode", "切换权限模式"),
    (
        "F7",
        "Pause or resume the native task",
        "暂停或继续原生任务",
    ),
    ("Esc", "Stop the task", "停止任务"),
    ("Esc Esc", "Undo an earlier message", "撤销以前的消息"),
    ("Ctrl+C", "Stop, clear, then exit", "依次停止、清空、退出"),
    ("Ctrl+D Ctrl+D", "Exit", "退出"),
    (
        "↑ ↓  Ctrl+R",
        "Recall or search earlier messages",
        "取回或搜索以前的消息",
    ),
    ("Ctrl+G", "Write in your editor", "用你的编辑器编写"),
    ("Ctrl+T", "Show every detail", "查看完整过程"),
    ("Ctrl+V  Alt+V  F6", "Attach an image", "粘贴图片"),
    (
        "Ctrl+A  E  W  U  K",
        "Move and delete as in a shell",
        "移动和删除，同常见终端",
    ),
    ("F4", "中文", "English"),
    ("/  @", "Commands and files", "命令和文件"),
    (
        "!",
        "Run a command in the sandbox yourself",
        "自己在沙箱里运行一条命令",
    ),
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
