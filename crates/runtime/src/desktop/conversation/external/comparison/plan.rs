//! Freeze the project requirements before any worker runs.
use super::*;
use crate::desktop::{PreflightCriterion, PreflightMark};

pub(super) struct Plan {
    pub project: String,
    pub path: PathBuf,
    pub goal: String,
    pub workers: Vec<Worker>,
    pub checks: Vec<Check>,
    pub criteria: Vec<PreflightCriterion>,
    pub base: ComparisonBase,
}

pub(super) struct Worker {
    pub who: ExecutorId,
    pub installation: String,
    pub context: Context,
}

pub(super) fn view(desktop: &Desktop, project: &str, path: &Path) -> Result<ComparisonView> {
    let programs = desktop.programs(path, ExecutorId::All, false);
    let executors = programs
        .options
        .into_iter()
        .filter(|o| o.id != ExecutorId::Native)
        .collect::<Vec<_>>();
    let key = credential(&desktop.access)?;
    let required = crate::verification::configured(path, true, &[], &key).map_err(reason)?;
    let mut criteria = required
        .iter()
        .map(|c| PreflightCriterion {
            choice: None,
            name: c.requirement.clone(),
            how: c.command.clone(),
            mark: PreflightMark::Folder,
            from: crate::verification::CONFIG.into(),
        })
        .collect::<Vec<_>>();
    let hooks =
        crate::hooks::load(desktop.access.consent.config_root(), path, &key).map_err(reason)?;
    for check in hooks.optional_checks() {
        if !required.iter().any(|c| c.requirement == check.requirement) {
            criteria.push(PreflightCriterion {
                choice: Some(format!("check-{}", check.requirement)),
                name: check.requirement,
                how: check.command,
                mark: PreflightMark::You,
                from: "hooks.json".into(),
            });
        }
    }
    let content = serde_json::to_vec(&(project, &executors, &criteria))
        .map_err(|_| refused("invalid_preview"))?;
    Ok(ComparisonView {
        executors,
        criteria,
        revision: hex::encode(Sha256::digest(content)),
        run: None,
    })
}

impl Desktop {
    pub(in crate::desktop) fn compare(
        &self,
        project: String,
        text: String,
        executors: Vec<ExecutorId>,
        selection: Selection,
    ) -> Result<ActionResult> {
        if text.trim().is_empty()
            || text.len() > 128 * 1024
            || redact(&text, &credential(&self.access)?) != text
        {
            return Err(refused("invalid_goal"));
        }
        if !(2..=3).contains(&executors.len())
            || executors.iter().enumerate().any(|(i, who)| {
                matches!(who, ExecutorId::Native | ExecutorId::All) || executors[..i].contains(who)
            })
        {
            return Err(refused("operation_unavailable"));
        }
        let path = self.access.recent_project(&project).map_err(reason)?;
        self.tasks.space(&self.access, &path)?;
        let mut menu = view(self, &project, &path)?;
        if menu.revision != selection.revision
            || selection
                .omit
                .iter()
                .any(|key| !menu.criteria.iter().any(|c| c.choice.as_ref() == Some(key)))
        {
            return Ok(ActionResult::Stale);
        }
        menu.criteria.retain(|c| {
            c.choice
                .as_ref()
                .is_none_or(|k| !selection.omit.contains(k))
        });
        if menu.criteria.is_empty() {
            return Err(refused("operation_unavailable"));
        }
        let checks = menu
            .criteria
            .iter()
            .map(|c| Check {
                requirement: c.name.clone(),
                command: c.how.clone(),
            })
            .collect::<Vec<_>>();
        let mut workers = vec![];
        for who in executors {
            let mut preview =
                self.preview(&path, &project, &text, &selection.omit, (true, who), true)?;
            if !preview
                .required
                .iter()
                .chain(&preview.optional)
                .eq(checks.iter())
            {
                return Ok(ActionResult::Stale);
            }
            // A comparison never opts in to optional recalled memory. Pack restrictions remain active.
            preview.context.memory.clear();
            workers.push(Worker {
                who,
                installation: preview
                    .installation
                    .ok_or_else(|| refused("executor_missing"))?,
                context: preview.context,
            });
        }
        let base =
            ComparisonBase::load(&self.access, &path).map_err(|_| refused("invalid_preview"))?;
        self.launch_comparison(
            Plan {
                project,
                path,
                goal: text,
                checks,
                criteria: menu.criteria,
                workers,
                base,
            },
            |who, client, path, task, owner| match who {
                ExecutorId::Dsh => client.local_dsh(path, task, owner),
                ExecutorId::Pi => client.local_pi(path, task, owner),
                ExecutorId::Codex => client.codex(path, task, owner, 4),
                _ => Err(io::Error::other("Unsupported executor")),
            },
        )
    }
}

#[cfg(test)]
impl Plan {
    pub(super) fn fixture(
        access: &CloudAccess,
        project: String,
        path: PathBuf,
        check: Check,
    ) -> io::Result<Self> {
        let base = ComparisonBase::load(access, &path)?;
        Ok(Self {
            project,
            path,
            base,
            goal: "Record a field".into(),
            criteria: vec![PreflightCriterion {
                choice: None,
                name: check.requirement.clone(),
                how: check.command.clone(),
                mark: PreflightMark::Folder,
                from: "session".into(),
            }],
            checks: vec![check],
            workers: [ExecutorId::Dsh, ExecutorId::Pi]
                .into_iter()
                .map(|who| Worker {
                    who,
                    installation: "test".into(),
                    context: Context {
                        ask: true,
                        ..Default::default()
                    },
                })
                .collect(),
        })
    }
}
