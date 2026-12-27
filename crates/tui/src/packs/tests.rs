use super::*;
use crate::{
    Language::{Chinese, English},
    transcript::Entry,
};
use ievolve_runtime::pack::Version;

#[test]
fn packs_list_distinguishes_a_stale_approval_from_a_selected_version() {
    let mut item = PackStatus {
        selected: false,
        current_model: "current-model".into(),
        evaluation_model: None,
        version: Version {
            id: "cart".into(),
            title: "Cart title\nFake status\u{202e}\x1b".into(),
            version: 4,
            content_sha: "a".repeat(64),
            parent_version: Some(3),
            source: "user".into(),
            offer_id: None,
            review_id: None,
            state: "canary".into(),
            effect_claim: "unproven".into(),
            created_at: 0,
        },
    };
    for l in [English, Chinese] {
        let row = status(&item, l);
        for value in [
            "cart v4",
            l.text("Trial", "试用"),
            l.text("Not selected", "未选用"),
            l.text("Benefit unproven", "效果尚未证实"),
        ] {
            assert!(row.contains(value), "{row}");
        }
        assert!(!row.contains(['\u{202e}', '\x1b']) && !row.contains("\nFake status"));
        assert!(!row.contains("current-model"));
    }
    item.selected = true;
    item.version.state = "active".into();
    item.version.effect_claim = "positive".into();
    for l in [English, Chinese] {
        let row = status(&item, l);
        assert!(row.contains(l.text("Selected", "已选用")));
        assert!(row.contains(l.text("Benefit proven", "效果已证实")));
    }
    item.evaluation_model = Some(item.current_model.clone());
    assert!(!status(&item, English).contains("Model mismatch"));
    item.current_model = "current-model\nFake status".into();
    item.evaluation_model = Some("evaluation-model\x1b\u{202e}".into());
    for l in [English, Chinese] {
        let row = status(&item, l);
        for text in [
            l.text("Model mismatch", "模型不一致"),
            "current-model",
            "evaluation-model",
            l.text("Benefit proven", "效果已证实"),
        ] {
            assert!(row.contains(text), "{row}");
        }
        assert!(!row.contains(['\u{202e}', '\x1b']) && !row.contains("\nFake status"));
    }
}

#[test]
fn packs_history_separates_the_decision_and_resulting_selection() {
    let mut record = DecisionRecord {
        pack: "cart".into(),
        version: 2,
        content_sha: "ab".repeat(32),
        action: "rollback".into(),
        actor: "user".into(),
        created_at: 0,
        approval_id: Some("cd".repeat(16)),
        report: Some(17),
        report_revision: Some(3),
        review: Some(9),
        evidence: vec![12, 13],
        selected: Some(1),
        effect_claim: "unproven".into(),
        selected_effect_claim: Some("positive".into()),
        reason: Some("Review this\nInjected\u{202e}\x1b".into()),
    };
    for l in [English, Chinese] {
        let text = decision(&record, l);
        for value in [
            "cart v2",
            "1970-01-01",
            "UTC",
            &record.content_sha,
            "v1",
            "#17",
            "#9",
            "#12",
            "#13",
            l.text("Rolled back", "已回退"),
            l.text("User", "用户"),
            l.text("Benefit unproven", "效果尚未证实"),
            l.text("Benefit proven", "效果已证实"),
            l.text("Revision 3", "修订 3"),
            "Review this",
        ] {
            assert!(text.contains(value), "{value}\n{text}");
        }
        assert!(!text.contains(['\u{202e}', '\x1b']) && !text.contains("\nInjected"));
    }
    record.selected = None;
    record.selected_effect_claim = None;
    record.action = "disable".into();
    let disabled = decision(&record, English);
    assert!(disabled.contains("Disabled") && disabled.contains("No version selected"));
    assert!(!disabled.contains("Benefit proven"));
    record.reason = Some("evidence_removed".into());
    assert!(decision(&record, Chinese).contains("evidence_removed"));
    record.actor = "rule".into();
    for l in [English, Chinese] {
        let automatic = decision(&record, l);
        assert!(automatic.contains(l.text("Automatic", "自动")));
        assert!(automatic.contains(l.text("evidence was removed", "依据已删除")));
        assert!(!automatic.contains("evidence_removed"));
    }
}

#[test]
fn packs_help_explains_stats_and_wrong_while_approval_stays_in_the_cli() {
    let mut chat = Transcript::default();
    help(&mut chat);
    for l in [English, Chinese] {
        let text = chat
            .lines
            .iter()
            .filter_map(|entry| match entry {
                Entry::Label { text, .. } => Some(text.render(l).into_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        for command in [
            "/packs history <id>",
            "/packs stats <id>",
            "/packs wrong <id> <number>",
            "ievolve pack approve <id> [version]",
            "ievolve pack confirm <id> [version]",
            "ievolve pack reject <id> <version> <reason>",
            "ievolve pack disable <id>",
            "ievolve pack rollback <id>",
            "ievolve pack history <id>",
        ] {
            assert!(text.contains(command), "{command}\n{text}");
        }
    }
}
