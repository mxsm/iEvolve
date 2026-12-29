//! Only the real terminal can authorize a trial in the disposable demonstration.
use super::Test;
use crate::{CloudAccess, eval::Report, pack::DecisionRecord};
use ievolve_store::packs::ApprovalTarget;
use serde::{Deserialize, Serialize};
use std::{fs, io::Write, path::Path};

const COMMAND: &str = "python3 -B reader_check.py";

pub(super) fn refused(owner: &CloudAccess, project: &Path, dir: &Path) -> Test {
    use std::io::IsTerminal;
    let versions = owner.pack_versions(project)?;
    let [v] = versions.as_slice() else {
        return Err("Expected one rejected trial request".into());
    };
    assert_eq!(v.state, "draft");
    assert!(reviewed(owner, project).is_err());
    let error = owner
        .approve_pack(project, &v.id, Some(v.version))
        .err()
        .ok_or("unexpected trial")?;
    let tty = std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
    assert_eq!(
        error,
        if tty {
            "This version did not pass behavior verification."
        } else {
            "An interactive terminal is required for pack approval."
        }
    );
    eprintln!("Demonstration approval refused: {error}");
    assert!(owner.rollback_pack(project, &v.id).is_err());
    assert!(owner.pack_decisions(project, &v.id)?.is_empty());
    assert!(owner.project_store(project)?.active_packs()?.is_empty());
    for file in [
        "approval.json",
        "fresh.json",
        "rollback.json",
        "reverted.json",
    ] {
        assert!(!dir.join(file).try_exists()?);
    }
    Ok(())
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Projection {
    demonstration: bool,
    action: String,
    actor: String,
    pack: String,
    version: u32,
    content_sha: String,
    report: i64,
    report_revision: i64,
    command: String,
    effect_claim: String,
    // A rollback must explicitly record an empty selection.
    #[serde(deserialize_with = "Deserialize::deserialize")]
    selected: Option<u32>,
}

impl Projection {
    fn expected(target: &ApprovalTarget, action: &str) -> Self {
        let version = &target.version;
        Self {
            demonstration: true,
            action: action.into(),
            actor: "user".into(),
            pack: version.id.clone(),
            version: version.version,
            content_sha: version.content_sha.clone(),
            report: target.run,
            report_revision: target.revision,
            command: COMMAND.into(),
            effect_claim: "unproven".into(),
            selected: (action == "approve").then_some(version.version),
        }
    }

    fn require(&self, bytes: &[u8]) -> Test {
        let saved: Self = serde_json::from_slice(bytes).map_err(|_| "Invalid recorded decision")?;
        if saved != *self {
            return Err("Recorded decision does not match the reviewed pack and report".into());
        }
        Ok(())
    }

    fn preflight(&self, file: &Path) -> Test {
        if !cfg!(feature = "live") || file.try_exists()? {
            return Err("Live decisions require a new recording".into());
        }
        Ok(())
    }

    fn observed(record: &DecisionRecord) -> Test<Self> {
        if record.approval_id.is_none()
            || record.selected_effect_claim.as_deref()
                != record.selected.map(|_| record.effect_claim.as_str())
        {
            return Err("Missing approval or inconsistent benefit claim".into());
        }
        Ok(Self {
            demonstration: true,
            action: record.action.clone(),
            actor: record.actor.clone(),
            pack: record.pack.clone(),
            version: record.version,
            content_sha: record.content_sha.clone(),
            report: record.report.ok_or("Missing decision report")?,
            report_revision: record.report_revision.ok_or("Missing decision revision")?,
            command: COMMAND.into(),
            effect_claim: record.effect_claim.clone(),
            selected: record.selected,
        })
    }

    fn save(&self, path: &Path) -> Test {
        let mut file = fs::File::create_new(path)?;
        serde_json::to_writer_pretty(&mut file, self)?;
        writeln!(file)?;
        Ok(())
    }
}

// Resolve the authenticated comparison in this run. Recorded JSON never supplies
// an evaluation, a command to execute or an identifier for a store lookup.
fn reviewed(owner: &CloudAccess, project: &Path) -> Test<ApprovalTarget> {
    let versions = owner.pack_versions(project)?;
    let [version] = versions.as_slice() else {
        return Err("Expected exactly one order event pack version".into());
    };
    let bundle = owner.show_pack(project, &version.id, Some(version.version))?;
    let pack = crate::pack::parse(&bundle.source)?;
    if version.review_id.is_none()
        || version.offer_id.is_none()
        || !pack.commands().eq([("regression", COMMAND)])
        || !pack.matches_path("messages/payment_captured.py")
        || pack.matches_path("internal/dispatch.py")
    {
        return Err("Unexpected demonstration pack".into());
    }
    let store = owner.project_store(project)?;
    let target = store.approval_target(&version.id, version.version)?;
    let saved = store.evaluation_run(target.run)?;
    let report = Report::from_saved(version, &saved)?;
    super::comparison::require_verified(&report.decision)?;
    if target.version != *version || target.revision != saved.revision {
        return Err("Unexpected pack or report revision".into());
    }
    Ok(target)
}

pub(super) fn approve(owner: &CloudAccess, project: &Path, dir: &Path, live: bool) -> Test {
    let target = reviewed(owner, project)?;
    let id = &target.version.id;
    if !matches!(target.version.state.as_str(), "draft" | "practiced")
        || target.active.is_some()
        || !owner.pack_decisions(project, id)?.is_empty()
    {
        return Err("Expected a draft awaiting its first decision".into());
    }
    let file = dir.join("approval.json");
    let approval = Projection::expected(&target, "approve");
    let approved = if live {
        approval.preflight(&file)?;
        eprintln!("Order event demonstration. Review this trial for the temporary project.");
        owner.approve_pack(project, id, Some(target.version.version))?
    } else {
        // Replay only the recorded transition in the test's disposable store.
        // The local evaluator supplied the target, receipts and verified verdict.
        approval.require(&fs::read(&file)?)?;
        let store = owner.project_store(project)?;
        let run = store.evaluation_run(target.run)?;
        store.approve_pack(&target, &run, false)?
    };
    let history = owner.pack_decisions(project, id)?;
    let [record] = history.as_slice() else {
        return Err("Expected one approval".into());
    };
    let observed = Projection::observed(record)?;
    if observed != approval
        || approved.state != "canary"
        || owner.project_store(project)?.active_packs()? != [approved]
    {
        return Err("Trial does not match the user's approval".into());
    }
    if live {
        observed.save(&file)?;
    }
    approval.require(&fs::read(file)?)
}

pub(super) fn rollback(owner: &CloudAccess, project: &Path, dir: &Path, live: bool) -> Test {
    let target = reviewed(owner, project)?;
    let id = &target.version.id;
    let history = owner.pack_decisions(project, id)?;
    let [approval] = history.as_slice() else {
        return Err("Expected one approval before rollback".into());
    };
    if target.active != Some(target.version.version)
        || target.decision != approval.approval_id
        || Projection::observed(approval)? != Projection::expected(&target, "approve")
    {
        return Err("The selected trial changed before rollback".into());
    }
    let file = dir.join("rollback.json");
    let rollback = Projection::expected(&target, "rollback");
    if live {
        rollback.preflight(&file)?;
    } else {
        rollback.require(&fs::read(&file)?)?;
    }
    let result = owner.rollback_pack(project, id)?;
    let observed = Projection::observed(&result)?;
    let selected = owner.project_store(project)?.active_packs()?;
    if observed != rollback
        || result.approval_id != approval.approval_id
        || !selected.is_empty()
        || owner.pack_decisions(project, id)? != [approval.clone(), result]
    {
        return Err("Expected a user rollback leaving no selected pack".into());
    }
    if live {
        observed.save(&file)?;
    }
    rollback.require(&fs::read(file)?)
}

#[test]
fn replay_refuses_changed_decisions_before_granting_a_trial() -> Test {
    use serde_json::json;
    let expected = Projection {
        demonstration: true,
        action: "approve".into(),
        actor: "user".into(),
        pack: "sample".into(),
        version: 1,
        content_sha: "a".repeat(64),
        report: 2,
        report_revision: 3,
        command: COMMAND.into(),
        effect_claim: "unproven".into(),
        selected: Some(1),
    };
    expected.require(&serde_json::to_vec(&expected)?)?;
    for (field, replacement) in [
        ("demonstration", json!(false)),
        ("action", json!("rollback")),
        ("actor", json!("rule")),
        ("pack", json!("other")),
        ("version", json!(2)),
        ("content_sha", json!("b".repeat(64))),
        ("report", json!(1)),
        ("report_revision", json!(4)),
        ("command", json!("python3 -B other.py")),
        ("effect_claim", json!("positive")),
        ("selected", json!(null)),
        ("unknown", json!(true)),
    ] {
        let mut wrong = serde_json::to_value(&expected)?;
        wrong[field] = replacement;
        assert!(
            expected.require(&serde_json::to_vec(&wrong)?).is_err(),
            "{field}"
        );
    }
    let rollback = Projection {
        action: "rollback".into(),
        selected: None,
        ..expected
    };
    let mut incomplete = serde_json::to_value(&rollback)?;
    incomplete
        .as_object_mut()
        .ok_or("Expected decision object")?
        .remove("selected")
        .ok_or("Missing selection")?;
    assert!(rollback.require(&serde_json::to_vec(&incomplete)?).is_err());
    Ok(())
}
