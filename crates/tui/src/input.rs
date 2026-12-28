use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ievolve_runtime::{BUILTIN_COMMANDS, ReviewTarget, SessionMode};
use std::path::PathBuf;

#[derive(Default)]
pub struct Editor {
    pub pasted: bool,
    pub text: String,
    pub cursor: usize,
    selection: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Menu {
    pub names: Vec<&'static str>,
    pub selected: usize,
}

#[derive(Debug, PartialEq)]
pub enum Intent {
    ToggleReview,
    PasteImage,
    ClearDraft,
    Skills,
    Packs(crate::packs::Query),
    Memory(String),
    Review(ReviewTarget),
    Outside(Box<Intent>),
    None,
    Quit,
    Stop,
    Compact,
    Models,
    Language(Option<crate::Language>),
    Model(String, Option<String>),
    /// Show the modes, or choose one for the next message.
    Mode(Option<SessionMode>),
    /// Plan, optionally starting with this message.
    Plan(Option<String>),
    ApprovePlan,
    Scroll(isize),
    Send(String),
    Steer(String),
    Queue(String),
    Answer(String),
    Undo(usize),
    Fork(usize, Option<PathBuf>),
    Invalid,
}

impl Editor {
    pub fn menu(&self) -> Option<Menu> {
        let selected = self.selection?;
        let prefix = self.text.strip_prefix('/')?;
        if self.pasted || prefix.contains(char::is_whitespace) {
            return None;
        }
        // Command names come from the runtime. Only their order is local.
        const ORDER: [&str; 12] = [
            "model",
            "permissions",
            "plan",
            "memory",
            "remember",
            "review",
            "skills",
            "packs",
            "compact",
            "undo",
            "fork",
            "lang",
        ];
        let mut names: Vec<_> = BUILTIN_COMMANDS
            .iter()
            .copied()
            .filter(|name| cfg!(feature = "learning") || *name != "packs")
            .filter(|name| name.starts_with(prefix))
            .collect();
        names.sort_by_key(|name| ORDER.iter().position(|n| n == name).unwrap_or(ORDER.len()));
        Some(crate::input::Menu {
            selected: selected.min(names.len().saturating_sub(1)),
            names,
        })
    }

    // Return false for complete hand-typed commands and unknown names so
    // Enter can submit them through the normal command and skill resolver.
    fn menu_key(&mut self, key: KeyEvent) -> bool {
        use KeyCode::*;
        if !matches!(key.code, Up | Down | Enter | Tab | Esc) {
            return false;
        }
        let Some(menu) = self.menu() else {
            return false;
        };
        let count = menu.names.len();
        match key.code {
            Up if count > 0 => self.selection = Some((menu.selected + count - 1) % count),
            Down if count > 0 => self.selection = Some((menu.selected + 1) % count),
            Esc => self.selection = None,
            Enter | Tab if key.kind == KeyEventKind::Press => {
                let Some(&name) = menu.names.get(menu.selected) else {
                    return key.code == Tab;
                };
                if key.code == Enter && self.text.strip_prefix('/') == Some(name) {
                    return false;
                }
                self.text = format!("/{name}");
                if matches!(name, "remember" | "undo" | "fork") {
                    self.text.push(' ');
                }
                self.cursor = self.text.len();
                self.selection = None;
            }
            _ => {}
        }
        true
    }

    #[cfg(test)]
    fn key(&mut self, key: KeyEvent, running: bool, prompt: bool, watch: bool) -> Intent {
        self.key_with_skills(key, running, prompt, watch, false, |_| false)
    }

    pub fn key_with_skills(
        &mut self,
        key: KeyEvent,
        running: bool,
        prompt: bool,
        watch: bool,
        attached: bool,
        known: impl FnOnce(&str) -> bool,
    ) -> Intent {
        use KeyCode::*;
        if key.kind == KeyEventKind::Release {
            return Intent::None;
        }
        let eligible = !watch && !running && !prompt && !attached && !self.pasted;
        if !eligible {
            self.selection = None;
        }
        match key.code {
            Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => return Intent::Quit,
            PageUp => return Intent::Scroll(5),
            PageDown => return Intent::Scroll(-5),
            _ if watch => return Intent::None,
            Esc if running => return Intent::Stop,
            _ if eligible && self.menu_key(key) => return Intent::None,
            Char('v')
                if key.modifiers.contains(KeyModifiers::CONTROL)
                    && !running
                    && !prompt
                    && key.kind == KeyEventKind::Press =>
            {
                return Intent::PasteImage;
            }
            F(6) if !running && !prompt && key.kind == KeyEventKind::Press => {
                return Intent::PasteImage;
            }
            Esc => {
                *self = Self::default();
                return Intent::ClearDraft;
            }
            F(2) if prompt && key.kind == KeyEventKind::Press => return Intent::ToggleReview,
            Tab if prompt => {}
            Enter | Tab => {
                if key.kind != KeyEventKind::Press {
                    return Intent::None;
                }
                if prompt {
                    return Intent::Answer(std::mem::take(self).text);
                }
                let trimmed = self.text.trim();
                if trimmed.starts_with('/') {
                    // A mode change waits for the next message, so a running
                    // task does not have to stop for it.
                    let waits = running && !attached && !self.pasted && key.code == Enter;
                    let mut intent = match command(trimmed) {
                        intent @ (Intent::Mode(_) | Intent::Plan(_)) if eligible || waits => intent,
                        _ if !eligible || key.code == Tab => return Intent::Invalid,
                        intent => intent,
                    };
                    if intent == Intent::Invalid
                        && let Some(name) = trimmed
                            .split_whitespace()
                            .next()
                            .and_then(|s| s.strip_prefix('/'))
                        && !BUILTIN_COMMANDS.contains(&name)
                        && known(name)
                    {
                        intent = Intent::Send(trimmed.into());
                    }
                    if intent != Intent::Invalid {
                        *self = Self::default();
                    }
                    return intent;
                }
                let Editor { text, pasted, .. } = std::mem::take(self);
                if text.trim().is_empty() {
                    return Intent::None;
                }
                let intent = if !running {
                    Intent::Send(text)
                } else if key.code == Tab {
                    Intent::Queue(text)
                } else {
                    Intent::Steer(text)
                };
                return if pasted {
                    Intent::Outside(Box::new(intent))
                } else {
                    intent
                };
            }
            Char(c)
                if !c.is_control()
                    && !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                if eligible && c == '/' && self.cursor == 0 {
                    self.selection = Some(0);
                }
                self.text.insert(self.cursor, c);
                self.cursor += c.len_utf8();
            }
            Left | Backspace if self.cursor > 0 => {
                let at = self.text.floor_char_boundary(self.cursor - 1);
                if key.code == Backspace {
                    self.text.remove(at);
                }
                self.cursor = at;
            }
            Right if self.cursor < self.text.len() => {
                self.cursor = self.text.ceil_char_boundary(self.cursor + 1)
            }
            Delete if self.cursor < self.text.len() => {
                self.text.remove(self.cursor);
            }
            Home => self.cursor = 0,
            End => self.cursor = self.text.len(),
            _ => {}
        }
        if self.selection.is_some() && matches!(key.code, Char(_) | Backspace | Delete) {
            self.selection = self.text.starts_with('/').then_some(0);
        }
        Intent::None
    }
}

fn command(text: &str) -> Intent {
    if text.split_whitespace().next() == Some("/review") {
        return ReviewTarget::parse(text).map_or(Intent::Invalid, Intent::Review);
    }
    if matches!(
        text.split_whitespace().next(),
        Some("/remember" | "/memory")
    ) {
        return Intent::Memory(text.into());
    }
    if text == "/skills" || text == "/" {
        return Intent::Skills;
    }
    if text == "/compact" {
        return Intent::Compact;
    }
    let mut words = text.split_whitespace();
    let command = words.next();
    // Reserve the whole namespace even when the feature is disabled. A local
    // pack command must never fall through to the project skill resolver.
    if command == Some("/packs") {
        use crate::packs::Query;
        let action = words.next();
        let id = words.next().filter(|id| crate::packs::valid_id(id));
        return Intent::Packs(match (action, id, words.next(), words.next()) {
            (None, _, _, _) => Query::List,
            (Some("history"), Some(id), None, None) => Query::History(id.into()),
            #[cfg(feature = "learning")]
            (Some("stats"), Some(id), None, None) => Query::Stats(id.into()),
            #[cfg(feature = "learning")]
            (Some("wrong"), Some(id), Some(raw), None)
                if raw.bytes().all(|b| b.is_ascii_digit()) =>
            {
                raw.parse::<i64>()
                    .ok()
                    .filter(|n| *n > 0)
                    .map_or(Query::Help, |n| Query::Wrong(id.into(), n))
            }
            _ => Query::Help,
        });
    }
    if command == Some("/lang") {
        return match (words.next(), words.next()) {
            (None, None) => Intent::Language(None),
            (Some(tag), None) => crate::Language::parse(tag)
                .map_or(Intent::Invalid, |lang| Intent::Language(Some(lang))),
            _ => Intent::Invalid,
        };
    }
    if command == Some("/permissions") {
        return match (words.next(), words.next()) {
            (None, _) => Intent::Mode(None),
            (Some(name), None) => {
                SessionMode::parse(name).map_or(Intent::Invalid, |mode| Intent::Mode(Some(mode)))
            }
            _ => Intent::Invalid,
        };
    }
    if command == Some("/plan") {
        return match text["/plan".len()..].trim() {
            "" => Intent::Plan(None),
            "approve" => Intent::ApprovePlan,
            goal => Intent::Plan(Some(goal.into())),
        };
    }
    if command == Some("/model") {
        return match (words.next(), words.next(), words.next()) {
            (None, _, _) => Intent::Models,
            (Some(model), effort, None) => Intent::Model(model.into(), effort.map(str::to_owned)),
            _ => Intent::Invalid,
        };
    }
    let mut fields = text.splitn(3, ' ');
    let name = fields.next();
    let Some(n) = fields
        .next()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|n| *n > 0)
    else {
        return Intent::Invalid;
    };
    let path = fields.next().map(str::trim);
    match (name, path) {
        (Some("/undo"), None) => Intent::Undo(n),
        (Some("/fork"), path) => Intent::Fork(n, path.map(PathBuf::from)),
        _ => Intent::Invalid,
    }
}

#[test]
fn paste_provenance_survives_edits_and_queueing() {
    use KeyCode::*;
    for (running, key, intent) in [
        (false, Enter, Intent::Send("a".into())),
        (true, Tab, Intent::Queue("a".into())),
        (true, Enter, Intent::Steer("a".into())),
    ] {
        let mut input = Editor {
            pasted: true,
            ..Default::default()
        };
        input.key(KeyEvent::from(Char('a')), running, false, false);
        assert_eq!(
            input.key(KeyEvent::from(key), running, false, false),
            Intent::Outside(Box::new(intent))
        );
        assert!(!input.pasted);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use KeyCode::*;

    fn press(text: &str, key: KeyCode, running: bool, prompt: bool, watch: bool) -> Intent {
        let mut input = Editor::default();
        for c in text.chars() {
            assert_eq!(
                input.key(KeyEvent::from(Char(c)), running, prompt, watch),
                Intent::None
            );
        }
        input.key(KeyEvent::from(key), running, prompt, watch)
    }

    fn idle(editor: &mut Editor, key: KeyCode) -> Intent {
        editor.key_with_skills(key.into(), false, false, false, false, |_| {
            panic!("menu operations must not inspect the skill catalog")
        })
    }

    #[test]
    fn packs_are_local_even_if_a_skill_claims_the_name() {
        use crate::packs::Query;
        for (text, expected) in [
            ("/packs", Query::List),
            (
                "/packs history cart-review_1",
                Query::History("cart-review_1".into()),
            ),
            ("/packs history", Query::Help),
            ("/packs history ../cart", Query::Help),
            ("/packs history C:\\keys", Query::Help),
            ("/packs history cart extra", Query::Help),
            ("/packs reject cart 1 reason", Query::Help),
            ("/packs wrong", Query::Help),
            ("/packs wrong cart", Query::Help),
            ("/packs wrong cart 4 extra", Query::Help),
            ("/packs wrong cart 0", Query::Help),
            ("/packs wrong cart -4", Query::Help),
            ("/packs wrong cart +4", Query::Help),
            ("/packs wrong cart 9223372036854775808", Query::Help),
            ("/packs wrong ../cart 4", Query::Help),
            ("/packs stats", Query::Help),
            ("/packs stats /other", Query::Help),
            ("/packs stats cart 1", Query::Help),
            #[cfg(feature = "learning")]
            ("/packs stats cart", Query::Stats("cart".into())),
            #[cfg(feature = "learning")]
            ("/packs wrong cart 4", Query::Wrong("cart".into(), 4)),
            #[cfg(not(feature = "learning"))]
            ("/packs stats cart", Query::Help),
            #[cfg(not(feature = "learning"))]
            ("/packs wrong cart 4", Query::Help),
        ] {
            let mut input = Editor {
                text: text.into(),
                ..Default::default()
            };
            assert_eq!(
                input.key_with_skills(Enter.into(), false, false, false, false, |_| true),
                Intent::Packs(expected)
            );
            assert_eq!(press(text, Enter, true, false, false), Intent::Invalid);
            assert_eq!(press(text, Tab, true, false, false), Intent::Invalid);
            assert_eq!(press(text, Enter, false, false, true), Intent::None);
            assert_eq!(
                press(text, Enter, true, true, false),
                Intent::Answer(text.into())
            );
            let mut pasted = Editor {
                text: text.into(),
                pasted: true,
                ..Default::default()
            };
            assert_eq!(idle(&mut pasted, Enter), Intent::Invalid);
        }
    }

    #[test]
    fn packs_completion_requires_learning() {
        let mut input = Editor::default();
        idle(&mut input, Char('/'));
        idle(&mut input, Char('p'));
        idle(&mut input, Char('a'));
        assert_eq!(
            input.menu().is_some_and(|m| m.names.contains(&"packs")),
            cfg!(feature = "learning")
        );
        idle(&mut input, Tab);
        assert_eq!(
            input.text,
            if cfg!(feature = "learning") {
                "/packs"
            } else {
                "/pa"
            }
        );
    }

    #[test]
    fn slash_filters_builtins_and_fills_the_draft_without_submitting() {
        let mut input = Editor::default();
        assert_eq!(idle(&mut input, Char('/')), Intent::None);
        assert_eq!(
            input.menu(),
            Some(crate::input::Menu {
                names: vec![
                    "model",
                    "permissions",
                    "plan",
                    "memory",
                    "remember",
                    "review",
                    "skills",
                    #[cfg(feature = "learning")]
                    "packs",
                    "compact",
                    "undo",
                    "fork",
                    "lang"
                ],
                selected: 0,
            })
        );
        idle(&mut input, Up);
        assert_eq!(
            input.menu().map(|m| m.selected),
            Some(10 + usize::from(cfg!(feature = "learning")))
        );
        idle(&mut input, Char('m'));
        idle(&mut input, Down);
        assert_eq!(
            input.menu(),
            Some(crate::input::Menu {
                names: vec!["model", "memory"],
                selected: 1,
            })
        );
        assert_eq!(idle(&mut input, Enter), Intent::None);
        assert_eq!(input.text, "/memory");
        assert_eq!(input.cursor, input.text.len());
        assert!(input.menu().is_none());
        assert_eq!(idle(&mut input, Enter), Intent::Memory("/memory".into()));
        for key in [Char('/'), Char('u'), Tab] {
            assert_eq!(idle(&mut input, key), Intent::None);
        }
        assert_eq!(input.text, "/undo ");
        assert!(input.menu().is_none());
        idle(&mut input, Char('4'));
        assert_eq!(idle(&mut input, Enter), Intent::Undo(4));
    }

    #[test]
    fn mode_commands_work_during_a_task_but_never_from_a_paste() {
        for (text, expected) in [
            ("/permissions", Intent::Mode(None)),
            ("/permissions auto", Intent::Mode(Some(SessionMode::Auto))),
            (
                "/permissions read-only",
                Intent::Mode(Some(SessionMode::ReadOnly)),
            ),
            ("/plan", Intent::Plan(None)),
            (
                "/plan Find the  cause",
                Intent::Plan(Some("Find the  cause".into())),
            ),
        ] {
            let again = press(text, Enter, false, false, false);
            assert_eq!(again, expected);
            assert_eq!(press(text, Enter, true, false, false), expected);
            assert_eq!(press(text, Tab, true, false, false), Intent::Invalid);
            assert_eq!(press(text, Enter, true, false, true), Intent::None);
            assert_eq!(
                press(text, Enter, true, true, false),
                Intent::Answer(text.into())
            );
            for running in [false, true] {
                let mut pasted = Editor {
                    text: text.into(),
                    pasted: true,
                    ..Default::default()
                };
                let intent = pasted.key(Enter.into(), running, false, false);
                assert_eq!(intent, Intent::Invalid);
            }
        }
        assert_eq!(
            press("/plan approve", Enter, false, false, false),
            Intent::ApprovePlan
        );
        // Approval needs the finished proposal, so it cannot wait in a queue.
        assert_eq!(
            press("/plan approve", Enter, true, false, false),
            Intent::Invalid
        );
        for text in ["/permissions unsafe", "/permissions ask auto"] {
            assert_eq!(press(text, Enter, false, false, false), Intent::Invalid);
        }
    }

    #[test]
    fn language_is_a_local_idle_command_only() {
        use crate::Language::{Chinese, English};
        for (text, expected) in [
            ("/lang", None),
            ("/lang en", Some(English)),
            ("/lang zh", Some(Chinese)),
            ("/lang zh-CN", Some(Chinese)),
        ] {
            assert_eq!(
                press(text, Enter, false, false, false),
                Intent::Language(expected)
            );
            assert_eq!(press(text, Enter, true, false, false), Intent::Invalid);
            assert_eq!(
                press(text, Enter, true, true, false),
                Intent::Answer(text.into())
            );
        }
        for text in ["/lang de", "/lang zh en"] {
            assert_eq!(press(text, Enter, false, false, false), Intent::Invalid);
        }
        let mut editor = Editor::default();
        for key in [Char('/'), Char('l'), Tab] {
            assert_eq!(idle(&mut editor, key), Intent::None);
        }
        assert_eq!(editor.text, "/lang");
        editor.pasted = true;
        assert_eq!(idle(&mut editor, Enter), Intent::Invalid);
    }

    #[test]
    fn escape_dismisses_before_clearing_and_retains_the_bare_slash_alias() {
        let mut input = Editor::default();
        idle(&mut input, Char('/'));
        assert_eq!(idle(&mut input, Esc), Intent::None);
        assert!(input.menu().is_none());
        assert_eq!((&*input.text, input.cursor), ("/", 1));
        assert_eq!(idle(&mut input, Enter), Intent::Skills);
        idle(&mut input, Char('/'));
        idle(&mut input, Esc);
        assert_eq!(idle(&mut input, Esc), Intent::ClearDraft);
        assert!(input.text.is_empty());
        assert_eq!(press("/skills", Enter, false, false, false), Intent::Skills);
    }

    #[test]
    fn no_matches_keep_the_draft_and_allow_explicit_skill_submission() {
        let mut input = Editor::default();
        for key in "/demo".chars().map(Char).chain([Up, Down, Tab]) {
            assert_eq!(idle(&mut input, key), Intent::None);
        }
        assert_eq!(
            input.menu(),
            Some(crate::input::Menu {
                names: vec![],
                selected: 0
            })
        );
        assert_eq!(
            input.key(Enter.into(), false, false, false),
            Intent::Invalid
        );
        assert_eq!(input.text, "/demo");
        assert_eq!(
            input.key_with_skills(Enter.into(), false, false, false, false, |name| name
                == "demo"),
            Intent::Send("/demo".into())
        );
        for c in "/undo".chars() {
            idle(&mut input, Char(c));
        }
        assert_eq!(idle(&mut input, Enter), Intent::Invalid);
    }

    #[test]
    fn only_a_typed_idle_controller_can_use_completions() {
        for (running, prompt, watch, attached, expected) in [
            (true, false, false, false, Intent::Invalid),
            (true, true, false, false, Intent::Answer("/m".into())),
            (false, false, true, false, Intent::None),
            (false, false, false, true, Intent::Invalid),
        ] {
            let mut input = Editor::default();
            for key in [Char('/'), Char('m')] {
                input.key_with_skills(key.into(), running, prompt, watch, attached, |_| false);
                assert!(input.menu().is_none());
            }
            assert_eq!(
                input.key_with_skills(Enter.into(), running, prompt, watch, attached, |_| true),
                expected
            );
        }
        let mut input = Editor::default();
        idle(&mut input, Char('/'));
        input.pasted = true;
        input.text.push_str("model");
        input.cursor = input.text.len();
        assert!(input.menu().is_none());
        assert_eq!(idle(&mut input, Enter), Intent::Invalid);
    }

    #[test]
    fn review_requires_a_typed_command_by_the_idle_controller() {
        let mut draft = Editor::default();
        for key in "/rev".chars().map(Char).chain([Tab]) {
            assert_eq!(idle(&mut draft, key), Intent::None);
        }
        assert_eq!(draft.text, "/review");
        assert_eq!(
            idle(&mut draft, Enter),
            Intent::Review(ReviewTarget::Working)
        );
        for (line, target) in [
            ("/review", ReviewTarget::Working),
            (
                "/review branch fix/cart main",
                ReviewTarget::Branch {
                    branch: "fix/cart".into(),
                    base: "main".into(),
                },
            ),
            (
                "/review commit 0123456789abcdef0123456789abcdef01234567",
                ReviewTarget::Commit("0123456789abcdef0123456789abcdef01234567".into()),
            ),
        ] {
            assert_eq!(
                press(line, Enter, false, false, false),
                Intent::Review(target)
            );
            assert_eq!(press(line, Enter, true, false, false), Intent::Invalid);
            let tab = if line == "/review" {
                Intent::None
            } else {
                Intent::Invalid
            };
            assert_eq!(press(line, Tab, false, false, false), tab);
            assert_eq!(press(line, Enter, true, false, true), Intent::None);
            assert_eq!(
                press(line, Enter, true, true, false),
                Intent::Answer(line.into())
            );
            let mut paste = Editor {
                text: line.to_owned(),
                pasted: true,
                cursor: line.len(),
                ..Default::default()
            };
            assert_eq!(
                paste.key(KeyEvent::from(Enter), false, false, false),
                Intent::Invalid
            );
        }
        for bad in [
            "/reviews",
            "/review branch topic",
            "/review commit",
            "/review run",
        ] {
            assert_eq!(press(bad, Enter, false, false, false), Intent::Invalid);
        }
    }

    #[test]
    fn memory_commands_are_idle_controller_actions_only() {
        for line in [
            "/remember Keep v1",
            "/memory",
            "/memory delete 5",
            "/memory confirm 3",
        ] {
            assert_eq!(
                press(line, Enter, false, false, false),
                Intent::Memory(line.into())
            );
            assert_eq!(press(line, Enter, true, false, false), Intent::Invalid);
            assert_eq!(press(line, Enter, false, false, true), Intent::None);
            let mut editor = Editor {
                pasted: true,
                text: line.into(),
                cursor: line.len(),
                ..Default::default()
            };
            assert_eq!(
                editor.key(KeyEvent::from(Enter), false, false, false),
                Intent::Invalid
            );
        }
        assert_eq!(
            press("/memoryx", Enter, false, false, false),
            Intent::Invalid
        );
    }
    #[test]
    fn enter_interrupts_at_a_boundary_tab_waits_for_completion_and_escape_stops() {
        assert_eq!(
            press("检查", Enter, false, false, false),
            Intent::Send("检查".into())
        );
        assert_eq!(
            press("adjust", Enter, true, false, false),
            Intent::Steer("adjust".into())
        );
        assert_eq!(
            press("next", Tab, true, false, false),
            Intent::Queue("next".into())
        );
        assert_eq!(press("draft", Esc, true, false, false), Intent::Stop);
        assert_eq!(press("yes", Esc, true, true, false), Intent::Stop);
    }

    #[test]
    fn only_the_idle_controller_can_list_and_change_models() {
        assert_eq!(press("/model", Enter, false, false, false), Intent::Models);
        assert_eq!(
            press("/model qwen3:1.7b", Enter, false, false, false),
            Intent::Model("qwen3:1.7b".into(), None)
        );
        let change = "/model  gpt-6.2-sol  high";
        assert_eq!(
            press(change, Enter, false, false, false),
            Intent::Model("gpt-6.2-sol".into(), Some("high".into()))
        );
        assert_eq!(
            press("/model a b c", Enter, false, false, false),
            Intent::Invalid
        );
        assert_eq!(press(change, Enter, true, false, false), Intent::Invalid);
        assert_eq!(press(change, Enter, true, false, true), Intent::None);
        assert_eq!(
            press(change, Enter, true, true, false),
            Intent::Answer(change.into())
        );
    }

    #[test]
    fn only_an_idle_controller_can_undo_or_fork() {
        assert_eq!(
            press("/compact", Enter, false, false, false),
            Intent::Compact
        );
        assert_eq!(
            press("/compact", Enter, true, false, false),
            Intent::Invalid
        );
        assert_eq!(
            press("/undo 3", Enter, false, false, false),
            Intent::Undo(3)
        );
        assert_eq!(
            press("/fork 2", Enter, false, false, false),
            Intent::Fork(2, None)
        );
        assert_eq!(
            press("/fork 2 a copy", Enter, false, false, false),
            Intent::Fork(2, Some("a copy".into()))
        );
        for text in ["/fork 0", "/undo -1", "/fork", "/undo 1 extra", "/invalid"] {
            assert_eq!(press(text, Enter, false, false, false), Intent::Invalid);
        }
        assert_eq!(press("/undo 1", Enter, true, false, false), Intent::Invalid);
        for key in [Esc, Enter, Tab] {
            for text in ["/fork 1", "/undo 1", "yes", "instruction"] {
                assert_eq!(press(text, key, true, false, true), Intent::None);
            }
        }
    }
    #[test]
    fn answers_are_never_queued_or_implicitly_trimmed() {
        assert_eq!(
            press(" yes ", Enter, true, true, false),
            Intent::Answer(" yes ".into())
        );
        assert_eq!(press("yes", Tab, true, true, false), Intent::None);
        assert_eq!(
            press("", Enter, true, true, false),
            Intent::Answer(String::new())
        );
    }
    #[test]
    fn caret_edits_unicode_at_character_boundaries() {
        let mut editor = Editor::default();
        for key in [Char('文'), Char('🦀'), Left, Backspace, Char('好'), End] {
            editor.key(KeyEvent::from(key), false, false, false);
        }
        assert_eq!(editor.text, "好🦀");
        assert_eq!(editor.cursor, editor.text.len());
    }
}
#[test]
fn list_commands_without_turning_paste_into_a_skill() {
    let mut e = Editor {
        text: "/skills".into(),
        ..Default::default()
    };
    let key = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(e.key(key, false, false, false), Intent::Skills);
    let mut e = Editor {
        text: "/skills".into(),
        pasted: true,
        ..Default::default()
    };
    assert_eq!(e.key(key, false, false, false), Intent::Invalid);
}
#[test]
fn skill_invocation_is_an_idle_typed_request_only() {
    let key = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    for (pasted, running, expected) in [
        (true, false, Intent::Invalid),
        (false, true, Intent::Invalid),
        (false, false, Intent::Send("/demo cart".into())),
    ] {
        let mut editor = Editor {
            text: "/demo cart".into(),
            pasted,
            cursor: 10,
            ..Default::default()
        };
        assert_eq!(
            editor.key_with_skills(key, running, false, false, false, |s| s == "demo"),
            expected
        );
    }
}
#[test]
fn paste_an_image_only_when_editing_an_idle_draft() {
    let key = KeyEvent::new(KeyCode::Char('v'), KeyModifiers::CONTROL);
    let mut input = Editor::default();
    assert_eq!(input.key(key, false, false, false), Intent::PasteImage);
    for (busy, prompt, watch) in [
        (true, false, false),
        (true, true, false),
        (false, false, true),
    ] {
        assert_eq!(input.key(key, busy, prompt, watch), Intent::None);
    }
}
