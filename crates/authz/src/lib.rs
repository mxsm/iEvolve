//! Decisions over a tool's declared effects. Repository settings have project scope.
mod path;
mod permissions;

pub use permissions::{Approval, PermissionMode, decide, reviewed_edit};

use ievolve_core::{Effect, Tool, ToolCall};
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Decision {
    Allow,
    Ask,
    Deny,
}

#[derive(Clone, Debug)]
pub struct Layer {
    default: Decision,
    rules: Vec<(Effect, Decision)>,
}

impl Layer {
    pub fn new(default: Decision) -> Self {
        Self {
            default,
            rules: vec![],
        }
    }
    pub fn with(mut self, effect: Effect, decision: Decision) -> Self {
        self.rules.push((effect, decision));
        self
    }
}

pub struct Policy {
    root: PathBuf,
    layers: [Layer; 3],
    refused: Vec<Effect>,
}

pub struct Evaluation<'a> {
    pub decision: Decision,
    pub effects: Vec<Effect>,
    pub sandbox: Option<SandboxLimits<'a>>,
}

/// An unknown effect requires enforcement by the command sandbox. If it
/// cannot implement these limits, the caller must not dispatch the command.
pub struct SandboxLimits<'a>(&'a Policy);

impl SandboxLimits<'_> {
    /// A sandbox cannot prompt on behalf of the user. Unknown or unapproved
    /// resources, including those requiring confirmation, stay inaccessible.
    pub fn permits(&self, effect: &Effect) -> bool {
        matches!(
            effect,
            Effect::Read(_) | Effect::Write(_) | Effect::Connect { .. }
        ) && self.0.decision(effect) == Decision::Allow
    }

    /// Enumerate all normalized boundaries that a backend must implement.
    /// Each layer supplies its fallback and overlapping rules. Refusals
    /// form a final deny layer that is not configurable by the project.
    pub fn layers(&self) -> impl Iterator<Item = &Layer> {
        self.0.layers.iter()
    }
    pub fn refusals(&self) -> &[Effect] {
        &self.0.refused
    }
}

impl Layer {
    pub fn fallback(&self) -> Decision {
        self.default
    }
    pub fn rules(&self) -> &[(Effect, Decision)] {
        &self.rules
    }

    fn decision(&self, target: &Effect) -> Decision {
        let mut matched = None;
        let mut descendants = Decision::Allow;
        for (scope, limit) in &self.rules {
            if covers(scope, target) {
                matched = Some(matched.unwrap_or(Decision::Allow).max(*limit));
            } else if contains_write(target, scope) {
                // Replacing an ancestor can also remove a protected subtree.
                // A matching child can restrict, but never grant, that write.
                descendants = descendants.max(*limit);
            }
        }
        matched.unwrap_or(self.default).max(descendants)
    }
}

fn covers(rule: &Effect, target: &Effect) -> bool {
    match (rule, target) {
        (Effect::Read(scope), Effect::Read(path)) | (Effect::Write(scope), Effect::Write(path)) => {
            path.starts_with(scope)
        }
        _ => rule == target,
    }
}
fn contains_write(target: &Effect, rule: &Effect) -> bool {
    matches!((target,rule),(Effect::Write(parent),Effect::Write(child)) if child.starts_with(parent))
}

fn host_key(host: &str) -> Option<String> {
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return Some(ip.to_string());
    }
    let domain = host.strip_suffix('.').unwrap_or(host);
    if domain.len() > 253
        || domain.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return None;
    }
    // Avoid alternative numeric IP spellings accepted by some URL parsers.
    let last = domain.rsplit('.').next()?;
    if last.bytes().all(|b| b.is_ascii_digit())
        || last
            .to_ascii_lowercase()
            .strip_prefix("0x")
            .is_some_and(|s| s.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return None;
    }
    Some(domain.to_ascii_lowercase())
}

fn normalize(root: &Path, effect: &Effect) -> Option<Effect> {
    Some(match effect {
        Effect::Read(p) => Effect::Read(path::normalize(root, p)?),
        Effect::Write(p) => Effect::Write(path::normalize(root, p)?),
        Effect::Connect { host, port } if *port != 0 => Effect::Connect {
            host: host_key(host)?,
            port: *port,
        },
        Effect::Execute { program, args }
            if !program.trim().is_empty()
                && !program.contains('\0')
                && !args.iter().any(|a| a.contains('\0')) =>
        {
            effect.clone()
        }
        Effect::Unknown => Effect::Unknown,
        _ => return None,
    })
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "invalid policy target")
}

impl Policy {
    pub fn new(root: &Path, user: Layer, project: Layer, run: Layer) -> io::Result<Self> {
        let root = root.canonicalize()?;
        if !root.is_dir() {
            return Err(invalid());
        }
        let mut layers = [user, project, run];
        for layer in &mut layers {
            for (rule, _) in &mut layer.rules {
                *rule = normalize(&root, rule).ok_or_else(invalid)?;
            }
        }
        Ok(Self {
            root,
            layers,
            refused: vec![],
        })
    }

    pub fn refuse(&mut self, effect: Effect) -> io::Result<()> {
        let scope = normalize(&self.root, &effect).ok_or_else(invalid)?;
        if !self.refused.contains(&scope) {
            self.refused.push(scope);
        }
        Ok(())
    }

    fn decision(&self, effect: &Effect) -> Decision {
        let Some(target) = normalize(&self.root, effect) else {
            return Decision::Deny;
        };
        if self
            .refused
            .iter()
            .any(|scope| covers(scope, &target) || contains_write(&target, scope))
        {
            return Decision::Deny;
        }
        self.layers
            .iter()
            .map(|layer| layer.decision(&target))
            .max()
            .unwrap_or(Decision::Deny)
    }

    pub fn evaluate(&self, effects: &[Effect]) -> Evaluation<'_> {
        let mut effects = effects.to_vec();
        if effects.iter().any(|e| matches!(e, Effect::Execute { .. }))
            && !effects.contains(&Effect::Unknown)
        {
            effects.push(Effect::Unknown);
        }
        let decision = effects
            .iter()
            .map(|effect| self.decision(effect))
            .max()
            .unwrap_or(Decision::Deny);
        let sandbox = effects
            .contains(&Effect::Unknown)
            .then_some(SandboxLimits(self));
        Evaluation {
            decision,
            effects,
            sandbox,
        }
    }

    /// Use the tool's declared effects and fail closed on missing or invalid input.
    pub fn check_tool(&self, tool: &dyn Tool, call: &ToolCall) -> Evaluation<'_> {
        self.evaluate(&tool.effects(call).unwrap_or_default())
    }
}

#[cfg(test)]
mod tests;
