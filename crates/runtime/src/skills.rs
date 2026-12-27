use crate::CloudAccess;
use ievolve_core::{ModelRequest, RunError, Tool};
pub use ievolve_skills::COMMANDS as BUILTIN_COMMANDS;
use ievolve_skills::{Catalog, Header, Origin, Skill};
use ievolve_tools::SkillFile;
use std::{path::Path, sync::Arc};

pub(crate) const BUNDLED: &[(&str, &str)] =
    &[("explain-code", include_str!("skills/explain-code/SKILL.md"))];

impl CloudAccess {
    pub fn skills(&self, project: &Path) -> Vec<String> {
        self.catalog(project).list()
    }

    pub fn is_skill(&self, project: &Path, name: &str) -> bool {
        self.catalog(project).contains(name)
    }

    fn catalog(&self, project: &Path) -> Catalog {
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
        let catalog = Arc::new(self.catalog(project));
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
            tools.push(catalog.tool()?);
        }
        if let Some(name) = goal
            .split_whitespace()
            .next()
            .and_then(|s| s.strip_prefix('/'))
            && catalog.contains(name)
        {
            context.push(catalog.load(name).ok_or_else(|| RunError {
                code: "skill_unavailable".into(),
            })?);
        }
        Ok(context)
    }
}
