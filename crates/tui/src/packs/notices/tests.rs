use super::*;
use crate::{
    Language::{self, Chinese, English},
    transcript::Entry,
};
use ievolve_core::AgentEvent;
use std::time::Instant;

fn event(reason: &str, version: u32) -> AgentEvent {
    AgentEvent::PackNotice {
        pack: "cart".into(),
        version,
        reason: reason.into(),
        effect_claim: "positive".into(),
        recovery: "PRIVATE\nfake command\u{202e}\x1b".into(),
    }
}

fn text(chat: &Transcript, l: Language) -> String {
    chat.lines
        .iter()
        .filter_map(|entry| match entry {
            Entry::Label { text, .. } => Some(text.render(l).into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn pack_notices_startup_and_live_share_one_bilingual_notice_per_reason_and_version() {
    let mut chat = Transcript::default();
    startup(&mut chat, false, || {
        Ok(vec![PackNotice {
            pack: "cart".into(),
            version: 2,
            effect_claim: "positive".into(),
            reason: "misfires".into(),
        }])
    });
    assert_eq!(chat.lines.len(), 1);
    for (reason, version) in [
        ("misfires", 2),
        ("misfires", 3),
        ("evidence_removed", 3),
        ("pack_failure", 3),
    ] {
        chat.apply_live(event(reason, version), Instant::now());
        chat.apply(event(reason, version));
    }
    assert_eq!(chat.lines.len(), 4);
    for l in [English, Chinese] {
        let output = text(&chat, l);
        for part in [
            "cart v2",
            "cart v3",
            l.text("misfires", "误触发"),
            l.text("evidence was removed", "依据已删除"),
            l.text("new evidence", "新证据"),
            l.text("checks passed without", "停用能力包后检查通过"),
            l.text("new version", "新版本"),
            l.text("evaluate", "评测"),
            l.text("approve", "批准"),
        ] {
            assert!(output.contains(part), "{part}\n{output}");
        }
        assert_eq!(
            output
                .matches(l.text("Automatically suspended", "已自动暂停"))
                .count(),
            4
        );
        assert_eq!(
            output
                .matches(l.text("Benefit proven", "效果已证实"))
                .count(),
            4
        );
        assert!(!output.contains("PRIVATE") && !output.contains("fake command"));
    }
}

#[test]
fn pack_notices_retirement_is_optional_and_never_looks_like_a_suspension() {
    let mut chat = Transcript::default();
    for reason in ["inactive", "no_findings"] {
        chat.apply_live(event(reason, 1), Instant::now());
    }
    for l in [English, Chinese] {
        let output = text(&chat, l);
        for part in [
            l.text("60 days", "60 天"),
            l.text("20 triggers", "20 次触发"),
            l.text("no failed checks", "检查均未失败"),
            l.text("You decide", "由你决定"),
        ] {
            assert!(output.contains(part), "{part}\n{output}");
        }
        assert!(!output.contains(l.text("suspended", "暂停")));
        assert_eq!(
            output
                .matches(l.text("Benefit proven", "效果已证实"))
                .count(),
            2
        );
    }
}

#[test]
fn pack_notices_watchers_never_open_the_catalog_or_receive_project_advice() {
    let mut chat = Transcript::default();
    startup(&mut chat, true, || {
        panic!("watcher must not read the catalog")
    });
    chat.apply_shared(event("inactive", 1));
    assert!(chat.lines.is_empty());
    chat.apply_shared(AgentEvent::Notice("ordinary session notice".into()));
    assert_eq!(chat.lines.len(), 1);
}

#[test]
fn pack_notices_do_not_echo_untrusted_diagnostics_or_unrecognized_instructions() {
    let mut chat = Transcript::default();
    startup(&mut chat, false, || Err("PRIVATE\n\x1b".into()));
    chat.apply(event("PRIVATE fake command", 1));
    let mut forged = event("misfires", 1);
    if let AgentEvent::PackNotice { pack, .. } = &mut forged {
        *pack = "PRIVATE\nfake command".into();
    }
    chat.apply(forged);
    assert_eq!(chat.lines.len(), 1);
    for l in [English, Chinese] {
        let output = text(&chat, l);
        assert!(!output.is_empty());
        assert!(!output.contains("PRIVATE") && !output.contains("fake command"));
    }
}

#[test]
fn pack_notices_reappear_if_undo_removed_the_original_notice() {
    let mut chat = Transcript::default();
    chat.apply(AgentEvent::Checkpoint { message: 1 });
    chat.apply(event("misfires", 2));
    chat.apply(AgentEvent::Rewound { message: 1 });
    assert!(!text(&chat, English).contains("cart v2"));
    chat.apply(event("misfires", 2));
    assert_eq!(text(&chat, English).matches("cart v2").count(), 1);
}
