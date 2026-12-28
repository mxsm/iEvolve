use crate::overlay::Review;
use ievolve_runtime::ReplacementPreview;
use std::cell::{Cell, RefCell};

// Keep the two escaped audit fields separate. Only the heading follows the
// display language, even if the request itself contains the word "Effects".
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Details {
    request: String,
    effects: String,
}

impl Details {
    pub fn new(request: &str, effects: &[ievolve_core::Effect]) -> Self {
        Self {
            request: format!("{request:?}"),
            effects: format!("{effects:?}"),
        }
    }

    pub fn text(&self, language: crate::Language) -> String {
        format!(
            "{}\n{}  {}",
            self.request,
            language.text("Effects", "影响"),
            self.effects
        )
    }

    /// Only summarize unambiguous literal substitutions from the public audit
    /// event. Never retain or reconstruct the controller's private preview.
    pub fn literal_edit(&self, path: &str) -> Option<String> {
        let request = serde_json::from_str::<String>(&self.request).ok()?;
        let (before, after) = request
            .strip_prefix(&format!("Replace {path:?}\nBefore Some("))?
            .split_once(")\nAfter ")?;
        let old = serde_json::from_str::<String>(before).ok()?;
        let new = serde_json::from_str::<String>(after).ok()?;
        const VALUES: [&str; 9] = [
            "null",
            "[]",
            "{}",
            "true",
            "false",
            "None",
            "undefined",
            "0",
            "\"\"",
        ];
        if old == new {
            return None;
        }
        let start = old
            .char_indices()
            .zip(new.chars())
            .find(|((_, a), b)| a != b)?
            .0
            .0;
        let (a, b) = (&old[start..], &new[start..]);
        for from in VALUES {
            if let Some(tail) = a.strip_prefix(from)
                && let Some(to) = b.strip_suffix(tail)
                && VALUES.contains(&to)
            {
                return Some(format!("{from} → {to}"));
            }
        }
        None
    }
}

pub(crate) struct Decision {
    pub file: Option<ReplacementPreview>,
    pub details: Details,
    pub command: Option<Command>,
    pub full: bool,
    pub position: Cell<Option<usize>>,
    pub readable: Cell<bool>,
    pub cache: RefCell<Option<(usize, crate::Language, Review)>>,
}
impl Decision {
    pub fn new(file: Option<ReplacementPreview>, details: Details) -> Self {
        Self {
            file,
            details,
            command: None,
            full: false,
            position: Cell::new(None),
            readable: Cell::new(false),
            cache: RefCell::default(),
        }
    }
    pub fn toggle(&mut self) {
        if self.file.is_some() || self.command.is_some() {
            self.full = !self.full;
            self.position.set(None);
            self.cache.take();
        }
    }
    pub fn scroll(&self, amount: isize) {
        self.position.set(Some(
            self.position
                .get()
                .unwrap_or_default()
                .saturating_add_signed(-amount.clamp(-4, 4)),
        ));
    }
}

pub(crate) struct Command {
    pub check: bool,
    pub background: bool,
    pub proxy: bool,
    pub text: String,
}

impl Command {
    // This affects presentation only. The runtime still binds approval to the
    // original request. Unrecognized fields or scopes use the full request.
    pub fn parse(event: &ievolve_core::AgentEvent) -> Option<Self> {
        use ievolve_core::{AgentEvent, Effect};
        let AgentEvent::ApprovalRequested { request, effects } = event else {
            return None;
        };
        if effects.as_slice() != [Effect::Unknown] {
            return None;
        }
        let (name, args) = request.split_once(' ')?;
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Check {
            command: String,
        }
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Shell {
            command: String,
            background: bool,
        }
        let (args, scope) = args
            .split_once("\nAllow the download proxy for this command?")
            .map_or((args, ""), |(head, _)| (head, &args[head.len()..]));
        // Keep non-canonical Unicode escapes in the original redacted form.
        if args.contains(r"\u") {
            return None;
        }
        let (command, background) = match name {
            "run_check" => (serde_json::from_str::<Check>(args).ok()?.command, false),
            "shell" => {
                let s = serde_json::from_str::<Shell>(args).ok()?;
                (s.command, s.background)
            }
            _ => return None,
        };
        let mut text = crate::overlay::escaped(&command);
        if !scope.is_empty() {
            text.push('\n');
            text.push_str(&crate::overlay::escaped(&scope[1..]));
        }
        Some(Self {
            check: name == "run_check",
            proxy: !scope.is_empty(),
            background,
            text,
        })
    }
}
