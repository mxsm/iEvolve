//! A desktop review has the same report, command decisions and final question
//! as a terminal review. Only the trusted live dialog can supply the answers.
use super::{catalog, preview_in, terminal};
use crate::{
    CloudAccess,
    desktop::{Dialog, PackBehavior, PackComparison, PackProgress, PackStep, ProjectPack},
    eval::{Arm, Behavior, Benefit, Outcome, Report},
};
use ievolve_store::{Store, redact::redact};
use secrecy::SecretString;
use std::path::Path;

const UNAVAILABLE: &str = "pack_unavailable";

// Compare only paired observations. A missing arm cannot count as a failure.
fn comparison(report: &Report) -> Result<PackComparison, &'static str> {
    let mut pairs = std::collections::BTreeMap::new();
    for receipt in &report.receipts {
        let passed = match receipt.outcome {
            Outcome::Passed => true,
            Outcome::Failed => false,
            Outcome::Missing(_) => continue,
        };
        let pair = pairs.entry(receipt.task).or_insert((None, None));
        match receipt.arm {
            Arm::B => pair.0 = Some(passed),
            Arm::D => pair.1 = Some(passed),
            _ => {}
        }
    }
    let mut summary = PackComparison {
        observed: 0,
        planned: u32::try_from(report.pairs.planned).map_err(|_| UNAVAILABLE)?,
        baseline: 0,
        candidate: 0,
        behavior: match report.decision.behavior {
            Behavior::Verified => PackBehavior::Verified,
            Behavior::Failed => PackBehavior::Failed,
            Behavior::InsufficientEvidence => PackBehavior::Insufficient,
        },
    };
    for (baseline, candidate) in pairs.into_values() {
        if let (Some(b), Some(d)) = (baseline, candidate) {
            summary.observed += 1;
            summary.baseline += u32::from(b);
            summary.candidate += u32::from(d);
        }
    }
    Ok(summary)
}

impl CloudAccess {
    pub(crate) fn desktop_packs(
        &self,
        store: &Store,
        key: &SecretString,
    ) -> Result<Vec<ProjectPack>, &'static str> {
        let active = store.active_packs().map_err(|_| UNAVAILABLE)?;
        let mut rows = vec![];
        for version in store.pack_versions().map_err(|_| UNAVAILABLE)? {
            let source = catalog::read(store, &version).map_err(|_| UNAVAILABLE)?;
            let selected = active.contains(&version);
            let report = store
                .latest_evaluation_run(&version.id, version.version)
                .map_err(|_| UNAVAILABLE)?
                .map(|saved| Report::from_saved(&version, &saved))
                .transpose()
                .map_err(|_| UNAVAILABLE)?;
            let proven = report.as_ref().is_some_and(|report| {
                report.decision.behavior == Behavior::Verified
                    && report.decision.benefit == Benefit::Proven
            }) && (!selected || version.effect_claim == "positive");
            // No prompts, candidate repairs or sealed questions cross IPC.
            let evaluation = match &report {
                None => String::new(),
                Some(r) => serde_json::to_string_pretty(&serde_json::json!({
                    "report": r.id, "date": r.date, "model": r.model, "effort": r.effort,
                    "executor": r.executor, "results": r.decision, "pairs": r.pairs,
                    "current_model": self.selection.clone().unwrap_or_default().model,
                }))
                .map_err(|_| UNAVAILABLE)?,
            };
            let activate = selected && version.state == "canary";
            let review = preview_in(store, &version.id, Some(version.version), activate)
                .ok()
                .map(|_| {
                    if activate {
                        PackStep::Activate
                    } else {
                        PackStep::Trial
                    }
                });
            let rejectable = !selected && matches!(version.state.as_str(), "draft" | "practiced");
            let trial = if activate {
                store
                    .approval_target(&version.id, version.version)
                    .ok()
                    .filter(|target| {
                        target.decision.is_some() && target.active == Some(version.version)
                    })
                    .map(|target| PackProgress {
                        triggered: target.uses,
                        required: ievolve_store::packs::TRIAL_USES,
                    })
            } else {
                None
            };
            rows.push(ProjectPack {
                comparison: report.as_ref().map(comparison).transpose()?,
                trial,
                id: version.id,
                version: version.version,
                title: redact(&version.title, key),
                stage: version.state,
                selected,
                proven,
                review,
                rejectable,
                skill: redact(&source.skill, key),
                policy: redact(&source.policy, key),
                checks: redact(&source.checks, key),
                evaluation: redact(&evaluation, key),
                origin: format!("{} · {}", redact(&version.source, key), version.content_sha),
            });
        }
        let stage = |row: &ProjectPack| match row.stage.as_str() {
            "draft" => 0,
            "practiced" => 1,
            "behavior_verified" => 2,
            "canary" => 3,
            "active" => 4,
            "suspended" => 5,
            "retired" => 6,
            _ => 7,
        };
        rows.sort_by(|a, b| (stage(a), &a.id, b.version).cmp(&(stage(b), &b.id, a.version)));
        Ok(rows)
    }

    pub(crate) fn desktop_pack_decision(
        &self,
        project: &Path,
        row: &ProjectPack,
        step: PackStep,
        dialog: &Dialog,
        key: &SecretString,
    ) -> Result<(), &'static str> {
        let preview = self
            .preview_decision(
                project,
                &row.id,
                Some(row.version),
                step == PackStep::Activate,
            )
            .map_err(|_| "pack_review_changed")?;
        let mut bytes = Vec::new();
        terminal::review(&mut bytes, project, &preview).map_err(|_| UNAVAILABLE)?;
        let details = String::from_utf8(bytes).map_err(|_| UNAVAILABLE)?;
        if redact(&details, key) != details {
            return Err("invalid_preview");
        }
        for question in terminal::questions(
            &preview.commands,
            preview.report.decision.benefit,
            &row.id,
            row.version,
            preview.confirm,
        ) {
            if redact(&question, key) != question {
                return Err("invalid_preview");
            }
            if !dialog
                .review(&question, &details)
                .map_err(|_| "invalid_prompt")?
            {
                return Err("approval_declined");
            }
        }
        self.commit_decision(project, &preview)
            .map_err(|_| "pack_review_changed")?;
        Ok(())
    }
}
