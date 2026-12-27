use crate::review::Review;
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
        let mut text = crate::review::escaped(&command);
        if !scope.is_empty() {
            text.push('\n');
            text.push_str(&crate::review::escaped(&scope[1..]));
        }
        Some(Self {
            check: name == "run_check",
            proxy: !scope.is_empty(),
            background,
            text,
        })
    }
}
