use super::editing::Again;
use super::events::interrupts_intro;
use super::*;
use crate::{DisplayOptions, Language, command::Intent, history};
use crossterm::event::Event;
use ievolve_runtime::{LaunchOptions, PROFILES, select};

#[test]
fn initial_console_events_do_not_skip_the_welcome_frames() {
    use event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
    let mut enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    assert!(interrupts_intro(&Event::Key(enter), false));
    enter.kind = KeyEventKind::Release;
    assert!(!interrupts_intro(&Event::Key(enter), false));
    assert!(!interrupts_intro(&Event::Resize(96, 26), false));
    assert!(interrupts_intro(&Event::Resize(80, 24), true));
    assert!(interrupts_intro(&Event::Paste("draft".into()), false));
}

fn app() -> Result<App, Box<dyn std::error::Error>> {
    Ok(App::open(
        CloudAccess::system()?,
        Options {
            display: DisplayOptions::default(),
            project: "project".into(),
            id: None,
            prompt: None,
            selection: None,
            launch: LaunchOptions::default(),
            pictures: vec![],
            record: None,
        },
    )?)
}

#[test]
fn a_startup_prompt_is_submitted_once_like_typed_text() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let start = |text: &str| -> Result<App, Box<dyn std::error::Error>> {
        let mut app = app()?;
        app.options.project = temp.path().join("missing");
        app.options.prompt = Some(text.into());
        app.submit_prompt();
        assert!(app.options.prompt.is_none());
        Ok(app)
    };
    let app = start("/lang zh-CN")?;
    assert_eq!(app.options.display.language, Language::Chinese);
    assert!(app.input.text.is_empty() && app.chat.lines.is_empty());
    // An unknown command stays in the draft and never reaches the model.
    let app = start("/unknown")?;
    assert_eq!(app.input.text, "/unknown");
    assert!(app.worker.is_none() && !app.chat.lines.is_empty());
    // A message is sent at once. This project does not exist.
    let app = start("修复空购物车")?;
    assert!(app.input.text.is_empty() && app.worker.is_none());
    assert!(!app.chat.lines.is_empty());
    let mut app = self::app()?;
    app.submit_prompt();
    assert!(app.chat.lines.is_empty() && app.worker.is_none());
    Ok(())
}

#[test]
fn review_never_takes_over_the_conversation_or_queues_another_request()
-> Result<(), Box<dyn std::error::Error>> {
    use ievolve_runtime::ReviewTarget;
    let temp = tempfile::tempdir()?;
    for id in [None, Some("current".to_owned())] {
        let mut app = app()?;
        app.options.project = temp.path().join("missing");
        app.options.id = id.clone();
        app.options.record = Some(temp.path().join("review.json"));
        app.options.launch.choose(SessionMode::Auto);
        app.handle(Intent::Review(ReviewTarget::Working))?;
        assert_eq!(app.status(), Status::Reviewing);
        assert!(app.options.record.is_none());
        assert!(app.chat.pending_goal.is_none());
        assert_eq!(app.options.id, id);
        assert!(app.handle(Intent::Steer("next".into())).is_err());
        assert!(app.handle(Intent::Queue("next".into())).is_err());
        assert!(app.queue.is_empty());
        app.handle(Intent::Stop)?;
        assert_eq!(app.status(), Status::StoppingReview);
        assert!(app.worker.as_ref().is_some_and(|w| w.control.cancelled()));
        app.finish(Err("interrupted".into()));
        assert_eq!(app.status(), Status::Ready);
        assert_eq!(app.options.id, id);
        assert_eq!(app.options.launch.session_mode(), SessionMode::Auto);
    }
    Ok(())
}

#[test]
fn a_mode_change_waits_for_the_next_message() -> Result<(), Box<dyn std::error::Error>> {
    let mut app = app()?;
    app.handle(Intent::Mode(Some(SessionMode::Ask)))?;
    assert_eq!(app.mode_label(), "ask");
    // The running message keeps the options that it started with.
    let running = app.options.launch.clone();
    app.turn = Some(SessionMode::Ask);
    app.handle(Intent::Mode(Some(SessionMode::ReadOnly)))?;
    assert_eq!(app.mode_label(), "ask → read-only");
    assert_eq!(running.session_mode(), SessionMode::Ask);
    app.turn = None;
    assert_eq!(app.mode_label(), "read-only");
    app.handle(Intent::Mode(None))?;
    assert_eq!(app.mode_label(), "read-only");
    Ok(())
}

#[test]
fn auto_mode_needs_a_working_sandbox() -> Result<(), Box<dyn std::error::Error>> {
    let checked = |app: &mut App, result| -> Result<(), Box<dyn std::error::Error>> {
        let (tx, rx) = std::sync::mpsc::channel();
        app.sandbox = Sandbox::Checking(rx);
        assert!(!app.sandbox_checked());
        tx.send(result)?;
        assert!(app.sandbox_checked());
        Ok(())
    };
    let mut app = app()?;
    app.handle(Intent::Mode(Some(SessionMode::Ask)))?;
    let shown = app.chat.lines.len();
    checked(&mut app, Some(Fault::Bubblewrap))?;
    assert_eq!(app.mode_label(), "ask");
    assert_eq!(app.chat.lines.len(), shown + 1);
    checked(&mut app, None)?;
    assert_eq!(app.mode_label(), "auto");
    // Another choice replaces one that still waits.
    let (tx, rx) = std::sync::mpsc::channel();
    app.sandbox = Sandbox::Checking(rx);
    app.handle(Intent::Mode(Some(SessionMode::Plan)))?;
    let _ = tx.send(None);
    assert!(!app.sandbox_checked());
    assert_eq!(app.mode_label(), "plan");
    Ok(())
}

#[test]
fn a_plan_needs_a_proposal_before_approval() -> Result<(), Box<dyn std::error::Error>> {
    let mut app = app()?;
    for plan in [PlanState::None, PlanState::Drafting] {
        app.plan = plan;
        assert_eq!(
            app.handle(Intent::ApprovePlan),
            Err("no_pending_plan".into())
        );
    }
    app.handle(Intent::Plan(None))?;
    assert_eq!(app.options.launch.session_mode(), SessionMode::Plan);
    assert!(app.worker.is_none());
    Ok(())
}

#[test]
fn clipboard_is_explicit_and_never_read_for_text_only_profiles()
-> Result<(), Box<dyn std::error::Error>> {
    let mut app = app()?;
    app.attach(|| ievolve_runtime::Picture::rgba(1, 1, vec![255; 4]).map_err(|e| e.code))?;
    assert_eq!(app.status(), Status::Attached);
    app.handle(Intent::ClearDraft)?;
    assert_eq!(app.status(), Status::Ready);
    app.options.selection = Some(select("qwen3:1.7b", None)?);
    assert_eq!(
        app.attach(|| panic!("must not access clipboard")),
        Err("images_unsupported".into())
    );
    Ok(())
}
#[test]
fn late_steering_precedes_the_fifo_and_questions_restore_the_draft()
-> Result<(), Box<dyn std::error::Error>> {
    let mut app = app()?;
    let control = ievolve_runtime::Control::default();
    control.steer("late".into());
    app.handle(Intent::Queue("one".into()))?;
    app.handle(Intent::Queue("two".into()))?;
    assert_eq!(
        app.next_goal(&control, Ok(())),
        Some(Submission {
            text: "late".into(),
            pasted: true
        })
    );
    assert_eq!(app.next_goal(&control, Ok(())), Some("one".into()));
    assert_eq!(app.next_goal(&control, Ok(())), Some("two".into()));
    app.input.text = "草稿".into();
    app.input.cursor = "草".len();
    app.input.pasted = true;
    let (reply, rx) = std::sync::mpsc::channel();
    app.prompt = Some(Prompt {
        decision: None,
        reply,
        approval: false,
        saved: std::mem::take(&mut app.input),
    });
    assert_eq!(app.status(), Status::Question);
    app.handle(Intent::Answer("yes".into()))?;
    assert_eq!(rx.recv()?, "yes");
    assert!(app.input.pasted && app.input.text == "草稿" && app.input.cursor == "草".len());
    Ok(())
}

#[test]
fn language_switch_keeps_drafts_and_never_answers_an_approval()
-> Result<(), Box<dyn std::error::Error>> {
    use event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
    let mut app = app()?;
    app.handle(Intent::Language(Some(Language::Chinese)))?;
    assert_eq!(app.options.display.language, Language::Chinese);
    app.handle(Intent::Language(None))?;
    assert_eq!(app.options.display.language, Language::English);
    assert!(app.worker.is_none() && app.chat.lines.is_empty() && app.options.id.is_none());
    app.input.text = "你好 test".into();
    app.input.cursor = "你好".len();
    let (reply, rx) = std::sync::mpsc::channel();
    app.prompt = Some(Prompt {
        approval: true,
        decision: Some(decision::Decision::new(None, Default::default())),
        reply,
        saved: std::mem::take(&mut app.input),
    });
    app.input.text = "ye".into();
    app.input.cursor = 2;
    let mut key = KeyEvent::from(KeyCode::F(4));
    assert!(app.language_shortcut(key));
    key.kind = KeyEventKind::Repeat;
    assert!(!app.language_shortcut(key));
    key.kind = KeyEventKind::Release;
    assert!(!app.language_shortcut(key));
    assert!(!app.language_shortcut(KeyEvent::new(KeyCode::F(4), KeyModifiers::ALT)));
    assert_eq!(app.options.display.language, Language::Chinese);
    assert_eq!(app.status(), Status::Approval);
    assert!(rx.try_recv().is_err() && app.input.text == "ye" && app.input.cursor == 2);
    assert!(!app.accepts_key(KeyCode::Enter.into()));
    app.handle(Intent::Answer("no".into()))?;
    assert_eq!(rx.recv()?, "no");
    assert_eq!(app.input.text, "你好 test");
    assert_eq!(app.input.cursor, "你好".len());
    Ok(())
}

#[test]
fn unreadable_approval_never_grants_permission() -> Result<(), Box<dyn std::error::Error>> {
    let mut app = app()?;
    let (reply, rx) = std::sync::mpsc::channel();
    app.prompt = Some(Prompt {
        approval: true,
        decision: Some(decision::Decision::new(None, Default::default())),
        reply,
        saved: Editor::default(),
    });
    for ch in "yes".chars() {
        assert!(!app.accepts_key(crossterm::event::KeyCode::Char(ch).into()));
    }
    assert!(!app.accepts_key(crossterm::event::KeyCode::Enter.into()));
    assert!(app.accepts_key(crossterm::event::KeyCode::Esc.into()));
    app.handle(Intent::Answer("yes".into()))?;
    assert!(rx.try_recv().is_err() && app.prompt.is_some());
    app.handle(Intent::Answer("no".into()))?;
    assert_eq!(rx.recv()?, "no");
    Ok(())
}
#[test]
fn a_page_takes_its_keys_and_leaves_the_task_alone() -> Result<(), Box<dyn std::error::Error>> {
    use event::{KeyCode, KeyModifiers};
    let mut app = app()?;
    app.input.text = "draft".into();
    let esc = KeyCode::Esc.into();
    assert!(!app.page_key(esc));
    app.page = Some(Page::Transcript);
    // The draft stays usable below the transcript.
    assert!(!app.page_key(KeyCode::Char('x').into()));
    assert!(app.page_key(esc) && app.page.is_none());
    app.handle(Intent::Changes)?;
    assert!(app.page_key(KeyCode::Char('x').into()) && app.page_key(KeyCode::Enter.into()));
    assert!(app.page.is_some());
    assert!(app.page_key(KeyCode::Char('q').into()) && app.page.is_none());
    // Closing the page is all that Ctrl+C does here.
    app.handle(Intent::Changes)?;
    let interrupt = event::KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert!(app.page_key(interrupt) && app.page.is_none() && app.again.is_none());
    assert_eq!(app.input.text, "draft");
    assert!(app.chat.lines.is_empty());
    Ok(())
}

fn sent(texts: &[&str]) -> Vec<ievolve_runtime::Submission> {
    let sent = |text: &&str| ievolve_runtime::Submission {
        text: (*text).into(),
        pasted: false,
    };
    texts.iter().map(sent).collect()
}

fn press(app: &mut App, code: event::KeyCode) -> Result<Intent, String> {
    let key = event::KeyEvent::from(code);
    if app.list_key(key) {
        return Ok(Intent::None);
    }
    let intent = app
        .input
        .key_with_skills(key, app.worker.is_some(), false, false, false, |_| false);
    match intent {
        intent @ (Intent::Previous | Intent::Next | Intent::Search) => {
            app.handle(intent)?;
            Ok(Intent::None)
        }
        other => Ok(other),
    }
}

#[test]
fn earlier_messages_return_without_losing_the_draft() -> Result<(), Box<dyn std::error::Error>> {
    use event::KeyCode::{Char, Down, Enter, Esc, Up};
    let mut app = app()?;
    for entry in sent(&["fix the cart", "add a test\nfor 空购物车", "/plan next"]) {
        app.recall.add(entry.text, entry.pasted);
    }
    app.input.set("draft 草稿".into(), false);
    press(&mut app, Up)?;
    // A recalled command is only text until Enter.
    assert_eq!(app.input.text, "/plan next");
    assert!(app.list().is_none());
    press(&mut app, Up)?;
    assert_eq!(app.input.text, "add a test\nfor 空购物车");
    // The cursor moves inside a longer message first.
    press(&mut app, Up)?;
    assert_eq!(app.input.text, "add a test\nfor 空购物车");
    press(&mut app, Up)?;
    press(&mut app, Up)?;
    assert_eq!(app.input.text, "fix the cart");
    for expected in ["add a test\nfor 空购物车", "/plan next", "draft 草稿"] {
        press(&mut app, Down)?;
        assert_eq!(app.input.text, expected);
    }
    // A changed message is a new draft.
    press(&mut app, Up)?;
    press(&mut app, Char('!'))?;
    press(&mut app, Up)?;
    assert_eq!(app.input.text, "/plan next");
    press(&mut app, Down)?;
    assert_eq!(app.input.text, "/plan next!");

    // Saved messages can arrive after the first new one.
    app.recall = Recall::loaded(sent(&["saved", START_PLAN, " ", "newer"]));
    app.recall.add("fix the cart".into(), false);
    app.recall.add("add a test\nfor 空购物车".into(), false);
    app.input.set(String::new(), false);
    press(&mut app, Up)?;
    app.input.cursor = 0;
    press(&mut app, Up)?;
    press(&mut app, Up)?;
    assert_eq!(app.input.text, "newer");
    press(&mut app, Up)?;
    press(&mut app, Up)?;
    assert_eq!(app.input.text, "saved");
    app.input.set("/plan next!".into(), false);

    let search = |app: &mut App, text: &str| -> Result<(), String> {
        app.handle(Intent::Search)?;
        assert!(app.input.text.is_empty());
        for c in text.chars() {
            press(app, Char(c))?;
        }
        Ok(())
    };
    search(&mut app, "CART fix")?;
    let list = app.list().ok_or("no list")?;
    assert_eq!(list.rows, ["fix the cart"]);
    press(&mut app, Esc)?;
    assert_eq!(app.input.text, "/plan next!");
    search(&mut app, "购物")?;
    assert_eq!(press(&mut app, Enter)?, Intent::None);
    assert_eq!(app.input.text, "add a test\nfor 空购物车");
    assert!(app.recall.searching().is_none() && app.worker.is_none());
    // Without a result, the search stays open.
    search(&mut app, "nothing")?;
    press(&mut app, Enter)?;
    assert_eq!(app.input.text, "nothing");
    app.recall.cancel_search(&mut app.input);
    assert_eq!(app.input.text, "add a test\nfor 空购物车");
    Ok(())
}

#[test]
fn a_reference_completes_a_project_file() -> Result<(), Box<dyn std::error::Error>> {
    use event::KeyCode::{Backspace, Char, Down, Enter, Esc, Tab};
    let mut app = app()?;
    app.files = Files::sample(&["src/cart.js", "src/购物 车.js", "cart.test.js", "docs/a.md"]);
    let write = |app: &mut App, text: &str| -> Result<(), String> {
        app.input.set(String::new(), false);
        for c in text.chars() {
            assert_eq!(press(app, Char(c))?, Intent::None);
        }
        Ok(())
    };
    let rows = |app: &App| app.list().map(|list| list.rows).unwrap_or_default();
    write(&mut app, "看@cart")?;
    assert_eq!(rows(&app), ["src/cart.js", "cart.test.js"]);
    press(&mut app, Down)?;
    assert_eq!(press(&mut app, Enter)?, Intent::None);
    assert_eq!(app.input.text, "看 @cart.test.js ");
    assert!(app.list().is_none());
    write(&mut app, "fix @SRC\\购")?;
    press(&mut app, Tab)?;
    assert_eq!(app.input.text, "fix \"src/购物 车.js\" ");
    // Esc closes the list, and Enter then sends the text as it is.
    write(&mut app, "@ca")?;
    press(&mut app, Esc)?;
    assert!(app.list().is_none());
    assert_eq!(press(&mut app, Enter)?, Intent::Send("@ca".into()));
    for text in ["me@cart", "@nothing", "@cart now"] {
        write(&mut app, text)?;
        assert!(app.list().is_none(), "{text}");
        assert_eq!(press(&mut app, Enter)?, Intent::Send(text.into()));
    }
    // A complete path needs no second Enter.
    write(&mut app, "@docs/a.mdx")?;
    press(&mut app, Backspace)?;
    write(&mut app, "@docs/a.md")?;
    let intent = press(&mut app, Enter)?;
    assert_eq!(intent, Intent::Send("@docs/a.md".into()));
    // An approval never shows a list or takes its keys.
    write(&mut app, "@ca")?;
    let (reply, _rx) = std::sync::mpsc::channel();
    app.prompt = Some(Prompt {
        approval: true,
        decision: None,
        reply,
        saved: Editor::default(),
    });
    assert!(app.list().is_none() && !app.list_key(Enter.into()));
    let newline = event::KeyEvent::new(Enter, event::KeyModifiers::SHIFT);
    assert!(!app.accepts_key(newline));
    Ok(())
}

#[test]
fn leaving_takes_two_presses_of_the_same_key() -> Result<(), Box<dyn std::error::Error>> {
    use std::time::Duration;
    let mut app = app()?;
    let now = Instant::now();
    let later = |ms| now + Duration::from_millis(ms);
    app.input.set("draft".into(), false);
    assert!(!app.interrupt(now) && app.input.text.is_empty());
    // Clearing the draft does not count as the first press.
    assert!(!app.interrupt(later(10)) && app.hint().is_some());
    assert!(!app.repeated(Again::Leave, later(20)));
    assert!(!app.interrupt(later(30)));
    assert!(!app.expire(later(1000)) && app.expire(later(2100)));
    assert!(app.hint().is_none());
    assert!(!app.interrupt(later(2200)) && app.interrupt(later(2300)));
    // A running task stops first. Its end needs no key.
    let mut app = self::app()?;
    app.options.id = Some("current".into());
    app.worker = Some(Worker::scripted());
    app.input.text = "next".into();
    assert!(!app.interrupt(now));
    assert_eq!(app.status(), Status::Stopping);
    assert_eq!(app.input.text, "next");
    assert!(!app.interrupt(later(1)) && app.input.text.is_empty());
    // It can also hang.
    assert!(!app.interrupt(later(2)) && app.interrupt(later(3)));
    app.worker = None;
    app.watch = true;
    assert!(!app.interrupt(later(5000)) && app.interrupt(later(5001)));
    Ok(())
}

#[test]
fn a_paste_only_changes_the_draft() -> Result<(), Box<dyn std::error::Error>> {
    let mut app = app()?;
    app.paste("one\r\n\ttwo\r\u{1b}[31mthree");
    assert_eq!(app.input.text, "one\n\ttwo\n[31mthree");
    assert!(app.input.pasted && app.worker.is_none());
    app.input.set(String::new(), false);
    app.paste("/memory delete 5\n");
    let intent = press(&mut app, event::KeyCode::Enter)?;
    assert_eq!(intent, Intent::Invalid);
    Ok(())
}

#[test]
fn restored_queue_never_steals_drafts_or_answers_a_prompt() -> Result<(), Box<dyn std::error::Error>>
{
    use event::KeyCode;
    let mut app = app()?;
    app.queue.push_back("retained".into());
    app.input.text = "draft".into();
    assert!(!app.restored_queue_key(KeyCode::Tab.into())?);
    assert!(!app.restored_queue_key(KeyCode::Esc.into())?);
    app.input.text.clear();
    let (reply, rx) = std::sync::mpsc::channel();
    app.prompt = Some(Prompt {
        approval: true,
        decision: None,
        reply,
        saved: Editor::default(),
    });
    assert!(!app.restored_queue_key(KeyCode::Tab.into())?);
    assert!(!app.restored_queue_key(KeyCode::Enter.into())?);
    assert!(rx.try_recv().is_err());
    app.prompt = None;
    assert_eq!(app.queue.len(), 1);
    assert!(app.restored_queue_key(KeyCode::Esc.into())?);
    assert!(app.queue.is_empty());
    Ok(())
}

#[test]
fn cancellation_never_leaks_a_late_submission_into_the_next_run()
-> Result<(), Box<dyn std::error::Error>> {
    let mut app = app()?;
    let control = ievolve_runtime::Control::default();
    control.cancel();
    app.queue.push_back("late".into());
    assert!(app.next_goal(&control, Ok(())).is_none());
    assert!(
        app.next_goal(&ievolve_runtime::Control::default(), Ok(()))
            .is_none()
    );
    Ok(())
}

#[test]
fn an_unavailable_model_stops_queued_and_in_flight_messages()
-> Result<(), Box<dyn std::error::Error>> {
    for code in ["model_unavailable", "ollama_unavailable", "model_not_found"] {
        let mut app = app()?;
        let control = ievolve_runtime::Control::default();
        control.steer("follow up".into());
        app.queue.push_back("queued".into());
        assert_eq!(app.next_goal(&control, Err(code.into())), None);
        assert!(app.queue.is_empty());
        assert!(control.take_pending().is_empty());
        assert!(
            app.chat
                .lines
                .iter()
                .filter_map(history::Entry::as_line)
                .collect::<Vec<_>>()
                .join("")
                .contains(code)
        );
        assert!(
            app.chat
                .lines
                .iter()
                .filter_map(history::Entry::as_line)
                .collect::<Vec<_>>()
                .join("")
                .contains("Stopped")
        );
    }
    Ok(())
}

#[test]
fn model_listing_and_invalid_changes_never_replace_the_selected_model()
-> Result<(), Box<dyn std::error::Error>> {
    let mut app = app()?;
    assert_eq!(app.options.selection, Some(Selection::default()));
    app.handle(Intent::Models)?;
    let list = app
        .chat
        .lines
        .iter()
        .filter_map(history::Entry::as_line)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(PROFILES.iter().all(|p| list.contains(p.name)));
    assert!(list.contains("search_replace"));
    assert!(list.contains("images"));
    assert!(list.contains("tools"));
    assert!(
        app.handle(Intent::Model("qwen3:1.7b".into(), Some("medium".into())))
            .is_err()
    );
    assert_eq!(app.options.selection, Some(Selection::default()));
    app.watch = true;
    assert!(
        app.handle(Intent::Model("qwen3:1.7b".into(), None))
            .is_err()
    );
    assert_eq!(app.options.selection, Some(Selection::default()));
    app.watch = false;
    app.handle(Intent::Model("qwen3:1.7b".into(), None))?;
    assert_eq!(app.options.selection, Some(select("qwen3:1.7b", None)?));
    Ok(())
}

/// Shows a long scripted task in the terminal that runs this test. Allow the
/// edit, change the window size, open F3 and scroll back. Ctrl+C ends it, or
/// makes it panic if `IEVOLVE_TRIAL_PANIC` is set.
/// `docs/experiments/terminal-history.md` lists what to look for.
#[test]
#[ignore = "needs a person or a script at the terminal"]
fn a_long_task_in_the_history_of_this_terminal() -> Result<(), Box<dyn std::error::Error>> {
    use crate::terminal::Surface;
    let mut app = app()?;
    app.options.display.screen = crate::Screen::Scrollback;
    let mut surface = Surface::open(app.screen_choice())?;
    assert!(surface.inline(), "this terminal needs full screen");
    app.chat.pending_goal = Some("Count to 2000 数到两千".into());
    app.worker = Some(Worker::scripted());
    let result = app.screen(&mut surface);
    // The panic handler has to clean up while the pane is still visible.
    assert!(std::env::var_os("IEVOLVE_TRIAL_PANIC").is_none(), "stopped");
    surface.close()?;
    result?;
    println!("closed");
    Ok(())
}
