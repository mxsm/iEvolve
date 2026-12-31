use super::*;
use crate::pane::{retry_context, retry_rows};
use crate::{
    history::timing,
    terminal::{present, present_frame},
};
use ratatui::{Terminal, backend::TestBackend, style::Color};
use std::io;

const ID: &str = "0123456789abcdef0123456789abcdef";
fn sample<'a>() -> View<'a> {
    View {
        project: "project",
        model: "gpt-6.1-terra · medium · OpenAI",
        session: Some(ID),
        mode: "ask",
        status: Status::Running,
        undo: None,
        decision: None,
        ready: true,
        motion: MotionFrame::default(),
        phase: ievolve_runtime::Phase::Working,
        streaming: false,
        lines: &[],
        input: "",
        cursor: 0,
        jobs: &[],
        queued: 0,
        images: true,
        attached: 1,
        list: None,
        hint: None,
        columns: None,
        display: Default::default(),
        scroll: 0,
        audit: false,
        changes: None,
        inline: false,
    }
}

fn commands(names: Vec<&'static str>, selected: usize) -> crate::list::List {
    crate::list::List::commands(
        &crate::composer::Menu { names, selected },
        false,
        crate::Language::English,
    )
}

#[test]
fn language_switch_groups_the_entire_approval_repaint() -> io::Result<()> {
    use crate::Language::{Chinese, English};
    use ratatui::{TerminalOptions, Viewport, backend::CrosstermBackend};
    for (previous, language) in [(English, Chinese), (Chinese, English), (Chinese, Chinese)] {
        let mut bytes = Vec::new();
        {
            let mut term = Terminal::with_options(
                CrosstermBackend::new(&mut bytes),
                TerminalOptions {
                    viewport: Viewport::Fixed(Rect::new(0, 0, 96, 26)),
                },
            )?;
            let mut view = sample();
            view.display.language = language;
            view.status = Status::Approval;
            let d = decided(None, Default::default());
            view.decision = Some(&d);
            present_frame(&mut term, previous, view)?;
        }
        let output = String::from_utf8(bytes).map_err(io::Error::other)?;
        #[cfg(windows)]
        if !crossterm::ansi_support::supports_ansi() {
            assert!(!output.contains("?2026"));
            continue;
        }
        assert!(output.contains("(y)") && output.contains("Enter"));
        if previous == language {
            assert!(!output.contains("?2026"));
        } else {
            assert!(output.starts_with("\x1b[?2026h\x1b[?25l"));
            assert!(output.ends_with("\x1b[?25h\x1b[?2026l"));
            assert_eq!(output.matches("?2026").count(), 2);
        }
    }
    Ok(())
}

#[test]
fn animated_repaints_restore_the_editor_and_watch_hides_it() -> io::Result<()> {
    let mut term = Terminal::new(TestBackend::new(96, 26)).map_err(io::Error::other)?;
    let mut position = None;
    for glyph in ["⠋", "⠙", "⠹"] {
        let mut view = sample();
        view.motion.spinner = Some(glyph);
        view.input = "中文";
        view.cursor = view.input.len();
        present(&mut term, view).map_err(io::Error::other)?;
        let backend = term.backend();
        assert!(backend.cursor_visible());
        let p = backend.cursor_position();
        assert_eq!(*position.get_or_insert(p), p);
        assert_eq!(backend.buffer()[(p.x - 2, p.y)].symbol(), "文");
    }
    present(
        &mut term,
        View {
            status: Status::Watch,
            ..sample()
        },
    )
    .map_err(io::Error::other)?;
    assert!(!term.backend().cursor_visible());
    Ok(())
}

#[test]
fn command_approval_keeps_scope_and_raw_details() -> io::Result<()> {
    use crate::decision::{Command, Decision};
    let parse = |s: &str| {
        Command::parse(&ievolve_core::AgentEvent::ApprovalRequested {
            request: s.into(),
            effects: vec![ievolve_core::Effect::Unknown],
        })
    };
    let mut d = decided(None, crate::decision::Details::new("raw request", &[]));
    d.command = parse(
        "run_check {\"command\":\"grep cart.js\"}\nAllow the download proxy for this command? example.org",
    );
    let show = |d: &Decision| {
        screen(
            96,
            26,
            View {
                status: Status::Approval,
                decision: Some(d),
                ..sample()
            },
        )
        .map(|x| x.0)
    };
    let text = show(&d)?;
    for part in [
        "grep cart.js",
        ievolve_core::CheckShell::native().name(),
        "Unknown impact",
        "example.org",
        "F2 Raw",
        "Run locally with your file and network access",
    ] {
        assert!(text.contains(part), "{text}");
    }
    d.toggle();
    assert!(show(&d)?.contains("raw request"));
    assert!(parse(r#"run_check {"command":"a","extra":true}"#).is_none());
    assert!(parse(r#"shell {"command":"a"}"#).is_none());
    let cmd = parse(r#"shell {"command":"a\nb","background":true}"#)
        .ok_or_else(|| io::Error::other("command"))?;
    assert!(cmd.background && cmd.text == r"a\nb");
    Ok(())
}

#[test]
fn completed_audit_is_expandable_without_hiding_failures() -> io::Result<()> {
    let lines = [
        Entry::User {
            message: 1,
            goal: Some("keep me".into()),
        },
        Entry::from("Review  escaped request"),
        Entry::from("Usage  123 in"),
        Entry::from("Error  check failed"),
    ];
    for audit in [true, false] {
        let (text, _) = screen(
            96,
            24,
            View {
                lines: &lines,
                audit,
                status: Status::Ready,
                ..sample()
            },
        )?;
        assert_eq!(text.contains("escaped request"), audit);
        assert_eq!(text.contains("123 in"), audit);
        assert!(text.contains("keep me") && text.contains("check failed"));
        assert!(text.contains("Ctrl+T"));
        assert_eq!(
            history_rows(&lines, 96, Default::default(), audit),
            if audit { 4 } else { 2 }
        );
    }
    Ok(())
}

#[test]
fn pack_actions_and_unproven_benefit_stay_visible_live_and_on_replay() -> io::Result<()> {
    use crate::Language::{Chinese, English};
    use crate::history::Transcript;
    let event: ievolve_core::AgentEvent = serde_json::from_value(serde_json::json!({"Pack": {
        "id": "compat",
        "version": 2,
        "content_sha": "a".repeat(64),
        "moment": "before_finish",
        "reason": "path",
        "action": "require_evidence",
        "result": "pending",
        "effect_claim": "unproven"
    }}))?;
    let mut live = Transcript::default();
    let mut replay = Transcript::default();
    live.apply_live(event.clone(), std::time::Instant::now());
    replay.apply(event);
    assert_eq!(live.lines, replay.lines);
    for language in [English, Chinese] {
        for audit in [false, true] {
            let mut view = sample();
            view.lines = &replay.lines;
            view.display.language = language;
            view.audit = audit;
            view.status = Status::Ready;
            let (text, _) = screen(80, 24, view)?;
            for part in [
                language.text("Pack  compat v2", "能力包  compat v2"),
                language.text("Benefit unproven", "效果尚未证实"),
                "before_finish",
                language.text("reason path", "原因 path"),
                "require_evidence → pending",
            ] {
                assert!(text.contains(part), "{part}\n{text}");
            }
        }
    }
    Ok(())
}

#[test]
fn history_and_audit_follow_the_language_without_rewriting_payloads() -> io::Result<()> {
    use crate::Language::{Chinese, English};
    use ievolve_core::{AgentEvent::*, Effect};
    let mut chat = crate::history::Transcript::default();
    chat.apply(Checkpoint { message: 4 });
    chat.apply(Rewound { message: 4 });
    chat.pending_goal = Some("User  Effects".into());
    for event in [
        Checkpoint { message: 4 },
        MemoryLoaded {
            run: 7,
            entries: vec![2, 3],
        },
        MemoryCited {
            run: 7,
            entries: vec![3],
        },
        Text("Assistant  Effects".into()),
        Notice("Notice  Effects".into()),
        ApprovalRequested {
            request: "run\nEffects  original".into(),
            effects: vec![Effect::Unknown],
        },
        Usage {
            tokens: ievolve_core::Usage {
                input: 7,
                output: 3,
                ..Default::default()
            },
            usd_micros: Some(42),
        },
        Unknown {
            protocol: "test".into(),
            payload: String::new(),
        },
    ] {
        chat.apply(event);
    }
    chat.push_localized("Commands", "Run /model".into(), "运行 /model".into());
    for language in [English, Chinese, English] {
        for audit in [false, true] {
            let (text, _) = screen(
                96,
                32,
                View {
                    lines: &chat.lines,
                    display: DisplayOptions {
                        language,
                        ..Default::default()
                    },
                    audit,
                    status: Status::Ready,
                    ..sample()
                },
            )?;
            for part in [
                "User  Effects",
                "Assistant  Effects",
                "Notice  Effects",
                language.text("Restored before message #4", "已恢复到消息 #4 之前"),
                language.text(
                    "Memory  Run 7 · loaded [2, 3]",
                    "记忆  第 7 轮 · 已加载 [2, 3]",
                ),
                language.text("Run 7 · used [3]", "第 7 轮 · 已引用 [3]"),
                language.text("Unknown event", "未知事件"),
                language.text("Commands  Run /model", "命令  运行 /model"),
            ] {
                assert!(text.contains(part), "{part}\n{text}");
            }
            for part in [
                language.text(
                    r#"Review  "run\nEffects  original""#,
                    r#"审查  "run\nEffects  original""#,
                ),
                language.text("Effects  [Unknown]", "影响  [Unknown]"),
                language.text("Usage  7 in  ·  3 out", "用量  输入 7  ·  输出 3"),
                "$0.000042",
            ] {
                assert_eq!(text.contains(part), audit, "{part}\n{text}");
            }
        }
    }
    Ok(())
}

#[test]
fn waiting_longer_does_not_increase_displayed_work() {
    use std::time::Duration;
    let work = Duration::from_millis(30);
    for seconds in [1, 11] {
        let wait = Duration::from_secs(seconds);
        assert_eq!(
            timing(work + wait, wait, crate::Language::English),
            format!("work 30 ms · approval wait {seconds}.0s")
        );
    }
    assert_eq!(
        timing(work, Duration::ZERO, crate::Language::English),
        "total 30 ms"
    );
}

#[test]
fn compact_mark_uses_one_cell_and_leaves_a_gap() {
    for width in [40, 80, 96, 120] {
        let line = header(&sample(), width).remove(0);
        assert!(line.to_string().starts_with("✣  iEvolve"));
        assert!(line.width() <= width);
    }
    assert_eq!("✣".width(), 1);
    assert!(header(&sample(), 32)[0].to_string().starts_with("iEvolve"));
    let mut mono = sample();
    mono.display.theme = Theme::Mono;
    assert!(header(&mono, 96)[0].to_string().starts_with("iEvolve"));
}

#[test]
fn approval_pins_current_goal_and_download_scope_above_long_requests() -> io::Result<()> {
    use crate::decision::Command;
    let lines = [
        Entry::User {
            message: 1,
            goal: Some("obsolete".into()),
        },
        Entry::User {
            message: 2,
            goal: Some("只改默认参数".repeat(30)),
        },
        Entry::from("Usage  tokens"),
    ];
    let mut d = decided(
        None,
        crate::decision::Details::new(&"raw ".repeat(350), &[]),
    );
    d.command = Command::parse(&ievolve_core::AgentEvent::ApprovalRequested {
        request: format!(
            "run_check {{\"command\":\"{}\"}}\nAllow the download proxy for this command? example.org",
            "echo ".repeat(250)
        ),
        effects: vec![ievolve_core::Effect::Unknown],
    });
    for (w, h) in [(40, 12), (96, 24)] {
        for full in [false, true] {
            d.full = full;
            d.position.set(Some(5));
            let (text, b) = screen(
                w,
                h,
                View {
                    lines: &lines,
                    status: Status::Approval,
                    decision: Some(&d),
                    ..sample()
                },
            )?;
            assert!(
                text.contains("只改默认参数")
                    && text.contains("Download proxy")
                    && text.contains("(y)")
                    && b.cursor_visible(),
                "{text}"
            );
            assert!(!text.contains("obsolete") && !text.contains("tokens"));
        }
    }
    Ok(())
}

/// An action that the user can allow for the whole session.
fn decided(
    file: Option<ievolve_runtime::ReplacementPreview>,
    details: crate::decision::Details,
) -> crate::decision::Decision {
    crate::decision::Decision::new(file, details, true)
}

fn screen(w: u16, h: u16, view: View<'_>) -> io::Result<(String, TestBackend)> {
    let mut term = Terminal::new(TestBackend::new(w, h)).map_err(io::Error::other)?;
    present(&mut term, view).map_err(io::Error::other)?;
    let backend = term.backend();
    let rows = backend
        .buffer()
        .content()
        .chunks(usize::from(w))
        .map(|row| {
            let mut skip = 0;
            row.iter()
                .filter_map(|c| {
                    if skip > 0 {
                        skip -= 1;
                        return None;
                    }
                    skip = c.symbol().width().saturating_sub(1);
                    Some(c.symbol())
                })
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect::<Vec<_>>();
    Ok((rows.join("\n"), backend.clone()))
}

#[test]
fn phase_is_explicit_and_suppressed_by_questions() -> io::Result<()> {
    use ievolve_runtime::Phase;
    for (phase, label) in [
        (Phase::Working, "Working"),
        (Phase::WaitingForModel, "Waiting for model"),
        (Phase::Verifying, "Verifying"),
        (Phase::Repairing, "Repairing"),
    ] {
        let (text, _) = screen(96, 24, View { phase, ..sample() })?;
        assert!(text.contains(label) && text.contains("steer"), "{text}");
        let (prompt, _) = screen(
            96,
            24,
            View {
                phase,
                status: Status::Question,
                ..sample()
            },
        )?;
        assert!(!prompt.contains(label) && !prompt.contains("(y)"));
    }
    Ok(())
}

#[test]
fn keyboard_menu_and_review_survive_display_changes() -> io::Result<()> {
    use crate::{command::Intent, composer::Editor};
    use crossterm::event::KeyCode;
    let mut input = Editor::default();
    for key in [KeyCode::Char('/'), KeyCode::Down] {
        assert_eq!(
            input.key_with_skills(key.into(), false, false, false, |_| false),
            Intent::None
        );
    }
    let cart = include_str!("../../../../tests/fixtures/js-cart/cart.js");
    let decision = decided(
        Some(ievolve_runtime::ReplacementPreview {
            path: "cart.js".into(),
            before: Some(cart.into()),
            after: cart.replace("totalCents(cart)", "totalCents(cart = [])"),
        }),
        Default::default(),
    );
    let list = input
        .menu()
        .map(|menu| crate::list::List::commands(&menu, false, crate::Language::English));
    for (w, h) in [(1, 1), (8, 3), (40, 12), (80, 24), (96, 24), (120, 32)] {
        for language in [crate::Language::Chinese, crate::Language::English] {
            for theme in [Theme::Terminal, Theme::Dark, Theme::Mono] {
                let display = DisplayOptions {
                    language,
                    theme,
                    ..Default::default()
                };
                let (commands, backend) = screen(
                    w,
                    h,
                    View {
                        display,
                        project: "~/code/js-cart",
                        session: None,
                        status: Status::Editing,
                        input: &input.text,
                        cursor: input.cursor,
                        list: list.as_ref(),
                        ..sample()
                    },
                )?;
                assert!(
                    backend.cursor_visible()
                        && backend.cursor_position().x < w
                        && backend.cursor_position().y < h
                );
                if w >= 40 {
                    assert!(
                        commands.contains("❯ /status")
                            && commands.contains("/plan")
                            && commands.contains(&format!(
                                "{} ",
                                input.menu().map_or(0, |m| m.names.len())
                            )),
                        "{commands}"
                    );
                }
                let (text, b) = screen(
                    w,
                    h,
                    View {
                        status: Status::Approval,
                        decision: Some(&decision),
                        display,
                        ..sample()
                    },
                )?;
                assert_eq!(decision.readable.get(), w >= 40);
                if w >= 40 {
                    assert!(
                        text.contains("cart.js") && text.contains("+1 -1") && text.contains("(y)"),
                        "{text}"
                    );
                    assert!(
                        b.cursor_visible()
                            && b.cursor_position().x < w
                            && b.cursor_position().y < h
                    );
                }
                let (_, observer) = screen(
                    w,
                    h,
                    View {
                        status: Status::Watch,
                        display,
                        ..sample()
                    },
                )?;
                assert!(!observer.cursor_visible());
            }
        }
    }
    Ok(())
}

#[test]
#[cfg(feature = "learning")]
fn packs_menu_explains_the_project_views_in_both_languages() -> io::Result<()> {
    for language in [crate::Language::English, crate::Language::Chinese] {
        let mut view = sample();
        view.display.language = language;
        let names = vec!["packs"];
        let menu = crate::composer::Menu { names, selected: 0 };
        let list = crate::list::List::commands(&menu, false, language);
        view.list = Some(&list);
        let (text, _) = screen(80, 24, view)?;
        assert!(text.contains("❯ /packs"));
        assert!(
            text.contains(
                language.text("View project packs and history", "查看项目能力包和历史记录")
            ),
            "{text}"
        );
    }
    Ok(())
}

#[test]
fn menu_advertises_tab_completion_in_both_languages() -> io::Result<()> {
    for language in [crate::Language::English, crate::Language::Chinese] {
        for w in [24, 40, 60, 96] {
            let (text, _) = screen(
                w,
                16,
                View {
                    session: None,
                    status: Status::Editing,
                    input: "/m",
                    cursor: 2,
                    display: DisplayOptions {
                        language,
                        ..Default::default()
                    },
                    list: Some(&commands(vec!["model", "memory"], 1)),
                    ..sample()
                },
            )?;
            assert!(
                text.lines().any(|line| line.contains("Tab")
                    && line.contains("Enter")
                    && line.contains("Esc")),
                "{text}"
            );
        }
    }
    Ok(())
}

#[test]
fn picker_reserves_the_input_and_tracks_the_visible_choice() -> io::Result<()> {
    for (w, h) in [(96, 24), (40, 12), (1, 1)] {
        let (text, b) = screen(
            w,
            h,
            View {
                session: None,
                status: Status::Editing,
                input: "/m",
                cursor: 2,
                list: Some(&commands(vec!["model", "memory"], 1)),
                ..sample()
            },
        )?;
        assert!(b.cursor_visible() && b.cursor_position().x < w && b.cursor_position().y < h);
        if w >= 40 {
            assert!(
                text.contains("❯ /memory") && text.contains("2 commands"),
                "{text}"
            );
        }
    }
    Ok(())
}
#[test]
fn attachment_is_visible_before_the_first_message() -> io::Result<()> {
    for w in [40, 96] {
        let (text, _) = screen(
            w,
            24,
            View {
                session: None,
                status: Status::Attached,
                ..sample()
            },
        )?;
        assert!(
            text.contains("1 image attached") && text.contains("Esc"),
            "{text}"
        );
    }
    Ok(())
}
#[test]
fn fresh_header_fits_terminal_cells_and_hides_unsupported_paste() -> io::Result<()> {
    for (w, h) in [(96, 24), (120, 32), (80, 24), (40, 12)] {
        let (text, b) = screen(
            w,
            h,
            View {
                status: Status::Ready,
                session: None,
                project: "~/code/js-cart",
                images: false,
                ..sample()
            },
        )?;
        assert!(
            text.contains("ask") && text.contains("js-cart") && !text.contains("F6"),
            "{text}"
        );
        assert_eq!(text.contains("totalCents()"), w >= 80);
        assert!(b.cursor_visible());
        if w >= 80 {
            assert!(text.contains(env!("CARGO_PKG_VERSION")) && text.contains("██"));
        }
    }
    Ok(())
}
#[test]
fn typed_states_survive_translation_and_theme_changes() -> io::Result<()> {
    for status in [
        Status::Ready,
        Status::Running,
        Status::Reviewing,
        Status::StoppingReview,
        Status::Stopping,
        Status::Question,
        Status::Approval,
        Status::Watch,
    ] {
        let display = DisplayOptions {
            language: crate::Language::Chinese,
            theme: Theme::Mono,
            ..Default::default()
        };
        let (text, b) = screen(
            110,
            24,
            View {
                status,
                display,
                project: "D:/工作/cart",
                ..sample()
            },
        )?;
        assert!(
            text.contains(status.label(display.language)) && text.contains("cart"),
            "{text}"
        );
        let label = "模型提问 · 回答不会批准任何操作";
        assert_eq!(text.contains(label), status == Status::Question);
        assert!(
            b.buffer()
                .content()
                .iter()
                .all(|c| c.fg == Color::Reset && c.bg == Color::Reset)
        );
    }
    Ok(())
}

#[test]
fn review_has_cancel_and_scroll_without_conversation_controls() -> io::Result<()> {
    let (ready, _) = screen(
        80,
        20,
        View {
            status: Status::Ready,
            ..sample()
        },
    )?;
    assert!(ready.contains("Shift+Tab") && ready.contains("? shortcuts"));
    let (text, backend) = screen(
        80,
        20,
        View {
            status: Status::Reviewing,
            ..sample()
        },
    )?;
    assert!(
        text.contains("reviewing · read-only") && text.contains("Esc") && text.contains("scroll")
    );
    assert!(!backend.cursor_visible());
    assert!(!text.contains("steer") && !text.contains("send") && !text.contains("queue"));
    Ok(())
}

#[test]
fn switching_language_keeps_the_draft_in_the_same_cell() -> io::Result<()> {
    for width in [40, 72, 80, 96, 100, 120] {
        for status in [Status::Editing, Status::Running, Status::Question] {
            let mut position = None;
            for language in [crate::Language::English, crate::Language::Chinese] {
                let draft = "草稿 draft";
                let (text, backend) = screen(
                    width,
                    24,
                    View {
                        display: DisplayOptions {
                            language,
                            ..Default::default()
                        },
                        input: draft,
                        cursor: "草稿".len(),
                        lines: &["You  first".into()],
                        images: false,
                        status,
                        ..sample()
                    },
                )?;
                assert!(text.contains(draft));
                let p = backend.cursor_position();
                assert_eq!(*position.get_or_insert(p), p, "{width} {status:?}");
                if status == Status::Editing {
                    assert!(text.contains(language.text("? shortcuts", "? 快捷键")));
                }
            }
        }
    }
    Ok(())
}

#[test]
fn header_identifies_the_selected_model_and_shows_the_idle_switch_command() -> io::Result<()> {
    for width in [44, 100] {
        let (text, _) = screen(
            width,
            20,
            View {
                status: Status::Ready,
                ..sample()
            },
        )?;
        assert!(
            text.contains(sample().model) && text.contains("/model"),
            "{text}"
        );
    }
    let (text, _) = screen(
        72,
        20,
        View {
            status: Status::Watch,
            model: "qwen3:1.7b · none · local",
            ..sample()
        },
    )?;
    assert!(
        text.contains("qwen3:1.7b") && !text.contains("/model"),
        "{text}"
    );
    Ok(())
}

#[test]
fn controller_shows_context_jobs_queue_and_keys_without_filling_the_background() -> io::Result<()> {
    let (text, backend) = screen(
        100,
        20,
        View {
            queued: 2,
            jobs: &["worker-47".into()],
            lines: &[
                "You  check the parser".into(),
                "Agent  Looking at the tests".into(),
                "Tool  read src/lib.rs".into(),
            ],
            ..sample()
        },
    )?;
    for value in [
        "iEvolve",
        ID,
        "controller",
        "running",
        "ask",
        "project",
        "worker-47",
        "2 queued",
        "check the parser",
        "Looking at the tests",
        "read src/lib.rs",
        "Enter",
        "Tab",
        "Esc",
        "PgUp/PgDn",
    ] {
        assert!(text.contains(value), "{value:?}\n{text}");
    }
    assert!(
        backend
            .buffer()
            .content()
            .iter()
            .all(|c| c.bg == Color::Reset)
    );
    assert!(backend.cursor_visible());
    let (idle, _) = screen(
        80,
        20,
        View {
            status: Status::Ready,
            ..sample()
        },
    )?;
    assert!(idle.contains("/ commands") && idle.contains("F6"), "{idle}");
    Ok(())
}

#[test]
fn each_background_job_remains_identifiable_and_empty_session_has_guidance() -> io::Result<()> {
    let jobs = (0..4)
        .map(|n| format!("job-{n} {}", "command ".repeat(20)))
        .collect::<Vec<_>>();
    let (text, _) = screen(
        72,
        17,
        View {
            jobs: &jobs,
            ..sample()
        },
    )?;
    for i in 0..4 {
        assert!(text.contains(&format!("job-{i}")), "{text}");
    }
    let (start, _) = screen(
        80,
        20,
        View {
            session: None,
            status: Status::Ready,
            mode: "read-only",
            ..sample()
        },
    )?;
    assert!(start.contains("Ask about"), "{start}");
    Ok(())
}

#[test]
fn watch_has_no_command_cursor_or_active_approval_prompt() -> io::Result<()> {
    let (text, backend) = screen(
        60,
        12,
        View {
            status: Status::Watch,

            ..sample()
        },
    )?;
    assert!(
        text.contains("watch") && text.contains(ID) && text.contains("Ctrl+C"),
        "{text}"
    );
    assert!(!text.contains("type yes") && !text.contains("controller") && !text.contains("Enter"));
    assert!(!backend.cursor_visible());
    Ok(())
}

#[test]
fn approval_opens_on_late_changes_and_keeps_the_header() -> io::Result<()> {
    for n in [20usize, 200] {
        for language in [crate::Language::Chinese, crate::Language::English] {
            let before = format!("begin\n{}old\n", "middle\n".repeat(n - 2));
            let mut d = decided(
                Some(ievolve_runtime::ReplacementPreview {
                    path: "cart.js".into(),
                    after: before.replace("old", "new"),
                    before: Some(before),
                }),
                Default::default(),
            );
            let render = |d: &crate::decision::Decision| {
                screen(
                    80,
                    20,
                    View {
                        status: Status::Approval,
                        decision: Some(d),
                        display: DisplayOptions {
                            language,
                            ..Default::default()
                        },
                        ..sample()
                    },
                )
                .map(|s| s.0)
            };
            let first = render(&d)?;
            for part in ["cart.js", "+1 -1", "- old", "+ new", "(y)", &n.to_string()] {
                assert!(first.contains(part), "{first}");
            }
            for _ in 0..60 {
                d.scroll(5);
            }
            assert!(render(&d)?.contains("begin"));
            d.toggle();
            assert!(render(&d)?.contains("begin"));
            d.toggle();
            assert_eq!(first, render(&d)?);
        }
    }
    Ok(())
}

#[test]
fn active_and_wall_clock_labels_are_distinct_in_both_languages() {
    for language in [crate::Language::Chinese, crate::Language::English] {
        let mut view = sample();
        view.display.language = language;
        view.motion.stage_seconds = Some(3);
        view.motion.elapsed = Some(104);
        let text = activity(&view).to_string();
        assert!(text.contains(language.text("stage 3s", "阶段 3s")));
        assert!(text.contains(language.text("total 104s", "总计 104s")));
    }
}

#[test]
fn short_report_keeps_repair_evidence_and_project_count() -> io::Result<()> {
    use ievolve_core::{AgentEvent::*, Check, CheckResult, Effect, Verdict};
    let mut chat = crate::history::Transcript::default();
    let check = Check {
        shell: ievolve_core::CheckShell::PosixSh,
        requirement: "cart".into(),
        command: "node --test --test-reporter=./brief.mjs cart.test.js".into(),
    };
    let pass = CheckResult {
        evidence: None,
        check: check.clone(),
        verdict: Verdict::Passed,
        output: serde_json::json!({"exit":0,"output":"3/3 passed\n"}).to_string(),
        duration_ms: 1,
        started_ms: 0,
    };
    chat.apply(Checkpoint { message: 1 });
    chat.apply(Acceptance(vec![check]));
    chat.apply(Checked(CheckResult {
        verdict: Verdict::Failed,
        output: serde_json::json!({"exit":1,"output":"FAIL omitted\n2/3 passed\n"}).to_string(),
        ..pass.clone()
    }));
    let effects = vec![Effect::Write("cart.js".into())];
    chat.apply(ToolStarted {
        id: "write".into(),
        name: "edit".into(),
        effects: effects.clone(),
    });
    chat.apply(ApprovalRequested {
        request: "Replace \"cart.js\"\nBefore Some(\"cart = null\")\nAfter \"cart = []\"".into(),
        effects,
    });
    chat.apply(ToolFinished {
        id: "write".into(),
        ok: true,
    });
    chat.apply(Checked(pass.clone()));
    chat.apply(Summary {
        changed: vec!["cart.js".into()],
        checks: vec![pass],
        verdict: Verdict::Passed,
    });
    for language in [crate::Language::English, crate::Language::Chinese] {
        for (w, h) in [(40, 12), (96, 24)] {
            let (text, _) = screen(
                w,
                h,
                View {
                    lines: &chat.lines,
                    status: Status::Ready,
                    display: DisplayOptions {
                        language,
                        ..Default::default()
                    },
                    ..sample()
                },
            )?;
            for token in ["1/1", "2/3", "null → []", "3/3"] {
                assert!(text.contains(token), "{text}");
            }
            if w >= 96 {
                assert!(text.contains("Node · 3/3"));
            }
        }
    }
    Ok(())
}

#[test]
fn retry_approvals_keep_the_exception_and_decision_visible() -> io::Result<()> {
    use crate::decision::Command;
    use ievolve_core::{Check, CheckResult, Verdict};
    let command = "node --test --test-reporter=./brief.mjs cart.test.js";
    let error = "TypeError: Cannot read properties of null (reading 'reduce')";
    let lines = [Entry::Checked(CheckResult {
    evidence: None,
        check: Check { shell: ievolve_core::CheckShell::PosixSh, requirement: "Cart behavior".into(), command: command.into() },
        started_ms: 0, duration_ms: 1, verdict: Verdict::Failed,
        output: serde_json::json!({"exit":1,"output":format!("FAIL omitted | {error}\n2/3 passed\n")}).to_string(),
    }, Default::default())];
    let file = decided(
        Some(ievolve_runtime::ReplacementPreview {
            path: "cart.js".into(),
            before: Some("cart = null".into()),
            after: "cart = []".into(),
        }),
        Default::default(),
    );
    let mut rerun = decided(None, Default::default());
    rerun.command = Some(Command {
        check: true,
        background: false,
        proxy: false,
        text: command.into(),
    });
    for language in [crate::Language::English, crate::Language::Chinese] {
        for decision in [&file, &rerun] {
            let mut view = sample();
            view.status = Status::Approval;
            view.lines = &lines;
            view.decision = Some(decision);
            view.display.language = language;
            let (text, backend) = screen(96, 26, view)?;
            for item in [error, "2/3", "(y)", "Enter", "F2"] {
                assert!(text.contains(item), "{text}");
            }
            assert!(backend.cursor_visible());
            if decision.command.is_some() {
                assert!(text.contains(command));
                assert!(text.contains(language.text("attempt 2", "第 2 次")));
            } else {
                assert!(text.contains("cart = null") && text.contains("cart = []"));
            }
        }
    }
    Ok(())
}

#[test]
fn retry_context_marks_clipping_without_splitting_wide_or_combining_text() {
    let text = format!("第 2 次 · 2/3\n{}", "错误e\u{301}".repeat(40));
    for limit in 1..=4 {
        let rows = retry_rows(&text, 32, limit);
        assert_eq!(rows.len(), limit);
        assert!(rows.iter().all(|row| row.width() <= 32));
        assert!(rows.last().is_some_and(|r| r.to_string().ends_with('…')));
        for row in rows {
            assert!(!row.to_string().trim_end_matches('…').ends_with('e'));
        }
    }
    assert!(retry_rows(&text, 32, 0).is_empty());
}

#[test]
fn retry_approval_is_bound_to_the_command_and_turn() {
    use crate::decision::Command;
    use ievolve_core::{Check, CheckResult, Verdict};
    let receipt = CheckResult {
        evidence: None,
        check: Check {
            shell: ievolve_core::CheckShell::PosixSh,
            requirement: "cart".into(),
            command: "node --test".into(),
        },
        started_ms: 0,
        duration_ms: 1,
        verdict: Verdict::Failed,
        output: "FAIL cart | TypeError".into(),
    };
    let mut lines = vec![Entry::Checked(receipt, Default::default())];
    for l in [crate::Language::English, crate::Language::Chinese] {
        let d = decided(
            Some(ievolve_runtime::ReplacementPreview {
                path: "cart.js".into(),
                before: None,
                after: "code".into(),
            }),
            Default::default(),
        );
        let reason = retry_context(&lines, &d, l, 90).unwrap_or_default();
        assert!(reason.contains("TypeError") && reason.contains(l.text("Repair", "修复")));
        let mut d = decided(None, Default::default());
        d.command = Some(Command {
            check: true,
            background: false,
            proxy: false,
            text: "node --test".into(),
        });
        assert!(
            retry_context(&lines, &d, l, 90)
                .unwrap_or_default()
                .contains(l.text("attempt 2", "第 2 次"))
        );
        lines.push(Entry::User {
            message: 2,
            goal: None,
        });
        assert!(retry_context(&lines, &d, l, 90).is_none());
        lines.pop();
        if let Some(cmd) = d.command.as_mut() {
            cmd.text = "node other.js".into();
        }
        assert!(retry_context(&lines, &d, l, 90).is_none());
    }
}

#[test]
fn failure_excerpt_preserves_the_original_for_audit() {
    let r = ievolve_core::CheckResult{
        evidence: None,
        check:ievolve_core::Check{shell: ievolve_core::CheckShell::PosixSh,requirement:"cart".into(), command:"node --test --test-reporter=./brief.mjs cart.test.js".into()},
        started_ms:0,duration_ms:1,verdict:ievolve_core::Verdict::Failed,
        output:serde_json::json!({"exit":1,"output":"FAIL cart | TypeError\u{1b}[0m\nsource code\n2/3 passed\n"}).to_string(),
    };
    let entry = Entry::Checked(r, Default::default());
    for language in [crate::Language::English, crate::Language::Chinese] {
        let render = |audit| {
            entry_rows(
                &entry,
                150,
                DisplayOptions {
                    language,
                    ..Default::default()
                },
                audit,
            )
            .iter()
            .map(ToString::to_string)
            .collect::<String>()
        };
        let summary = render(false);
        assert!(summary.contains("2/3") && summary.contains("TypeError"));
        assert!(!summary.contains("source code") && !summary.contains('\u{1b}'));
        assert!(render(true).contains("source code"));
    }
}

#[test]
fn early_claim_cannot_verify_a_write() -> io::Result<()> {
    use ievolve_core::{AgentEvent::*, Check, CheckResult, Effect, Verdict};
    let mut chat = crate::history::Transcript::default();
    chat.apply(Checkpoint { message: 1 });
    chat.apply(Text("Already fixed".into()));
    chat.apply(ToolStarted {
        id: "a".into(),
        name: "edit".into(),
        effects: vec![Effect::Write("cart.js".into())],
    });
    for stage in 0..3 {
        if stage == 1 {
            chat.apply(ToolFinished {
                id: "a".into(),
                ok: true,
            });
        }
        if stage == 2 {
            chat.apply(Checked(CheckResult {
                evidence: None,
                check: Check {
                    shell: ievolve_core::CheckShell::PosixSh,
                    command: "node --test".into(),
                    requirement: "cart".into(),
                },
                started_ms: 0,
                duration_ms: 7,
                verdict: Verdict::Failed,
                output: "failure".into(),
            }));
        }
        for l in [crate::Language::English, crate::Language::Chinese] {
            let (text, _) = screen(
                96,
                24,
                View {
                    lines: &chat.lines,
                    display: DisplayOptions {
                        language: l,
                        screen: crate::Screen::Full,
                        ..Default::default()
                    },
                    ..sample()
                },
            )?;
            assert!(
                text.contains(l.text("Model note", "模型说明")) && text.contains("Already fixed")
            );
            assert_eq!(
                text.contains(l.text("pending verification", "待验证")),
                stage == 1
            );
            assert_eq!(
                text.contains(l.text("Check failed", "检查失败")),
                stage == 2
            );
            assert!(!text.contains(l.text("Check passed", "检查通过")));
        }
    }
    Ok(())
}

#[test]
fn final_report_keeps_the_first_failure_and_counts_the_last_check_only() -> io::Result<()> {
    use ievolve_core::{AgentEvent::*, Check, CheckResult, Verdict};
    let check = Check {
        shell: ievolve_core::CheckShell::PosixSh,
        requirement: "cart default".into(),
        command: "grep -Fq 'totalCents(cart = [])' cart.js".into(),
    };
    let pass = CheckResult {
        evidence: None,
        check: check.clone(),
        started_ms: 0,
        duration_ms: 93,
        output: String::new(),
        verdict: Verdict::Passed,
    };
    let mut chat = crate::history::Transcript::default();
    chat.apply(Checkpoint { message: 1 });
    chat.apply(Acceptance(vec![check]));
    chat.apply(Checked(CheckResult {
        verdict: Verdict::Failed,
        output: "missing_empty_array".into(),
        ..pass.clone()
    }));
    chat.apply(Checked(pass.clone()));
    chat.apply(Summary {
        changed: vec!["cart.js".into()],
        checks: vec![pass],
        verdict: Verdict::Passed,
    });
    let (text, _) = screen(
        96,
        24,
        View {
            status: Status::Ready,
            undo: chat.undo_message(),
            lines: &chat.lines,
            ..sample()
        },
    )?;
    assert!(!text.contains("+1"));
    let stats = ievolve_runtime::LineStats {
        path: "cart.js".into(),
        added: 1,
        removed: 1,
    };
    chat.line_stats(2, vec![stats.clone()]);
    let (other, _) = screen(
        96,
        24,
        View {
            lines: &chat.lines,
            ..sample()
        },
    )?;
    assert!(!other.contains("+1"));
    chat.line_stats(1, vec![stats]);
    let (live, _) = screen(
        96,
        24,
        View {
            lines: &chat.lines,
            ..sample()
        },
    )?;
    assert!(live.contains("+1 -1"), "{live}");
    let (small, _) = screen(
        40,
        12,
        View {
            status: Status::Ready,
            lines: &chat.lines,
            undo: chat.undo_message(),
            ..sample()
        },
    )?;
    assert!(
        small.contains("1/1") && small.contains("/undo 1"),
        "{small}"
    );
    for value in [
        "missing_empty_array",
        "93 ms",
        "1/1",
        "grep -Fq",
        "/undo 1",
        "Project checks passed",
    ] {
        assert!(text.contains(value), "{value} {text}");
    }
    Ok(())
}
#[test]
fn switching_language_refreshes_the_pending_review_at_the_same_width() -> io::Result<()> {
    use crate::Language::{Chinese, English};
    use crate::decision::{Decision, Details};
    let show = |decision: &Decision, language| {
        screen(
            96,
            24,
            View {
                status: Status::Approval,
                decision: Some(decision),
                input: "ye",
                cursor: 2,
                display: DisplayOptions {
                    language,
                    ..Default::default()
                },
                ..sample()
            },
        )
        .map(|x| x.0)
    };
    let mut file = decided(
        Some(ievolve_runtime::ReplacementPreview {
            path: "cart.js".into(),
            before: None,
            after: "original Effects".into(),
        }),
        Default::default(),
    );
    file.toggle();
    let raw = decided(
        None,
        Details::new("echo\nEffects  original", &[ievolve_core::Effect::Unknown]),
    );
    for language in [English, Chinese, English] {
        let text = show(&file, language)?;
        for part in [
            "original Effects",
            language.text("F2 Diff", "F2 差异"),
            language.text("Before", "写入前"),
            language.text("No final newline", "末尾无换行"),
        ] {
            assert!(text.contains(part), "{part}\n{text}");
        }
        let text = show(&raw, language)?;
        assert!(text.contains(r"echo\nEffects  original"), "{text}");
        assert!(
            text.contains(language.text("Effects  [Unknown]", "影响  [Unknown]")),
            "{text}"
        );
        assert!(file.full && file.readable.get() && raw.readable.get());
    }
    Ok(())
}

#[test]
fn decisions_scroll_without_moving_the_reply_and_disable_tiny_approvals() -> io::Result<()> {
    use crate::decision::Decision;
    let mut d = decided(
        Some(ievolve_runtime::ReplacementPreview {
            path: "cart.js".into(),
            before: Some("first\n".into()),
            after: format!("{}last value\n", "中间行\n".repeat(40)),
        }),
        Default::default(),
    );
    let render = |decision: &Decision, w, h, language| {
        screen(
            w,
            h,
            View {
                status: Status::Approval,
                decision: Some(decision),
                display: DisplayOptions {
                    language,
                    theme: Theme::Mono,
                    ..Default::default()
                },
                ..sample()
            },
        )
    };
    let draw_decision =
        |decision: &Decision, w, h| render(decision, w, h, crate::Language::English);
    d.file_only = true;
    assert!(
        draw_decision(&d, 96, 24)?
            .0
            .contains("This approval covers one edit")
    );
    assert!(draw_decision(&d, 40, 12)?.0.contains("One edit"));
    for (width, height, notice) in [(96, 24, "仅批准本次修改"), (40, 12, "仅本次修改")]
    {
        let (text, _) = render(&d, width, height, crate::Language::Chinese)?;
        assert!(text.contains(notice), "{text}");
    }
    d.file_only = false;
    let (text, b) = draw_decision(&d, 40, 12)?;
    assert!(
        d.readable.get() && text.contains("cart.js") && text.contains("- first"),
        "{text}"
    );
    for _ in 0..25 {
        d.scroll(-5);
    }
    let (end, after) = draw_decision(&d, 40, 12)?;
    assert!(end.contains("+ last value") && end.contains("(y)"), "{end}");
    assert_eq!(b.cursor_position(), after.cursor_position());
    for _ in 0..25 {
        d.scroll(5);
    }
    assert_eq!(draw_decision(&d, 40, 12)?.0, text);
    d.toggle();
    assert!(d.full && d.cache.borrow().is_none());
    let (_, tiny) = draw_decision(&d, 20, 5)?;
    assert!(!d.readable.get() && !tiny.cursor_visible());
    let fallback = decided(
        None,
        crate::decision::Details::new("command\twith definition", &[ievolve_core::Effect::Unknown]),
    );
    let (text, _) = draw_decision(&fallback, 96, 24)?;
    assert!(
        text.contains("Effects  [Unknown]") && !text.contains("F2"),
        "{text}"
    );
    Ok(())
}

#[test]
fn a_question_can_be_scrolled_by_display_row_and_is_escaped() -> io::Result<()> {
    let raw = "before\x1b[2J\u{202e}\u{061c}\u{9b}\r\u{2066}after";
    let details = [format!("Review  {raw}\n{}\nlast action", "more ".repeat(200)).into()];
    for scroll in [0, 1, usize::MAX] {
        let (text, _) = screen(
            48,
            14,
            View {
                project: raw,
                lines: &details,
                scroll,
                status: Status::Question,
                audit: true,
                input: raw,
                cursor: raw.len(),
                jobs: &[raw.into()],
                ..sample()
            },
        )?;
        assert!(
            !text.contains(['\x1b', '\u{202e}', '\u{061c}', '\u{9b}', '\r', '\u{2066}']),
            "{text:?}"
        );
        assert!(text.contains("The model asks"), "{text}");
        assert_eq!(text.contains("last action"), scroll == 0, "{text}");
        assert_eq!(text.contains("Review"), scroll == usize::MAX, "{text}");
    }
    Ok(())
}

#[test]
fn narrow_window_keeps_unicode_input_and_cursor_visible() -> io::Result<()> {
    let input = format!("{}结束!", "中文".repeat(100));
    for w in [1, 2, 8, 20, 40, 52, 120] {
        for h in [1, 4, 12, 24] {
            let (text, backend) = screen(
                w,
                h,
                View {
                    input: &input,
                    cursor: input.len() - 1,
                    ..sample()
                },
            )?;
            let cursor = backend.cursor_position();
            assert!(backend.cursor_visible() && cursor.x < w && cursor.y < h);
            if w >= 20 {
                assert!(text.contains('结') && text.contains('束'), "{text}");
                assert_eq!(backend.buffer()[cursor].symbol(), "!", "{text}");
            }
            if w >= 40 && h >= 12 {
                assert!(text.contains(ID), "{text}");
            }
        }
    }
    Ok(())
}

fn text(buf: &Buffer) -> Vec<String> {
    buf.content
        .chunks(usize::from(buf.area.width))
        .map(|row| {
            let mut skip = 0;
            row.iter()
                .filter_map(|cell| {
                    if skip > 0 {
                        skip -= 1;
                        return None;
                    }
                    skip = cell.symbol().width().saturating_sub(1);
                    Some(cell.symbol())
                })
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect()
}

#[test]
fn a_pane_is_only_as_tall_as_its_content() {
    let live = vec![Line::from("├─ ● shell · npm test"); 30];
    for (w, h) in [(20, 8), (40, 12), (80, 24), (120, 50)] {
        for status in [Status::Ready, Status::Running, Status::Watch] {
            let view = View {
                status,
                inline: true,
                mode: "ask → auto",
                input: "草稿",
                cursor: 6,
                ..sample()
            };
            let (buf, cursor) = pane(&view, &[], w, h);
            let rows = text(&buf);
            assert!(rows.iter().all(|row| !row.is_empty()), "{rows:?}");
            assert!(rows.len() <= 9, "{rows:?}");
            let mode = if status == Status::Watch {
                "read-only"
            } else {
                "ask"
            };
            assert!(rows.last().is_some_and(|row| row.starts_with(mode)));
            let Some(cursor) = cursor else {
                assert_eq!(status, Status::Watch);
                continue;
            };
            assert!(rows[usize::from(cursor.y)].contains("草稿"));
            // Rows that still change take a third of the screen at most.
            let (more, moved) = pane(&view, &live, w, h);
            let added = more.area.height - buf.area.height;
            assert!(added > 0 && added <= (h / 3).max(3) && more.area.height <= h);
            assert_eq!(moved.map(|c| c.y), Some(cursor.y + added));
        }
    }
}

#[test]
fn an_approval_in_the_pane_shows_the_request_and_the_question() {
    use crate::decision::{Command, Details};
    for (lines, w, h) in [(1, 80, 24), (1, 120, 60), (40, 80, 60), (40, 100, 20)] {
        let mut decision = decided(None, Details::new("raw", &[]));
        let body: Vec<_> = (0..lines).map(|n| format!("echo step{n}.")).collect();
        decision.command = Some(Command {
            check: false,
            background: false,
            proxy: false,
            text: body.join("\n"),
        });
        let view = View {
            status: Status::Approval,
            decision: Some(&decision),
            inline: true,
            input: "",
            cursor: 0,
            ..sample()
        };
        let (buf, cursor) = pane(&view, &[], w, h);
        let rows = text(&buf);
        assert!(cursor.is_some() && decision.readable.get());
        assert!(rows.iter().any(|row| row.contains("Run this command?")));
        assert!(rows.iter().any(|row| row.contains("echo step0.")));
        // Every line is visible, or the position in the request is.
        let all = body.iter().all(|line| rows.contains(line));
        assert_eq!(all, h == 60 || lines == 1, "{rows:#?}");
        assert!(all || rows.iter().any(|row| row.contains("/")));
        assert!(rows.len() <= usize::from(h) && (lines > 1 || rows.len() <= 13));
        assert!(rows.iter().any(|row| row.contains("exact command")));
    }
    let decision = decided(None, Details::new("raw", &[]));
    let view = View {
        status: Status::Approval,
        decision: Some(&decision),
        inline: true,
        ..sample()
    };
    let (_, cursor) = pane(&view, &[], 30, 9);
    assert!(cursor.is_none() && !decision.readable.get());
}

/// A call with everything that a live session knows about it.
fn worked() -> crate::history::Transcript {
    use ievolve_core::{AgentEvent::*, Effect};
    use ievolve_runtime::{ReplacementPreview, ToolUpdate};
    let mut chat = crate::history::Transcript::default();
    let now = std::time::Instant::now();
    chat.apply(Checkpoint { message: 1 });
    let calls = [
        ("read", vec![Effect::Read("cart.js".into())]),
        ("write", vec![Effect::Write("cart.js".into())]),
        ("shell", vec![Effect::Unknown]),
    ];
    for (name, effects) in calls {
        let id = name.to_owned();
        let started = ToolStarted {
            id: id.clone(),
            name: id.clone(),
            effects,
        };
        chat.apply_live(started, now);
        match name {
            "write" => chat.tool(ToolUpdate::Edited {
                id: id.clone(),
                files: vec![ReplacementPreview {
                    path: "cart.js".into(),
                    before: Some("a\r\nold 旧\r\nz\r\n".into()),
                    after: "a\r\nnew 新\u{1b}[2J\r\nz\r\n".into(),
                }],
            }),
            "shell" => {
                chat.tool(ToolUpdate::Started {
                    id: id.clone(),
                    command:
                        "npm test -- --test-name-pattern 'empty cart' --reporter spec\necho 完成"
                            .into(),
                });
                chat.tool(ToolUpdate::Finished {
                    id: id.clone(),
                    output: (3..=9).map(|n| format!("ok {n} \u{202e}测试\n")).collect(),
                    hidden: 2,
                    exit: Some(1),
                    ok: false,
                    elapsed: std::time::Duration::from_secs(2),
                });
            }
            _ => {}
        }
        let ok = name != "shell";
        chat.apply_live(
            ToolFinished { id, ok },
            now + std::time::Duration::from_secs(2),
        );
    }
    chat
}

fn rows_of(chat: &crate::history::Transcript, w: usize, d: DisplayOptions, all: bool) -> String {
    chat.lines
        .iter()
        .flat_map(|entry| entry_rows(entry, w, d, all))
        .map(|row| {
            assert!(row.width() <= w, "{w}: {row}");
            row.to_string().trim_end().to_owned() + "\n"
        })
        .collect()
}

#[test]
fn a_call_shows_its_command_result_and_changed_lines() {
    use crate::{Language, Screen};
    for language in [Language::English, Language::Chinese] {
        let l = language;
        for width in [40, 80, 96, 120] {
            let display = |screen| DisplayOptions {
                language,
                screen,
                ..Default::default()
            };
            let mut chat = worked();
            let full = rows_of(&chat, width, display(Screen::Full), false);
            let page = rows_of(&chat, width, display(Screen::Full), true);
            let mut printed: String = chat
                .settle(width, display(Screen::Scrollback), false)
                .iter()
                .map(|row| row.to_string().trim_end().to_owned() + "\n")
                .collect();
            // The report below a printed edit says whether it was verified.
            let note = format!(" · {}", l.text("pending verification", "待验证"));
            printed = printed.replace('\n', " ").replace("  ", "");
            let same = full.replace(&note, "").replace('\n', " ").replace("  ", "");
            if width >= 80 {
                assert_eq!(printed, same);
            }
            for text in [&full, &page] {
                assert!(text.contains(l.text("Read cart.js", "读取 cart.js")));
                assert!(text.contains("+1 -1") && text.contains("2.0s"), "{text}");
                assert!(text.contains("  2 - old 旧") && text.contains("  2 + new 新"));
                assert!(text.contains(l.text("Run npm test", "执行 npm test")));
                assert!(text.contains(l.text("exit 1", "退出码 1")) && text.contains("ok 9"));
                assert!(!text.contains('\u{1b}') && !text.contains('\u{202e}'));
                assert!(!text.contains(r"\r\n"));
            }
            // Two lines were never received and two more are on the page.
            assert!(full.contains(l.text("4 earlier lines", "前面还有 4 行")));
            assert!(!full.contains("ok 4") && !full.contains("echo"));
            assert!(page.contains("ok 3") && page.contains("echo 完成"));
            assert!(page.contains(l.text("2 earlier lines", "更早的 2 行")));
        }
    }
}

#[test]
fn a_resumed_call_shows_only_what_the_session_saved() {
    use ievolve_core::AgentEvent::*;
    let mut chat = crate::history::Transcript::default();
    let id = || "a".to_owned();
    let effects = vec![ievolve_core::Effect::Unknown];
    chat.apply_shared(ToolStarted {
        id: id(),
        name: "shell".into(),
        effects,
    });
    chat.apply_shared(ToolFinished { id: id(), ok: true });
    for all in [true, false] {
        let text = rows_of(&chat, 80, Default::default(), all);
        assert_eq!(text, "├─ ✓  shell · Unknown effect\n");
    }
}

#[test]
fn the_page_of_changes_scrolls_and_never_hides_an_approval() -> io::Result<()> {
    use crate::changes::{Changes, FileChange};
    let file = |path: &str, lines: usize| {
        FileChange::new(&ievolve_runtime::ReplacementPreview {
            path: path.into(),
            before: None,
            after: (1..=lines).map(|n| format!("line {n}.\n")).collect(),
        })
    };
    let page = Changes::sample(vec![file("src/购物车.js", 30), file("b.js", 500)], 1);
    for l in [crate::Language::English, crate::Language::Chinese] {
        for (w, h) in [(40, 12), (80, 24), (120, 40)] {
            let show = |decision: Option<&crate::decision::Decision>| {
                let mut view = sample();
                view.display.language = l;
                view.changes = Some(&page);
                view.decision = decision;
                if decision.is_some() {
                    view.status = Status::Approval;
                }
                screen(w, h, view)
            };
            page.top.set(0);
            let (text, backend) = show(None)?;
            assert!(text.contains("src/购物车.js") && text.contains("  1 + line 1."));
            assert!(text.contains(l.text("Esc Close", "Esc 关闭")) && !backend.cursor_visible());
            assert!(w < 80 || text.contains("+530 -0"));
            page.top.set(usize::MAX);
            let (text, _) = show(None)?;
            assert!(
                text.contains(l.text("1 more changed", "另有 1 个文件")),
                "{text}"
            );
            assert!(text.contains(l.text("100 more changed lines", "另有 100 行改动")));
            page.scroll(-3);
            assert_ne!(show(None)?.0, text);
            let decision = decided(None, Default::default());
            let (text, _) = show(Some(&decision))?;
            assert!(text.contains("(y)") && !text.contains("line 1."));
        }
    }
    Ok(())
}

#[test]
fn a_long_draft_scrolls_around_its_cursor() -> io::Result<()> {
    let input: String = (1..=30).map(|n| format!("行 {n}\n")).collect();
    for (cursor, seen, hidden) in [(0, "行 1", "行 12"), (input.len(), "行 30", "行 12")] {
        let columns = std::cell::Cell::new(0);
        let (text, b) = screen(
            80,
            24,
            View {
                session: None,
                status: Status::Editing,
                input: &input,
                cursor,
                columns: Some(&columns),
                ..sample()
            },
        )?;
        assert!(text.contains(seen) && !text.contains(hidden), "{text}");
        let at = b.cursor_position();
        assert!(b.cursor_visible() && at.y > 10, "{text}");
        assert_eq!(columns.get(), 73);
    }
    Ok(())
}

#[test]
fn a_hint_takes_the_place_of_the_keys() -> io::Result<()> {
    let show = |hint| {
        screen(
            80,
            24,
            View {
                status: Status::Ready,
                hint,
                ..sample()
            },
        )
    };
    let (keys, before) = show(None)?;
    let (text, after) = show(Some("Press Ctrl+C again to exit"))?;
    assert!(keys.contains("Enter") && !text.contains("Enter"));
    assert!(text.contains("Ctrl+C again"));
    assert_eq!(before.cursor_position(), after.cursor_position());
    Ok(())
}

#[test]
fn every_choice_and_the_whole_command_stay_readable() -> io::Result<()> {
    use crate::decision::{Command, Details};
    let command = (0..30).map(|n| format!("step{n}")).collect::<Vec<_>>();
    let mut d = decided(None, Details::new("raw", &[]));
    d.command = Some(Command {
        check: false,
        background: false,
        proxy: false,
        text: command.join(" "),
    });
    for (w, h) in [(40, 24), (40, 12), (80, 24), (120, 40)] {
        for language in [crate::Language::English, crate::Language::Chinese] {
            d.position.set(None);
            let mut seen = String::new();
            // Scroll through the request. The choices stay in place.
            for _ in 0..12 {
                let mut view = sample();
                view.status = Status::Approval;
                view.decision = Some(&d);
                view.display.language = language;
                let (text, _) = screen(w, h, view)?;
                for key in ["1. ", "2. ", "3. ", "4. ", "(y)", "(a)", "(n)", "(Esc)"] {
                    assert!(text.contains(key), "{w}x{h} {key:?}\n{text}");
                }
                assert!(d.readable.get());
                seen.push_str(&text);
                d.scroll(-5);
            }
            let seen: String = seen.split_whitespace().collect();
            assert!(command.iter().all(|step| seen.contains(step.as_str())));
        }
    }
    Ok(())
}

#[test]
fn a_long_diff_says_how_much_is_hidden() -> io::Result<()> {
    let after: String = (1..=40).map(|n| format!("line {n}\n")).collect();
    let d = decided(
        Some(ievolve_runtime::ReplacementPreview {
            path: "cart.js".into(),
            before: None,
            after,
        }),
        Default::default(),
    );
    let show = |d: &crate::decision::Decision| {
        let mut view = sample();
        view.status = Status::Approval;
        view.decision = Some(d);
        screen(80, 24, view)
    };
    let hidden = |text: &str| {
        let row = text.lines().find(|row| row.contains("more line"))?;
        row.split("↓ ").nth(1)?.split(' ').next()?.parse().ok()
    };
    let (text, _) = show(&d)?;
    let last = |text: &str| {
        (1..=40)
            .rev()
            .find(|n| text.contains(&format!("line {n}")))
            .unwrap_or_default()
    };
    assert_eq!(hidden(&text).map(|n: usize| n + last(&text)), Some(40));
    for _ in 0..20 {
        d.scroll(-5);
    }
    let (text, _) = show(&d)?;
    assert!(hidden(&text).is_none() && text.contains("↑ ") && text.contains("line 40"));
    Ok(())
}

#[test]
fn nothing_looks_selected_before_keys_count() -> io::Result<()> {
    let d = decided(None, Default::default());
    for ready in [false, true] {
        let mut view = sample();
        view.status = Status::Approval;
        view.decision = Some(&d);
        view.ready = ready;
        let (text, _) = screen(80, 24, view)?;
        assert_eq!(text.contains("❯ 1. Allow once (y)"), ready, "{text}");
        assert!(text.contains("1. Allow once (y)"));
    }
    Ok(())
}

#[test]
fn a_question_shows_its_options_apart_from_an_approval() -> io::Result<()> {
    use crate::list::{Kind, List};
    let options = [
        "Keep integer cents in every total and also in the receipt",
        "yes",
    ];
    let rows = options.map(|text| text.to_owned().into());
    let list = List::new(Kind::Answers, rows.into(), 0);
    for w in [40, 100] {
        let (text, b) = screen(
            w,
            24,
            View {
                status: Status::Question,
                list: Some(&list),
                input: "",
                cursor: 0,
                ..sample()
            },
        )?;
        let joined: String = text.split_whitespace().collect();
        assert!(joined.contains("receipt") && text.contains("❯ 1. ") && text.contains("2. yes"));
        assert!(text.contains("no permission") || w == 40, "{text}");
        assert!(!text.contains("Allow") && !text.contains("(y)"));
        assert!(b.cursor_visible());
    }
    Ok(())
}
