use super::editing::Again;
use super::events::interrupts_intro;
use super::*;
use crate::list::{Kind, Row};
use crate::{DisplayOptions, Language, command::Intent, history};
use crossterm::event::Event;
use ievolve_runtime::{ApprovalReply, LaunchOptions, PROFILES, select};
use std::sync::mpsc::Sender;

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
        app.options.selection = Some(ievolve_runtime::select("qwen3:1.7b", None)?);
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
        app.sandbox = Sandbox::Checking(rx, modes::Next::Command);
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
    app.sandbox = Sandbox::Checking(rx, modes::Next::Command);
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
    let asked = Asked::Question(Question::new(vec![]), reply);
    app.prompt = Some(Prompt::new(asked, std::mem::take(&mut app.input)));
    assert_eq!(app.status(), Status::Question);
    for key in "yes".chars().map(event::KeyCode::Char) {
        assert!(app.prompt_key(key.into())?);
    }
    app.prompt_key(event::KeyCode::Enter.into())?;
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
    app.prompt = Some(approval(reply, false, std::mem::take(&mut app.input)));
    let mut key = KeyEvent::from(KeyCode::F(4));
    assert!(app.language_shortcut(key));
    key.kind = KeyEventKind::Repeat;
    assert!(!app.language_shortcut(key));
    key.kind = KeyEventKind::Release;
    assert!(!app.language_shortcut(key));
    assert!(!app.language_shortcut(KeyEvent::new(KeyCode::F(4), KeyModifiers::ALT)));
    assert_eq!(app.options.display.language, Language::Chinese);
    assert_eq!(app.status(), Status::Approval);
    assert!(rx.try_recv().is_err());
    assert!(!app.accepts_key(KeyCode::Enter.into()));
    app.decide(ApprovalReply::Refuse(None))?;
    assert_eq!(rx.recv()?, ApprovalReply::Refuse(None));
    assert_eq!(app.input.text, "你好 test");
    assert_eq!(app.input.cursor, "你好".len());
    Ok(())
}

#[test]
fn unreadable_approval_never_grants_permission() -> Result<(), Box<dyn std::error::Error>> {
    let mut app = app()?;
    let (reply, rx) = std::sync::mpsc::channel();
    app.prompt = Some(approval(reply, true, Editor::default()));
    for ch in "y1a".chars() {
        assert!(!app.accepts_key(crossterm::event::KeyCode::Char(ch).into()));
    }
    assert!(!app.accepts_key(crossterm::event::KeyCode::Enter.into()));
    assert!(app.accepts_key(crossterm::event::KeyCode::Esc.into()));
    for reply in [ApprovalReply::Once, ApprovalReply::Session] {
        app.decide(reply)?;
        assert!(rx.try_recv().is_err() && app.prompt.is_some());
    }
    app.decide(ApprovalReply::Refuse(None))?;
    assert_eq!(rx.recv()?, ApprovalReply::Refuse(None));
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

fn approval(reply: Sender<ApprovalReply>, session: bool, saved: Editor) -> Prompt {
    let decision = crate::decision::Decision::new(None, Default::default(), session);
    Prompt::new(Asked::Approval(Box::new(decision), reply), saved)
}

/// Open an approval that is on the screen and accepts keys.
fn ask(app: &mut App, session: bool) -> std::sync::mpsc::Receiver<ApprovalReply> {
    let (reply, rx) = std::sync::mpsc::channel();
    let prompt = approval(reply, session, std::mem::take(&mut app.input));
    if let Some(decision) = prompt.decision() {
        decision.readable.set(true);
    }
    app.prompt = Some(prompt);
    settle(app);
    rx
}

/// Show the open choice and let the keyboard rest.
fn settle(app: &App) {
    let now = Instant::now();
    if let Some(gate) = app.gate() {
        gate.drawn(now);
        assert!(gate.rest(now + std::time::Duration::from_secs(1)));
    }
}

#[test]
fn each_choice_sends_its_reply_and_returns_the_draft() -> Result<(), Box<dyn std::error::Error>> {
    use ApprovalReply::*;
    use event::KeyCode::{Char, Down, Enter, Esc, Tab, Up};
    let mut app = app()?;
    app.input.set("draft 草稿".into(), false);
    for (session, keys, expected) in [
        (true, vec![Enter], Once),
        (true, vec![Char('y')], Once),
        (true, vec![Char('1')], Once),
        (true, vec![Char('a')], Session),
        (true, vec![Down, Enter], Session),
        (true, vec![Char('n')], Refuse(None)),
        (true, vec![Char('3')], Refuse(None)),
        (true, vec![Up, Enter], Stop),
        (true, vec![Esc], Stop),
        // Enter alone refuses what always needs a decision.
        (false, vec![Enter], Refuse(None)),
        (false, vec![Char('2')], Refuse(None)),
        (
            false,
            vec![Char('a'), Char('4'), Char('x'), Up, Enter],
            Once,
        ),
        (false, vec![Char('3')], Stop),
        (false, vec![Tab, Enter], Refuse(None)),
        (
            false,
            vec![Tab, Char('不'), Char('y'), Enter],
            Refuse(Some("不y".into())),
        ),
        // Esc leaves the reason first.
        (true, vec![Tab, Char('x'), Esc, Char('y')], Once),
    ] {
        let rx = ask(&mut app, session);
        assert_eq!(app.status(), Status::Approval);
        let last = keys.len() - 1;
        for (i, key) in keys.iter().enumerate() {
            assert!(rx.try_recv().is_err());
            assert!(!app.discards((*key).into(), Instant::now()));
            assert!(app.prompt_key((*key).into())?);
            assert_eq!(app.prompt.is_some(), i < last, "{keys:?}");
        }
        assert_eq!(rx.try_recv()?, expected, "{keys:?}");
        assert_eq!(app.input.text, "draft 草稿");
    }
    Ok(())
}

#[test]
fn early_keys_and_pastes_never_decide() -> Result<(), Box<dyn std::error::Error>> {
    use event::{
        KeyCode::{Char, Enter, Esc},
        KeyEvent, KeyEventKind, KeyModifiers,
    };
    use std::time::Duration;
    let mut app = app()?;
    let rx = ask(&mut app, true);
    let now = Instant::now();
    let gate = |app: &App, now| {
        if let Some(gate) = app.gate() {
            gate.close();
            gate.drawn(now);
        }
    };
    gate(&app, now);
    let late = now + Duration::from_secs(5);
    for key in [Enter, Char('y'), Char('1'), Esc] {
        assert!(app.discards(key.into(), late));
    }
    // Stopping always works.
    let stop = KeyEvent::new(Char('c'), KeyModifiers::CONTROL);
    assert!(!app.discards(stop, late) && !app.prompt_key(stop)?);
    let at = late + Duration::from_millis(500);
    assert!(app.gate().is_some_and(|gate| gate.rest(at)));
    assert!(!app.discards(Enter.into(), at));
    // A held key repeats. Only a new press decides.
    let held = KeyEvent::new_with_kind(Char('y'), KeyModifiers::NONE, KeyEventKind::Repeat);
    assert!(app.prompt_key(held)? && rx.try_recv().is_err());
    app.paste("y");
    assert!(app.prompt.is_some() && rx.try_recv().is_err());
    Ok(())
}

#[test]
fn a_pasted_reason_waits_for_enter() -> Result<(), Box<dyn std::error::Error>> {
    use event::KeyCode::{Enter, Tab};
    let mut app = app()?;
    let rx = ask(&mut app, true);
    // It is nothing before the user chose to write.
    app.paste_words("yes\r");
    assert!(app.input.text.is_empty());
    app.prompt_key(Tab.into())?;
    app.paste_words("use another way\r");
    assert_eq!(app.input.text, "use another way");
    assert!(rx.try_recv().is_err());
    app.prompt_key(Enter.into())?;
    let reason = Some("use another way".into());
    assert_eq!(rx.try_recv()?, ApprovalReply::Refuse(reason));
    Ok(())
}

#[test]
fn a_question_takes_an_option_or_other_text() -> Result<(), Box<dyn std::error::Error>> {
    use event::KeyCode::{Char, Down, Enter, Esc, Up};
    let mut app = app()?;
    app.input.set("draft".into(), false);
    let options = || vec!["cents".to_owned(), "yes".to_owned()];
    for (options, keys, expected) in [
        (options(), vec![Enter], "cents"),
        (options(), vec![Char('2')], "yes"),
        (options(), vec![Char('9'), Down, Enter], "yes"),
        (options(), vec![Up, Enter, Enter, Char('é'), Enter], "é"),
        (options(), vec![Char('3'), Char('2'), Enter], "2"),
        (options(), vec![Char('n'), Char('o'), Enter], "no"),
        (options(), vec![Char('x'), Esc, Enter], "cents"),
        (
            vec![],
            vec![Enter, Char(' '), Enter, Char('1'), Enter],
            " 1",
        ),
    ] {
        let (reply, rx) = std::sync::mpsc::channel();
        let asked = Asked::Question(Question::new(options), reply);
        app.prompt = Some(Prompt::new(asked, std::mem::take(&mut app.input)));
        settle(&app);
        assert_eq!(app.status(), Status::Question);
        for key in keys {
            assert!(rx.try_recv().is_err() && app.prompt_key(key.into())?);
        }
        assert_eq!(rx.try_recv()?, expected);
        assert_eq!(app.input.text, "draft");
    }
    Ok(())
}

#[test]
fn a_finished_plan_offers_three_ways_on() -> Result<(), Box<dyn std::error::Error>> {
    use event::KeyCode::{Char, Enter, Esc};
    let mut app = app()?;
    app.options.launch.choose(SessionMode::Plan);
    app.plan = PlanState::Proposed("1. Fix the cart".into());
    app.input.set("later".into(), false);
    app.handle(Intent::ApprovePlan)?;
    // The plan is on the screen again, and the safer way is selected.
    assert!(!app.chat.lines.is_empty());
    let list = app.list().ok_or("no list")?;
    assert_eq!(
        (list.kind, list.rows.len(), list.selected),
        (Kind::Ask("Start work on this plan?"), 3, 1)
    );
    assert!(!list.ready && app.discards(Enter.into(), Instant::now()));
    settle(&app);
    // Letters stay out of the draft while the choice is open.
    assert!(app.list_key(Char('x').into()));
    assert!(app.list_key(Esc.into()) && app.picker.is_none());
    assert_eq!(app.options.launch.session_mode(), SessionMode::Plan);
    assert_eq!(app.input.text, "later");
    // Without a sandbox, the plan waits for another choice.
    app.sandbox = Sandbox::Checking(
        {
            let (tx, rx) = std::sync::mpsc::channel();
            tx.send(Some(Fault::Python))?;
            rx
        },
        modes::Next::Plan,
    );
    assert!(app.sandbox_checked() && app.worker.is_none());
    assert_eq!(app.list().map(|list| list.selected), Some(1));
    assert_eq!(app.options.launch.session_mode(), SessionMode::Plan);
    Ok(())
}

#[test]
fn going_through_the_modes_skips_auto_without_a_sandbox() -> Result<(), Box<dyn std::error::Error>>
{
    use SessionMode::*;
    let mut app = app()?;
    app.options.launch.choose(Ask);
    app.sandbox = Sandbox::Ready;
    for expected in [Auto, Plan, ReadOnly, Ask] {
        app.handle(Intent::NextMode)?;
        assert_eq!(app.options.launch.session_mode(), expected);
    }
    let checking = |fault: Option<Fault>| {
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = tx.send(fault);
        Sandbox::Checking(rx, modes::Next::Mode)
    };
    app.sandbox = checking(None);
    assert!(app.hint().is_some());
    // The next press does not wait for the check.
    app.handle(Intent::NextMode)?;
    assert_eq!(app.options.launch.session_mode(), Plan);
    assert!(app.hint().is_none() && app.chat.lines.is_empty());
    app.options.launch.choose(Ask);
    app.sandbox = checking(Some(Fault::Windows));
    assert!(app.sandbox_checked());
    assert_eq!(app.options.launch.session_mode(), Plan);
    assert_eq!(app.chat.lines.len(), 1);
    // The reason is given once.
    app.options.launch.choose(Ask);
    app.handle(Intent::NextMode)?;
    assert_eq!(app.options.launch.session_mode(), Plan);
    assert_eq!(app.chat.lines.len(), 1);
    Ok(())
}

#[test]
fn models_modes_and_keys_come_as_lists() -> Result<(), Box<dyn std::error::Error>> {
    use event::KeyCode::{Char, Down, Enter, Esc, Up};
    let mut app = app()?;
    let kind = |app: &App| app.list().map(|list| list.kind);
    app.handle(Intent::Models)?;
    let list = app.list().ok_or("no list")?;
    let current = app.options.selection.clone().ok_or("no model")?;
    assert_eq!(list.rows[list.selected].text, current.model);
    assert!(app.list_key(Enter.into()));
    let list = app.list().ok_or("no list")?;
    assert_eq!(list.kind, Kind::Efforts);
    assert_eq!(list.rows[list.selected].text, current.effort);
    // This project has no permission for the cloud, so nothing changes.
    app.list_key(Up.into());
    app.list_key(Enter.into());
    assert!(app.list().is_none() && app.options.selection == Some(current));
    assert_eq!(app.chat.lines.len(), 1);
    // A local model has one effort and needs no second list.
    app.handle(Intent::Models)?;
    let local = PROFILES.len() - 1;
    while app.list().is_some_and(|list| list.selected != local) {
        app.list_key(Down.into());
    }
    app.list_key(Enter.into());
    assert!(app.list().is_none());
    assert_eq!(app.options.selection, Some(select("qwen3:1.7b", None)?));
    app.handle(Intent::Mode(None))?;
    assert_eq!(kind(&app), Some(Kind::Modes));
    let before = app.options.launch.session_mode();
    app.list_key(Down.into());
    app.list_key(Esc.into());
    assert!(kind(&app).is_none() && app.options.launch.session_mode() == before);
    // The keys close when the user goes on typing.
    app.handle(Intent::Shortcuts)?;
    assert_eq!(kind(&app), Some(Kind::Shortcuts));
    assert!(app.list_key(Down.into()) && kind(&app).is_some());
    assert!(!app.list_key(Char('x').into()) && kind(&app).is_none());
    // Somebody who watches cannot choose anything.
    app.watch = true;
    assert_eq!(app.handle(Intent::Models), Err("session_busy".into()));
    assert!(app.list().is_none());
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
        .key_with_skills(key, app.worker.is_some(), false, false, |_| false);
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
    assert_eq!(list.rows, [Row::from("fix the cart".to_owned())]);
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
    let rows = |app: &App| {
        let rows = app.list().map(|list| list.rows).unwrap_or_default();
        rows.into_iter().map(|row| row.text).collect::<Vec<_>>()
    };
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
    app.prompt = Some(approval(reply, false, Editor::default()));
    assert!(app.list().is_none() && !app.list_key(Enter.into()));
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
    app.prompt = Some(approval(reply, false, Editor::default()));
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
    let list = app.list().ok_or("no list")?;
    let row = |p: &ievolve_runtime::ModelProfile| list.rows.iter().find(|row| row.text == p.name);
    for profile in PROFILES {
        let row = row(profile).ok_or("missing model")?;
        assert_eq!(row.about.contains("images"), profile.images);
        assert!(row.about.contains(&profile.context.to_string()));
    }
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
/// edit, change the window size, open F3 and scroll back. Ctrl+C twice ends it,
/// or makes it panic if `IEVOLVE_TRIAL_PANIC` is set.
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

#[test]
fn a_message_waits_until_openai_is_allowed_and_comes_back_if_it_is_not()
-> Result<(), Box<dyn std::error::Error>> {
    use event::KeyCode::{Char, Enter, Esc};
    let temp = tempfile::tempdir()?;
    // Without a permission for this project, nothing goes out.
    for leave in [Esc, Char('3')] {
        let mut app = app()?;
        app.options.project = temp.path().into();
        app.handle(Intent::Send("Fix the cart".into()))?;
        assert!(matches!(app.picker, Some(Picker::Ask(..))));
        assert!(app.worker.is_none() && app.options.id.is_none());
        // Pasted or early keys choose nothing.
        app.paste("1");
        assert!(app.discards(Enter.into(), Instant::now()));
        settle(&app);
        assert!(app.list_key(leave.into()));
        assert!(app.picker.is_none() && app.worker.is_none() && app.held.is_none());
        assert_eq!(app.input.text, "Fix the cart");
        assert!(!app.client.readiness(temp.path()).allowed);
    }
    Ok(())
}

#[test]
fn a_key_stays_out_of_the_draft_the_conversation_and_earlier_messages()
-> Result<(), Box<dyn std::error::Error>> {
    use event::KeyCode::{Backspace, Char, Enter, Esc, Up};
    let mut app = app()?;
    app.input.set("draft".into(), false);
    app.picker = Some(Picker::ask(choices::Ask::Provider { saved: false }));
    app.signing_in = true;
    settle(&app);
    assert!(app.list_key(Enter.into()));
    // Enter without a key starts nothing.
    assert!(app.list_key(Enter.into()));
    assert_eq!(app.waiting(), crate::keyboard::Waiting::Answer);
    app.paste("sk-secret\r\n");
    for key in [Char('/'), Char('?'), Up, Backspace] {
        assert!(app.list_key(key.into()));
    }
    let Some(Picker::Key(key)) = &app.picker else {
        return Err("no key entry".into());
    };
    assert_eq!(key.masked(), "••••••••••");
    let list = format!("{:?}{:?}", app.list(), app.input.text);
    assert!(!list.contains("secret") && list.contains("draft"));
    assert!(app.list_key(Esc.into()) && app.picker.is_none());
    assert_eq!(app.input.text, "draft");
    let lines: Vec<_> = app.chat.lines.iter().filter_map(Entry::as_line).collect();
    assert!(!lines.concat().contains("secret"));
    Ok(())
}

#[test]
fn a_new_session_forgets_the_old_one_but_keeps_the_settings()
-> Result<(), Box<dyn std::error::Error>> {
    let mut app = app()?;
    app.options.launch.choose(SessionMode::ReadOnly);
    app.options.id = Some("0123".into());
    app.chat.pending_goal = Some("Fix the cart".into());
    app.chat.apply(AgentEvent::Checkpoint { message: 1 });
    app.queue.push_back(Submission {
        text: "later".into(),
        pasted: false,
    });
    app.handle(Intent::Fresh(true))?;
    assert_eq!(app.request.take(), Some(session::Request::Fresh(true)));
    app.fresh();
    assert!(app.options.id.is_none() && app.queue.is_empty());
    assert_eq!(app.options.launch.session_mode(), SessionMode::ReadOnly);
    // The way back is all that remains.
    let lines: Vec<_> = app.chat.lines.iter().filter_map(Entry::as_line).collect();
    assert!(lines.len() == 1 && lines[0].contains("ievolve resume 0123"));
    Ok(())
}

#[test]
fn instructions_need_a_mode_that_writes_and_wait_for_a_task()
-> Result<(), Box<dyn std::error::Error>> {
    let mut app = app()?;
    for mode in [SessionMode::ReadOnly, SessionMode::Plan] {
        app.options.launch.choose(mode);
        assert_eq!(
            app.handle(Intent::Init),
            Err("init_needs_writes".to_owned())
        );
    }
    app.options.launch.choose(SessionMode::Auto);
    app.worker = Some(crate::worker::Worker::scripted());
    app.handle(Intent::Init)?;
    let queued = app.queue.pop_front().ok_or("nothing queued")?;
    assert!(internal(&queued.text) && !queued.pasted);
    assert_eq!(session::shown(&queued.text), "/init");
    Ok(())
}

#[test]
fn copying_takes_the_last_reply_only() -> Result<(), Box<dyn std::error::Error>> {
    let mut app = app()?;
    assert_eq!(app.handle(Intent::Copy), Err("no_reply".to_owned()));
    for event in [
        AgentEvent::Text("Earlier".into()),
        AgentEvent::Notice("loaded".into()),
        AgentEvent::Text("The cart ".into()),
        AgentEvent::Text("is fixed.\n".into()),
        AgentEvent::Notice("done".into()),
    ] {
        app.chat.apply(event);
    }
    assert_eq!(app.chat.last_reply().as_deref(), Some("The cart is fixed."));
    Ok(())
}

#[test]
fn help_and_status_answer_during_a_task() -> Result<(), Box<dyn std::error::Error>> {
    let mut app = app()?;
    app.worker = Some(crate::worker::Worker::scripted());
    app.handle(Intent::Help)?;
    let list = app.list().ok_or("no list")?;
    let row = |name: &str| list.rows.iter().find(|row| row.text == name);
    let model = row("/model").ok_or("no model")?;
    assert!(
        model
            .about
            .ends_with("while a task runs: stop the task first")
    );
    assert!(row("/exit /quit").is_some() && row("Ctrl+T").is_some());
    app.handle(Intent::Status)?;
    let lines: Vec<_> = app.chat.lines.iter().filter_map(Entry::as_line).collect();
    let status = lines.concat();
    for part in [
        "Session: not started",
        "Permissions: read-only",
        "Sandbox: required",
        "Checks: none",
    ] {
        assert!(status.contains(part), "{status}");
    }
    assert_eq!(app.handle(Intent::Busy), Err("task_running".to_owned()));
    Ok(())
}

#[test]
fn sandbox_inspection_is_localized_and_cannot_change_permissions()
-> Result<(), Box<dyn std::error::Error>> {
    use ievolve_runtime::{Assessment, SandboxStatus, ToolReadiness};
    let mut app = app()?;
    let launch = app.options.launch.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    app.sandbox = Sandbox::Inspecting(rx);
    app.handle(Intent::Sandbox)?;
    assert!(!app.sandbox_checked());
    assert_eq!(app.hint(), Some("Checking the sandbox…"));
    tx.send(SandboxStatus {
        assessment: Ok(Assessment {
            desktop_blocked: true,
            ssh_blocked: true,
            network_blocked: true,
            edit_allowed: true,
        }),
        tools: ToolReadiness::NeedsReview,
    })?;
    assert!(app.sandbox_checked());
    assert!(matches!(app.sandbox, Sandbox::Broken));
    let Some(Entry::Label { text, .. }) = app.chat.lines.last() else {
        return Err("missing report".into());
    };
    assert!(
        text.render(Language::English)
            .contains("Network blocked · passed")
    );
    assert!(text.render(Language::Chinese).contains("重新确认工具目录"));
    assert_eq!(app.options.launch, launch);

    let (tx, rx) = std::sync::mpsc::channel();
    app.sandbox = Sandbox::Inspecting(rx);
    drop(tx);
    assert!(app.sandbox_checked());
    assert!(matches!(app.sandbox, Sandbox::Broken));
    let Some(Entry::Label { text, .. }) = app.chat.lines.last() else {
        return Err("missing failure".into());
    };
    assert!(
        text.render(Language::Chinese)
            .contains("没有可确认的探测结果")
    );
    assert!(
        !text
            .render(Language::English)
            .contains("Network blocked · passed")
    );
    assert_eq!(app.options.launch, launch);

    let (tx, rx) = std::sync::mpsc::channel();
    app.sandbox = Sandbox::Checking(rx, modes::Next::Mode);
    app.handle(Intent::Sandbox)?;
    tx.send(None)?;
    assert!(app.sandbox_checked());
    assert_eq!(app.mode_label(), "auto");
    Ok(())
}
