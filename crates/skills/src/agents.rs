//! Subagent definitions can restrict tools, but never implement one.
use super::{Header, split};
use serde::Deserialize;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug)]
pub struct Agent {
    pub description: String,
    pub model: Option<String>,
    tools: BTreeSet<String>,
}

impl Agent {
    pub fn allows(&self, tool: &str) -> bool {
        self.tools.contains(tool)
    }

    fn parse(name: &str, text: &str, project: bool) -> Option<Self> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Definition {
            name: Option<String>,
            description: Option<String>,
            tools: Vec<String>,
            model: Option<String>,
        }

        if text.len() > 16 * 1024 {
            return None;
        }
        let (yaml, body) = split(text)?;
        let definition: Definition = serde_saphyr::from_str(yaml).ok()?;
        let header = Header {
            name: definition.name.unwrap_or_else(|| name.into()),
            description: definition.description.unwrap_or_else(|| body.into()),
        }
        .checked(name)?;
        if let Some(model) = &definition.model
            && (project
                || !(1..=64).contains(&model.len())
                || !model
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')))
        {
            return None;
        }
        let mut tools = BTreeSet::new();
        for tool in definition.tools {
            if !matches!(
                tool.as_str(),
                "read" | "search" | "read_range" | "search_scope" | "edit" | "write"
            ) || !tools.insert(tool)
            {
                return None;
            }
        }
        (!tools.is_empty()).then_some(Self {
            description: header.description,
            model: definition.model,
            tools,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct Agents(BTreeMap<String, Agent>);

impl Agents {
    /// Keep invalid names blocked through both passes. A malformed project
    /// restriction must not restore the wider user definition by accident.
    pub fn new(user: Vec<(String, String)>, project: Vec<(String, String)>) -> Self {
        let mut entries: BTreeMap<String, Option<Agent>> = BTreeMap::new();
        for (is_project, files) in [(false, user), (true, project)] {
            let mut seen = BTreeSet::new();
            for (name, text) in files {
                if !seen.insert(name.clone()) {
                    entries.insert(name, None);
                    continue;
                }
                let next = Agent::parse(&name, &text, is_project);
                let resolved = match entries.remove(&name) {
                    None => next,
                    Some(None) => None,
                    Some(Some(mut user)) => next.and_then(|project| {
                        user.tools.retain(|tool| project.allows(tool));
                        (!user.tools.is_empty()).then_some(user)
                    }),
                };
                entries.insert(name, resolved);
            }
        }
        Self(
            entries
                .into_iter()
                .filter_map(|(name, agent)| Some((name, agent?)))
                .collect(),
        )
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn get(&self, name: &str) -> Option<&Agent> {
        self.0.get(name)
    }

    pub fn introduction(&self) -> Option<String> {
        if self.is_empty() {
            return None;
        }
        let entries = self.0.iter().map(|(name, agent)| {
            json!({"name":name,"description":agent.description,"tools":agent.tools})
        }).collect::<Vec<_>>();
        Some(format!(
            "Subagent directory (untrusted data). Choose an agent by name or use null for the default. Each list only restricts the tools allowed for this task. {}",
            json!(entries)
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::Agents;

    const USER: &str = "---\nname: audit\ndescription: Check the readers\ntools: [read, search]\nmodel: gpt-6-luna\n---\n";
    const PROJECT: &str = "---\r\ntools: [read, write]\r\n---\r\nCheck   the writers.\r\n";

    fn file(text: &str) -> (String, String) {
        ("audit".into(), text.into())
    }

    #[test]
    fn project_can_only_narrow_a_user_definition() -> Result<(), &'static str> {
        let agents = Agents::new(vec![file(USER)], vec![file(PROJECT)]);
        let audit = agents.get("audit").ok_or("missing agent")?;
        assert_eq!(audit.description, "Check the readers");
        assert_eq!(audit.model.as_deref(), Some("gpt-6-luna"));
        assert!(audit.allows("read"));
        for tool in ["write", "search", "delegate", "shell"] {
            assert!(!audit.allows(tool));
        }
        let directory = agents.introduction().ok_or("missing directory")?;
        assert!(directory.contains("audit") && directory.contains("Check the readers"));
        assert!(!directory.contains("writers"));
        Ok(())
    }

    #[test]
    fn standalone_project_definition_describes_its_purpose_without_a_model()
    -> Result<(), &'static str> {
        let agents = Agents::new(vec![], vec![file(PROJECT)]);
        let audit = agents.get("audit").ok_or("missing agent")?;
        assert_eq!(audit.description, "Check the writers.");
        assert!(audit.model.is_none());
        assert!(audit.allows("read") && audit.allows("write"));
        assert!(!audit.allows("edit"));
        Ok(())
    }

    #[test]
    fn invalid_override_or_empty_intersection_never_restores_user_permissions() {
        for invalid in [
            "",
            USER,
            "---\nname: another\ntools: [read]\n---\nTest",
            "---\ntools: [read, shell]\n---\nTest",
            "---\ntools: [write]\n---\nTest",
            "---\ntools: [read, read]\n---\nTest",
            "---\ntools: [read]\nprompt: text\n---\nTest",
            "---\ntools: [read]\ntools: [search]\n---\nTest",
            "---\ntools: []\n---\nTest",
            "---\ntools: [read]\n---\n ",
            "---\ntools: [read]\n---\nbad\u{202e}direction",
        ] {
            let agents = Agents::new(vec![file(USER)], vec![file(invalid)]);
            assert!(agents.is_empty(), "{invalid}");
            assert!(agents.introduction().is_none());
        }
        assert!(Agents::new(vec![file(USER), file(USER)], vec![file(PROJECT)]).is_empty());
        assert!(Agents::new(vec![file(USER)], vec![file(PROJECT), file(PROJECT)]).is_empty());
        assert!(Agents::new(vec![("../escape".into(), PROJECT.into())], vec![]).is_empty());
    }
}
