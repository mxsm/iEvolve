use super::*;
use KeyCode::*;
use crossterm::event::{KeyCode, KeyModifiers};
use ievolve_runtime::{ReviewTarget, SessionMode};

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
        Some(crate::composer::Menu {
            names: vec![
                "model",
                "permissions",
                "plan",
                "memory",
                "remember",
                "review",
                "diff",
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
        Some(11 + usize::from(cfg!(feature = "learning")))
    );
    idle(&mut input, Char('m'));
    idle(&mut input, Down);
    assert_eq!(
        input.menu(),
        Some(crate::composer::Menu {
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
        Some(crate::composer::Menu {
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

#[test]
fn paste_provenance_survives_edits_and_queueing() {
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

#[test]
fn rows_and_the_cursor_agree_for_wide_characters() {
    use super::layout::{place, position, rows};
    let family = "👨\u{200d}👩\u{200d}👧";
    let end = |text: &str, width| place(&rows(text, width), text, text.len());
    for (text, expected) in [
        ("你好", (0, 4)),
        ("a\n", (1, 0)),
        ("one\n\t二", (1, 6)),
        ("字字字字字", (0, 10)),
        ("字字字字字字", (1, 2)),
        ("a字字字字字", (1, 2)),
        ("xxxxxxxxxx", (0, 10)),
        ("xxxxxxxxxxy", (1, 1)),
        ("e\u{301}e\u{301}", (0, 2)),
        (family, (0, 2)),
        ("\u{202e}", (0, 8)),
    ] {
        assert_eq!(end(text, 10), expected, "{text:?}");
    }
    let text = "一二三四五六七\nx";
    let split = rows(text, 10);
    let shown: Vec<_> = split.iter().map(|row| row.text.as_str()).collect();
    assert_eq!(shown, ["一二三四五", "六七", "x"]);
    // Every place in the draft maps to a cell and back.
    for (at, _) in text.char_indices() {
        let (row, cells) = place(&split, text, at);
        assert_eq!(position(&split[row], text, cells), at);
    }
}

#[test]
fn editing_moves_by_visible_characters_words_and_lines() {
    let family = "👨\u{200d}👩\u{200d}👧";
    let mut input = Editor::default();
    input.set(format!("one 二 {family}"), false);
    for (action, text, cursor) in [
        (Action::Left, format!("one 二 {family}"), 8),
        (Action::Right, format!("one 二 {family}"), 8 + family.len()),
        (Action::Backspace, "one 二 ".into(), 8),
        (Action::Newline, "one 二 \n".into(), 9),
        (Action::Type('x'), "one 二 \nx".into(), 10),
        (Action::Type(' '), "one 二 \nx ".into(), 11),
        (Action::DeleteWord, "one 二 \n".into(), 9),
        // At the start of a line, continue with the one above.
        (Action::DeleteToStart, "one 二 ".into(), 8),
        (Action::Home, "one 二 ".into(), 0),
        (Action::Right, "one 二 ".into(), 1),
        (Action::Leave, "oe 二 ".into(), 1),
        (Action::DeleteToEnd, "o".into(), 1),
        (Action::DeleteToEnd, "o".into(), 1),
        (Action::DeleteToStart, String::new(), 0),
        (Action::DeleteToStart, String::new(), 0),
        (Action::DeleteWord, String::new(), 0),
        (Action::Left, String::new(), 0),
        (Action::Right, String::new(), 0),
    ] {
        input.edit(action);
        assert_eq!((&*input.text, input.cursor), (&*text, cursor), "{action:?}");
    }
}

#[test]
fn arrows_follow_the_wrapped_rows_before_the_history() {
    let mut input = Editor::default();
    input.columns.set(10);
    input.set("一二三四五六七\nabc".into(), false);
    // The cursor stays between two characters, so it moves from cell 3 to 2.
    for (intent, cursor) in [(Intent::None, 18), (Intent::None, 3), (Intent::Previous, 3)] {
        assert_eq!(idle(&mut input, Up), intent);
        assert_eq!(input.cursor, cursor);
    }
    assert_eq!(idle(&mut input, Down), Intent::None);
    assert_eq!(idle(&mut input, Down), Intent::None);
    assert_eq!(idle(&mut input, Down), Intent::Next);
    // Recalling is not possible while a question waits.
    assert_eq!(input.key(Down.into(), true, true, false), Intent::None);
}

#[test]
fn breaking_a_line_never_sends_the_draft() {
    use crossterm::event::KeyModifiers;
    for (code, modifiers) in [
        (Enter, KeyModifiers::SHIFT),
        (Enter, KeyModifiers::ALT),
        (Char('j'), KeyModifiers::CONTROL),
    ] {
        for running in [false, true] {
            let mut input = Editor::default();
            input.set("one".into(), false);
            let key = KeyEvent::new(code, modifiers);
            assert_eq!(input.key(key, running, false, false), Intent::None);
            assert_eq!(input.text, "one\n");
        }
    }
    // AltGr types a character on many keyboards.
    let mut input = Editor::default();
    let alt_gr = KeyModifiers::CONTROL | KeyModifiers::ALT;
    input.key(KeyEvent::new(Char('@'), alt_gr), false, false, false);
    assert_eq!(input.text, "@");
}
