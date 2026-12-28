use crate::CloudAccess;
use ievolve_core::{ModelRequest, RunError, Tool};
pub use ievolve_skills::COMMANDS as BUILTIN_COMMANDS;
use ievolve_skills::{Catalog, Header, Origin, Skill};
use ievolve_store::consent::SkillMode;
use ievolve_tools::SkillFile;
use std::{path::Path, sync::Arc};

pub(crate) const BUNDLED: &[(&str, &str)] =
    &[("explain-code", include_str!("skills/explain-code/SKILL.md"))];

impl CloudAccess {
    pub fn skills(&self, project: &Path) -> Vec<String> {
        self.available_skills(project).unwrap_or_default().list()
    }

    pub fn is_skill(&self, project: &Path, name: &str) -> bool {
        self.available_skills(project)
            .is_ok_and(|c| c.contains(name))
    }

    fn available_skills(&self, project: &Path) -> Result<Catalog, RunError> {
        let modes = self.consent.skill_modes(project).map_err(|_| RunError {
            code: "skill_unavailable".into(),
        })?;
        let mut catalog = self.catalog(project);
        catalog.retain(|name| modes.get(name) != Some(&SkillMode::Off));
        Ok(catalog)
    }

    pub(crate) fn catalog(&self, project: &Path) -> Catalog {
        let mut catalog = Catalog::default();
        for &(name, text) in self.bundled_skills {
            if let Some(header) = Header::parse(name, text) {
                catalog.add(Skill {
                    header,
                    origin: Origin::Builtin,
                    location: format!("builtin/{name}/SKILL.md"),
                    read: Arc::new(move |_| Some(text.into())),
                });
            }
        }
        for (origin, files) in [
            (Origin::User, SkillFile::user(self.consent.config_root())),
            (Origin::Project, SkillFile::project(project)),
        ] {
            for file in files {
                if let Some(header) = Header::parse(file.name(), file.header()) {
                    let location = match origin {
                        Origin::User => format!("user/{}", file.path()),
                        _ => file.path().into(),
                    };
                    catalog.add(Skill {
                        header,
                        origin,
                        location,
                        read: Arc::new(move |script| match script {
                            Some(name) => file.script(name),
                            None => file.read(),
                        }),
                    });
                }
            }
        }
        catalog
    }

    pub(crate) fn skill_context(
        &self,
        project: &Path,
        history: Option<&ModelRequest>,
        goal: &str,
        tools: &mut Vec<Arc<dyn Tool>>,
    ) -> Result<Vec<String>, RunError> {
        let modes = self.consent.skill_modes(project).map_err(|_| RunError {
            code: "skill_unavailable".into(),
        })?;
        let mut catalog = self.catalog(project);
        let named = goal
            .split_whitespace()
            .next()
            .and_then(|s| s.strip_prefix('/'))
            .filter(|name| modes.get(*name) != Some(&SkillMode::Off) && catalog.contains(name))
            .map(|name| {
                catalog.load(name).ok_or_else(|| RunError {
                    code: "skill_unavailable".into(),
                })
            })
            .transpose()?;
        catalog.retain(|name| modes.get(name).copied().unwrap_or_default() == SkillMode::Auto);
        let catalog = Arc::new(catalog);
        let mut context = vec![];
        let installed = if let Some(req) = history {
            req.tools.iter().any(|t| {
                serde_json::from_str::<serde_json::Value>(t.get())
                    .is_ok_and(|d| d["name"] == "load_skill")
            })
        } else if let Some(list) = catalog.introduction() {
            context.push(list);
            true
        } else {
            false
        };
        if installed {
            let config = self.consent.clone();
            let path = project.to_owned();
            tools.push(catalog.guarded_tool(move |name| {
                config.skill_modes(&path).is_ok_and(|modes| {
                    modes.get(name).copied().unwrap_or_default() == SkillMode::Auto
                })
            })?);
        }
        context.extend(named);
        Ok(context)
    }
}
