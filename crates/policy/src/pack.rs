//! A capability pack describes extra requirements. Parsing cannot run a check,
//! approve a command, or change a task.
use super::Moment;
use serde::Deserialize;
use std::collections::BTreeMap;
pub mod trigger;

pub struct Pack {
    policy: Policy,
    matches: Vec<globset::GlobMatcher>,
    excluded: Vec<globset::GlobMatcher>,
    cases: Vec<Case>,
    commands: BTreeMap<String, String>,
    skill: String,
}

impl Pack {
    /// Use the trigger's compiled globs, including host case rules, to
    /// identify the exact files behind a path decision.
    pub fn matches_path(&self, path: &str) -> bool {
        !self.excludes_path(path) && self.matches.iter().any(|rule| rule.is_match(path))
    }

    fn excludes_path(&self, path: &str) -> bool {
        self.excluded.iter().any(|rule| rule.is_match(path))
    }

    pub fn id(&self) -> &str {
        &self.policy.id
    }
    pub fn title(&self) -> &str {
        &self.policy.title
    }
    pub fn version(&self) -> u32 {
        self.policy.version
    }
    pub fn cases(&self) -> &[Case] {
        &self.cases
    }
    pub fn check_count(&self) -> usize {
        self.commands.len()
    }
    /// Every command requires its own user decision, including unused entries.
    pub fn commands(&self) -> impl Iterator<Item = (&str, &str)> {
        self.commands
            .iter()
            .map(|(name, command)| (name.as_str(), command.as_str()))
    }
    pub fn actions(&self) -> &[Action] {
        &self.policy.action
    }
    pub fn command(&self, name: &str) -> Option<&str> {
        self.commands.get(name).map(String::as_str)
    }
    pub fn priority(&self) -> u16 {
        self.policy.priority
    }
    pub fn budget(&self) -> Budget {
        self.policy.budget
    }
    pub fn on_uncertain(&self) -> Uncertain {
        self.policy.trigger.on_uncertain
    }
    pub fn question(&self) -> Option<&str> {
        self.policy.trigger.question.as_deref()
    }
    pub fn skill(&self) -> &str {
        &self.skill
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    schema: u32,
    id: String,
    version: u32,
    title: String,
    #[serde(default)]
    priority: u16,
    #[serde(rename = "match")]
    trigger: Trigger,
    #[serde(default)]
    none_of: Exclusions,
    action: Vec<Action>,
    #[serde(default)]
    budget: Budget,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Trigger {
    paths: Vec<String>,
    question: Option<String>,
    #[serde(default)]
    on_uncertain: Uncertain,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Exclusions {
    paths: Vec<String>,
}

#[derive(Deserialize, Clone, Copy, Default)]
#[serde(rename_all = "snake_case")]
pub enum Uncertain {
    Apply,
    Skip,
    #[default]
    Ask,
}

#[derive(Deserialize, Default, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    pub extra_tokens: u32,
    pub extra_seconds: u32,
}

#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    InjectGuidance {
        at: Moment,
        text: String,
    },
    LoadSkill {
        at: Moment,
    },
    RequireEvidence {
        at: Moment,
        key: String,
        prompt: String,
    },
    RunCheck {
        at: Moment,
        check: String,
        on_missing: Missing,
    },
    LimitRetry {
        at: Moment,
        max: u32,
    },
}

#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Missing {
    ReportUnknown,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Checks {
    checks: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub paths: Vec<String>,
    pub applies: bool,
    pub reason: Option<String>,
}

fn invalid_policy(error: toml::de::Error) -> String {
    // Never copy input, unknown names, or command text into a diagnostic.
    let message = error.message();
    if message.starts_with("unknown field") {
        if message.contains("`permissions`") {
            return "policy.toml cannot grant permissions".into();
        }
        if message.contains("`acceptance`") {
            return "policy.toml cannot change acceptance criteria".into();
        }
        if message.contains("`command`") {
            return "a command belongs only in checks.toml".into();
        }
        return "unknown field in policy.toml".into();
    }
    "invalid policy.toml (check the schema, moment and action)".into()
}

fn text(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 4096 && !value.chars().any(char::is_control)
}

fn validate_skill(skill: &str, id: &str) -> Result<(), String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Metadata {
        name: String,
        description: String,
    }

    let invalid = "SKILL.md needs a matching name, a description and instructions";
    let header = ievolve_skills::Header::parse(id, skill).ok_or(invalid)?;
    let mut lines = skill.lines().skip(1);
    let fields = lines
        .by_ref()
        .take_while(|line| line.trim_end() != "---")
        .collect::<Vec<_>>()
        .join("\n");
    let meta: Metadata = serde_saphyr::from_str(&fields).map_err(|_| invalid)?;
    if meta.name != header.name
        || meta.description.trim().is_empty()
        || !lines.any(|line| !line.trim().is_empty())
    {
        return Err(invalid.into());
    }
    Ok(())
}

fn pattern(value: &str) -> Result<globset::GlobMatcher, String> {
    if !super::relative(value) || value.len() > 256 || value.contains(['{', '}']) {
        return Err("invalid pack path pattern".into());
    }
    globset::GlobBuilder::new(value)
        .literal_separator(true)
        .case_insensitive(cfg!(windows))
        .build()
        .map(|glob| glob.compile_matcher())
        .map_err(|_| "invalid pack path pattern".into())
}

impl Action {
    fn validate(&self, checks: &BTreeMap<String, String>) -> Result<(), String> {
        use Moment::*;
        match self {
            Self::InjectGuidance {
                at: RunStart,
                text: value,
            } if text(value) => (),
            Self::LoadSkill { at: RunStart } => (),
            Self::RequireEvidence {
                at: BeforeFirstWrite | BeforeTool | BeforeFinish,
                key,
                prompt,
            } if super::valid_name(key) && text(prompt) => (),
            Self::RunCheck {
                at: AfterTool | BeforeFinish,
                check,
                ..
            } => {
                if !checks.contains_key(check) {
                    return Err("missing check in checks.toml".into());
                }
            }
            Self::LimitRetry { at: OnFailure, .. } => (),
            _ => return Err("invalid action arguments or moment".into()),
        }
        Ok(())
    }
}

fn examples(inputs: &[String]) -> Result<Vec<Case>, String> {
    let mut seen = std::collections::BTreeSet::new();
    let mut cases = Vec::new();
    for source in inputs {
        let mut case: Case = toml::from_str(source).map_err(|_| "invalid case file")?;
        if !(1..=64).contains(&case.paths.len()) {
            return Err("provide one to 64 paths per case".into());
        }
        if case
            .reason
            .as_deref()
            .is_some_and(|reason| reason.len() > 512 || !text(reason))
        {
            return Err("invalid case reason".into());
        }
        case.paths.sort();
        case.paths.dedup();
        if !case.paths.iter().all(|p| super::relative(p)) || !seen.insert(case.paths.clone()) {
            return Err("invalid or repeated case paths".into());
        }
        cases.push(case);
    }
    if !cases.iter().any(|c| c.applies) || !cases.iter().any(|c| !c.applies) {
        return Err("include both a positive and a negative case".into());
    }
    Ok(cases)
}

/// Validate a candidate in memory. Check declarations are unapproved data.
pub fn parse(skill: &str, policy: &str, checks: &str, cases: &[String]) -> Result<Pack, String> {
    if cases.len() > 32
        || [skill, policy, checks]
            .into_iter()
            .chain(cases.iter().map(String::as_str))
            .any(|s| s.len() > 65536 || s.contains('\0'))
    {
        return Err("invalid pack size or text".into());
    }
    let policy: Policy = toml::from_str(policy).map_err(invalid_policy)?;
    if policy.schema != 1
        || policy.version == 0
        || !super::valid_name(&policy.id)
        || !text(&policy.title)
    {
        return Err("invalid policy schema, ID, title or version".into());
    }
    validate_skill(skill, &policy.id)?;
    let trigger = &policy.trigger;
    if trigger.paths.is_empty()
        || trigger.paths.len() + policy.none_of.paths.len() > 64
        || trigger.question.as_deref().is_some_and(|q| !text(q))
    {
        return Err("invalid match paths or question".into());
    }
    let compile = |paths: &[String]| {
        paths
            .iter()
            .map(|path| pattern(path))
            .collect::<Result<Vec<_>, _>>()
    };
    let matches = compile(&trigger.paths)?;
    let excluded = compile(&policy.none_of.paths)?;
    let Checks { checks: commands } = toml::from_str(checks).map_err(|_| "invalid checks.toml")?;
    if commands.len() > 32
        || commands
            .iter()
            .any(|(id, command)| !super::valid_name(id) || !text(command))
    {
        return Err("invalid check name or command".into());
    }
    if !(1..=32).contains(&policy.action.len()) {
        return Err("provide one to 32 actions".into());
    }
    for action in &policy.action {
        action.validate(&commands)?;
    }
    Ok(Pack {
        policy,
        matches,
        excluded,
        cases: examples(cases)?,
        commands,
        skill: skill.into(),
    })
}

#[cfg(test)]
mod tests;
