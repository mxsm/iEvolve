use super::*;
use crate::{
    Language::{self, Chinese, English},
    transcript::Entry,
};
use ievolve_runtime::pack::Measurements;

fn sample(number: i64, triggered: bool, wrong: bool, unchanged: Option<bool>) -> PackUse {
    PackUse {
        number,
        pack: "cart".into(),
        version: 2,
        effect_claim: "unproven".into(),
        measured: Measurements {
            triggered,
            skips: 2,
            findings: u64::from(triggered),
            extra_ms: 10,
            extra_tokens: 3,
            estimated_tokens: 4,
            unchanged,
        },
        wrong,
        created_at: 0,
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
fn packs_stats_deduplicates_misfires_and_keeps_token_sources_separate() {
    let uses = vec![
        sample(13, true, true, Some(true)),
        sample(12, true, false, None),
        sample(11, true, false, Some(true)),
        sample(10, false, false, None),
    ];
    let mut chat = Transcript::default();
    stats(&mut chat, "cart", Ok(uses));
    for l in [English, Chinese] {
        let rows = text(&chat, l);
        for expected in [
            l.text("Triggers 3", "触发 3"),
            l.text("Skips 8", "跳过 8"),
            l.text("Findings 3", "发现问题 3"),
            l.text("Misfires 2", "误触发 2"),
            l.text("Marked wrong 1", "用户标记 1"),
            l.text("Matched paths unchanged 2", "命中路径未改动 2"),
            l.text("Inferred misfire", "推断为误触发"),
            l.text("counts once", "只计一次"),
            "40 ms",
            l.text("Measured tokens 12", "实测词元 12"),
            l.text("Estimated tokens 16", "估算词元 16"),
            "#13",
            "#12",
            "#11",
            "#10",
            "cart v2",
            "UTC",
            l.text("Path changes unknown", "路径改动未知"),
            l.text("Skipped", "已跳过"),
            "/packs wrong <id> <number>",
        ] {
            assert!(rows.contains(expected), "{expected}\n{rows}");
        }
        assert!(rows.find("#10") < rows.find("#13"));
        assert!(
            rows.matches(l.text("Benefit unproven", "效果尚未证实"))
                .count()
                >= 5
        );
    }
}

#[test]
fn packs_stats_limits_recent_rows_but_totals_include_older_versions() {
    let mut uses: Vec<_> = (1..=12)
        .rev()
        .map(|n| sample(n, true, false, Some(false)))
        .collect();
    uses[0].effect_claim = "positive".into();
    uses[0].measured.extra_ms = u64::MAX;
    uses[11].version = 1;
    uses[11].wrong = true;
    let mut chat = Transcript::default();
    stats(&mut chat, "cart", Ok(uses));
    let ms = format!("{} ms", u128::from(u64::MAX) + 110);
    for l in [English, Chinese] {
        let rows = text(&chat, l);
        assert!(!rows.contains("#1 ·") && !rows.contains("#2 ·"));
        for part in [
            "#3 ·",
            "#12 ·",
            &ms,
            l.text("Triggers 12", "触发 12"),
            l.text("Misfires 1", "误触发 1"),
            l.text("Benefit proven", "效果已证实"),
            l.text("Benefit varies by record", "效果因记录而异"),
        ] {
            assert!(rows.contains(part), "{part}\n{rows}");
        }
    }
}

#[test]
fn packs_stats_handles_empty_and_unavailable_records_without_private_details() {
    for result in [Ok(vec![]), Err("PRIVATE\n\x1b".into())] {
        let mut chat = Transcript::default();
        stats(&mut chat, "cart", result);
        for l in [English, Chinese] {
            let row = text(&chat, l);
            assert!(row.contains(l.text("Benefit unavailable", "效果未知")));
            assert!(!row.contains("PRIVATE"));
        }
    }
}

#[test]
fn packs_wrong_requires_write_permission_and_passes_the_exact_trigger_once() {
    let mut blocked = Transcript::default();
    wrong(&mut blocked, PermissionMode::ReadOnly, "cart", 4, |_, _| {
        panic!("read-only write")
    });
    for l in [English, Chinese] {
        assert!(text(&blocked, l).contains(l.text("Read-only", "只读")));
    }
    for mode in [PermissionMode::Ask, PermissionMode::Auto] {
        let mut chat = Transcript::default();
        let mut called = false;
        wrong(&mut chat, mode, "cart", 4, |id, n| {
            called = true;
            assert_eq!((id, n), ("cart", 4));
            Ok(sample(4, true, true, Some(false)))
        });
        assert!(called);
        for l in [English, Chinese] {
            let row = text(&chat, l);
            for expected in [
                "#4",
                "cart v2",
                l.text("Marked wrong", "用户标记"),
                l.text("Benefit unproven", "效果尚未证实"),
            ] {
                assert!(row.contains(expected), "{expected}\n{row}");
            }
        }
    }
}

#[test]
fn packs_wrong_does_not_claim_success_or_echo_private_error_details() {
    let mut chat = Transcript::default();
    wrong(&mut chat, PermissionMode::Ask, "cart", 7, |_, _| {
        Err("PRIVATE\n\x1b".into())
    });
    for l in [English, Chinese] {
        let row = text(&chat, l);
        assert!(row.contains("/packs stats <id>"));
        assert!(!row.contains("PRIVATE") && !row.contains(l.text("Marked wrong", "用户标记")));
    }
}
