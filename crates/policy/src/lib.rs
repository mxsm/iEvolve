//! Policy can veto a call or require more evidence. It never authorizes a call.
#[cfg(feature = "learning")]
pub mod pack;

use ievolve_core::Effect;
use std::{collections::BTreeSet, str::FromStr};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(
    feature = "learning",
    derive(serde::Deserialize),
    serde(rename_all = "snake_case")
)]
pub enum Moment {
    RunStart,
    BeforeFirstWrite,
    BeforeTool,
    AfterTool,
    OnFailure,
    BeforeFinish,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Invalid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Continue to the ordinary permission gate.
    Allow,
    Block(String),
    /// A reference to a separately configured check, never a command or result.
    AddCheck(String),
}

#[derive(Default, Debug)]
pub struct Restrictions {
    reason: Option<String>,
    checks: BTreeSet<String>,
}

#[derive(Debug, Clone)]
pub struct Filter {
    tool: Option<String>,
    path: Option<String>,
}

impl Moment {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RunStart => "run_start",
            Self::BeforeFirstWrite => "before_first_write",
            Self::BeforeTool => "before_tool",
            Self::AfterTool => "after_tool",
            Self::OnFailure => "on_failure",
            Self::BeforeFinish => "before_finish",
        }
    }
}

impl FromStr for Moment {
    type Err = Invalid;
    fn from_str(name: &str) -> Result<Self, Invalid> {
        [
            Self::RunStart,
            Self::BeforeFirstWrite,
            Self::BeforeTool,
            Self::AfterTool,
            Self::OnFailure,
            Self::BeforeFinish,
        ]
        .into_iter()
        .find(|m| m.as_str() == name)
        .ok_or(Invalid)
    }
}

pub fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn relative(path: &str) -> bool {
    path.len() <= 1024
        && !path.contains(['\\', ':'])
        && path.split('/').all(|part| {
            !matches!(part, "" | "." | "..")
                && !part.ends_with([' ', '.'])
                && !part.chars().any(char::is_control)
        })
}

fn key(path: &str) -> String {
    if cfg!(windows) {
        path.to_lowercase()
    } else {
        path.to_owned()
    }
}

impl Filter {
    /// A trailing slash selects a directory. Other selectors match one file.
    pub fn new(tool: Option<String>, path: Option<String>) -> Result<Self, Invalid> {
        if tool.as_deref().is_some_and(|t| !valid_name(t))
            || path
                .as_deref()
                .is_some_and(|p| !relative(p.strip_suffix('/').unwrap_or(p)))
        {
            return Err(Invalid);
        }
        Ok(Self {
            tool,
            path: path.as_deref().map(key),
        })
    }

    /// Paths come only from declared file effects, never inferred shell text.
    pub fn matches(&self, tool: Option<&str>, effects: &[Effect]) -> bool {
        if self.tool.as_deref().is_some_and(|name| Some(name) != tool) {
            return false;
        }
        let Some(wanted) = &self.path else {
            return true;
        };
        effects.iter().any(|effect| {
            let (Effect::Read(path) | Effect::Write(path)) = effect else {
                return false;
            };
            let Some(text) = path.to_str() else {
                return false;
            };
            let normalized = text.replace(std::path::MAIN_SEPARATOR, "/");
            if !relative(&normalized) {
                return false;
            }
            let normalized = key(&normalized);
            if wanted.ends_with('/') {
                normalized.starts_with(wanted)
            } else {
                normalized == *wanted
            }
        })
    }
}

impl Restrictions {
    /// Keep the first veto and the union of supplementary checks. No outcome
    /// has a handle to the task's acceptance criteria or authorization state.
    pub fn apply(
        &mut self,
        decision: Decision,
        declared: impl Fn(&str) -> bool,
    ) -> Result<(), Invalid> {
        match decision {
            Decision::Allow => {}
            Decision::Block(reason) => {
                let invalid = |c: char| {
                    c.is_control()
                        || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}'
                            | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{206f}' | '\u{feff}')
                };
                if reason.trim().is_empty() || reason.len() > 1024 || reason.chars().any(invalid) {
                    return Err(Invalid);
                }
                self.reason.get_or_insert(reason);
            }
            Decision::AddCheck(name) => {
                if !valid_name(&name) || !declared(&name) {
                    return Err(Invalid);
                }
                self.checks.insert(name);
            }
        }
        Ok(())
    }

    pub fn blocked(&self) -> Option<&str> {
        self.reason.as_deref()
    }

    pub fn checks(&self) -> impl Iterator<Item = &str> {
        self.checks.iter().map(String::as_str)
    }
}

#[cfg(test)]
mod tests;
