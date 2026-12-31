use ievolve_core::RunError;
use ievolve_policy::{Filter, Moment, valid_name};
use ievolve_store::redact::redact;
use secrecy::SecretString;
use serde::{
    Deserialize, Deserializer,
    de::{self, MapAccess, Visitor},
};
use serde_json::value::RawValue;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::Path,
};

#[derive(Default)]
pub(crate) struct Settings {
    pub(super) hooks: Vec<Hook>,
    pub(super) checks: BTreeMap<String, String>,
    pub(crate) repository_hooks: bool,
}

impl Settings {
    pub(crate) fn optional_checks(&self) -> impl Iterator<Item = ievolve_core::Check> + '_ {
        self.checks
            .iter()
            .map(|(name, command)| ievolve_core::Check {
                shell: ievolve_core::CheckShell::PosixSh,
                requirement: name.clone(),
                command: command.clone(),
            })
    }

    pub(crate) fn enabled(&self) -> bool {
        !self.hooks.is_empty()
    }

    pub(crate) fn names(&self) -> Vec<&str> {
        self.hooks.iter().map(|hook| hook.name.as_str()).collect()
    }

    /// The named checks that hooks have asked for so far.
    pub(crate) fn requested<'a>(
        &'a self,
        state: &'a super::State,
    ) -> impl Iterator<Item = (&'a str, &'a str)> {
        self.checks
            .iter()
            .filter(|(name, _)| state.checks.contains(*name))
            .map(|(name, command)| (name.as_str(), command.as_str()))
    }
}

pub(crate) struct Hook {
    pub name: String,
    pub at: Moment,
    pub filter: Filter,
    pub command: String,
    pub timeout_seconds: u64,
    pub block_on_error: bool,
}

const LIMIT: usize = 16;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    local: bool,
    hooks: Vec<Box<RawValue>>,
    #[serde(default, deserialize_with = "checks")]
    checks: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    name: String,
    at: String,
    #[serde(default, deserialize_with = "filter")]
    tool: Option<String>,
    #[serde(default, deserialize_with = "filter")]
    path: Option<String>,
    command: String,
    timeout_seconds: u64,
    on_error: String,
}

// Only omission means "any". An explicit null must never broaden a filter.
fn filter<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    String::deserialize(d).map(Some)
}

// A duplicate check must not silently replace an earlier command.
fn checks<'de, D: Deserializer<'de>>(d: D) -> Result<BTreeMap<String, String>, D::Error> {
    struct Checks;
    impl<'de> Visitor<'de> for Checks {
        type Value = BTreeMap<String, String>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("unique named checks")
        }
        fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
            let mut entries = BTreeMap::new();
            while let Some((name, command)) = map.next_entry::<String, String>()? {
                if entries.len() == LIMIT || entries.insert(name, command).is_some() {
                    return Err(de::Error::custom("invalid checks"));
                }
            }
            Ok(entries)
        }
    }
    d.deserialize_map(Checks)
}

fn invalid() -> RunError {
    RunError {
        code: "invalid_hook_settings".into(),
    }
}

fn valid_command(command: &str, key: &SecretString) -> bool {
    !command.trim().is_empty()
        && command.len() <= 8192
        && !command.contains('\0')
        && redact(command, key) == command
        && !ievolve_tools::sensitive_snapshot_file(Path::new("hooks.json"), command.as_bytes())
}

pub(crate) fn load(home: &Path, project: &Path, key: &SecretString) -> Result<Settings, RunError> {
    let (text, repository_hooks) =
        ievolve_tools::hook_settings(home, project).map_err(|_| invalid())?;
    let Some(text) = text else {
        return Ok(Settings {
            repository_hooks,
            ..Settings::default()
        });
    };
    if !text.trim_start().starts_with('{') || redact(&text, key) != text {
        return Err(invalid());
    }
    let file: File = serde_json::from_str(&text).map_err(|_| invalid())?;
    if !file.local
        || file.hooks.len() > LIMIT
        || file.checks.iter().any(|(name, command)| {
            !valid_name(name) || redact(name, key) != *name || !valid_command(command, key)
        })
    {
        return Err(invalid());
    }
    let mut names = BTreeSet::new();
    let mut hooks = Vec::new();
    for raw in file.hooks {
        if !raw.get().starts_with('{') {
            return Err(invalid());
        }
        let rule: Rule = serde_json::from_str(raw.get()).map_err(|_| invalid())?;
        let at = rule.at.parse().map_err(|_| invalid())?;
        if !valid_name(&rule.name)
            || redact(&rule.name, key) != rule.name
            || (matches!(at, Moment::RunStart | Moment::BeforeFinish)
                && (rule.tool.is_some() || rule.path.is_some()))
            || !names.insert(rule.name.clone())
            || !(1..=60).contains(&rule.timeout_seconds)
            || !valid_command(&rule.command, key)
        {
            return Err(invalid());
        }
        hooks.push(Hook {
            name: rule.name,
            at,
            filter: Filter::new(rule.tool, rule.path).map_err(|_| invalid())?,
            command: rule.command,
            timeout_seconds: rule.timeout_seconds,
            block_on_error: match rule.on_error.as_str() {
                "block" => true,
                "warn" => false,
                _ => return Err(invalid()),
            },
        });
    }
    Ok(Settings {
        hooks,
        checks: file.checks,
        repository_hooks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    type Test = Result<(), Box<dyn std::error::Error>>;
    const HOOK: &str = r#"{"name":"guard","at":"before_tool","tool":"edit","path":"src/","command":"true","timeout_seconds":2,"on_error":"block"}"#;

    fn settings(hooks: &str) -> String {
        format!(r#"{{"local":true,"hooks":[{hooks}],"checks":{{"lint":"true"}}}}"#)
    }

    #[test]
    fn repository_hooks_are_detected_but_never_parsed_or_activated() -> Test {
        let tmp = tempfile::tempdir()?;
        let home = tmp.path().join(".ievolve");
        let project = tmp.path().join("project");
        let repo = project.join(".ievolve");
        fs::create_dir_all(&repo)?;
        let key = SecretString::from("");
        assert!(!load(&home, &project, &key)?.repository_hooks);
        fs::write(repo.join("hooks.json"), [0xff])?;
        let cfg = load(&home, &project, &key)?;
        assert!(cfg.repository_hooks && cfg.hooks.is_empty() && cfg.checks.is_empty());
        assert!(!home.exists());
        fs::write(repo.join("hooks.json"), settings(HOOK))?;
        assert!(load(&home, &project, &key)?.hooks.is_empty());
        fs::create_dir(&home)?;
        fs::write(home.join("hooks.json"), settings(HOOK))?;
        let cfg = load(&home, &project, &key)?;
        assert!(cfg.repository_hooks);
        assert_eq!(cfg.checks["lint"], "true");
        assert_eq!(cfg.hooks.len(), 1);
        assert_eq!(cfg.hooks[0].name, "guard");
        assert!(cfg.hooks[0].block_on_error);
        assert_eq!(cfg.hooks[0].timeout_seconds, 2);
        assert_eq!(cfg.hooks[0].command, "true");
        Ok(())
    }

    #[test]
    fn invalid_user_settings_never_enable_a_subset() -> Test {
        let home = tempfile::tempdir()?;
        let project = tempfile::tempdir()?;
        let path = home.path().join("hooks.json");
        let key = SecretString::from("secret-value");
        let valid = settings(HOOK);
        let many = (0..17)
            .map(|i| HOOK.replace("guard", &format!("guard{i}")))
            .collect::<Vec<_>>()
            .join(",");
        let checks = (0..17)
            .map(|i| format!(r#""lint{i}":"true""#))
            .collect::<Vec<_>>()
            .join(",");
        for invalid in [
            valid.replace(r#""local":true,"#, ""),
            valid.replace(r#""local":true"#, r#""sandbox":true"#),
            valid.replace("local\":true", "local\":false"),
            valid.replace("local\":true", "local\":true,\"host\":true"),
            valid.replace("before_tool", "oops"),
            valid.replace("before_tool", "run_start"),
            valid.replace("before_tool", "before_finish"),
            valid.replace("guard", "bad name"),
            valid.replace("lint", "bad name"),
            valid.replace("block", "ignore"),
            valid.replace(r#""edit""#, "null"),
            valid.replace("src/", "../"),
            valid.replace("command", "unknown"),
            valid.replace("seconds\":2", "seconds\":0"),
            valid.replace("seconds\":2", "seconds\":61"),
            valid.replace(r#""true""#, r#"" ""#),
            valid.replace(r#""command":"true""#, r#""command":"echo secret-value""#),
            valid.replace(r#""lint":"true""#, r#""lint":"echo secret\u002dvalue""#),
            valid.replace(r#""lint":"true""#, r#""lint":"true","lint":"false""#),
            valid.replace(r#""lint":"true""#, &checks),
            settings(&format!("{HOOK},{HOOK}")),
            settings(&many),
            format!("{valid}{}", " ".repeat(65_536)),
        ] {
            fs::write(&path, invalid)?;
            assert!(load(home.path(), project.path(), &key).is_err());
        }
        fs::write(&path, [0xff])?;
        assert!(load(home.path(), project.path(), &key).is_err());
        fs::write(&path, valid.replace("block", "warn"))?;
        assert!(!load(home.path(), project.path(), &key)?.hooks[0].block_on_error);
        Ok(())
    }

    #[test]
    fn reject_overlap_and_linked_settings() -> Test {
        let dir = tempfile::tempdir()?;
        let project = dir.path().join("project");
        let home = dir.path().join(".ievolve");
        let inside = project.join(".ievolve");
        fs::create_dir_all(&inside)?;
        fs::create_dir(&home)?;
        let key = SecretString::from("");
        let source = inside.join("hooks.json");
        fs::write(&source, settings(HOOK))?;
        assert!(load(&inside, &project, &key).is_err());
        assert!(load(dir.path(), &project, &key).is_err());
        let file = home.join("hooks.json");
        fs::hard_link(&source, &file)?;
        assert!(load(&home, &project, &key).is_err());
        #[cfg(unix)]
        {
            fs::remove_file(&file)?;
            std::os::unix::fs::symlink(&source, &file)?;
            assert!(load(&home, &project, &key).is_err());
            let link = dir.path().join("alias");
            std::os::unix::fs::symlink(&project, &link)?;
            assert!(load(&link.join(".ievolve"), &project, &key).is_err());
        }
        Ok(())
    }
}
