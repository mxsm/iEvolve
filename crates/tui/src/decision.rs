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
        // A question about a setting is prose. It does nothing by itself.
        if self.effects == "[]"
            && let Ok(request) = serde_json::from_str::<String>(&self.request)
        {
            let lines = request.lines().map(crate::text::safe);
            return lines.collect::<Vec<_>>().join("\n");
        }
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

/// What the user can decide about one action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    Once,
    Session,
    Refuse,
    Stop,
}

pub(crate) struct Decision {
    pub file: Option<ReplacementPreview>,
    pub file_only: bool,
    pub details: Details,
    pub command: Option<Command>,
    /// Whether the user can allow the same action for the whole session.
    session: bool,
    pub selected: usize,
    /// The user writes a reason for refusing.
    pub explaining: bool,
    pub full: bool,
    pub position: Cell<Option<usize>>,
    pub readable: Cell<bool>,
    pub cache: RefCell<Option<(usize, crate::Language, Review)>>,
}
impl Decision {
    /// Without the choice for the session, the action always needs a decision.
    /// Then Enter alone must not allow it.
    pub fn new(file: Option<ReplacementPreview>, details: Details, session: bool) -> Self {
        Self {
            file,
            file_only: false,
            details,
            command: None,
            session,
            selected: usize::from(!session),
            explaining: false,
            full: false,
            position: Cell::new(None),
            readable: Cell::new(false),
            cache: RefCell::default(),
        }
    }
    pub fn choices(&self) -> &'static [Choice] {
        use Choice::*;
        if self.session {
            &[Once, Session, Refuse, Stop]
        } else {
            &[Once, Refuse, Stop]
        }
    }

    /// The choice for a letter or a number.
    pub fn choice(&self, key: char) -> Option<Choice> {
        let choices = self.choices();
        let choice = match key {
            'y' | 'Y' => Choice::Once,
            'a' | 'A' => Choice::Session,
            'n' | 'N' => Choice::Refuse,
            '1'..='9' => *choices.get(key as usize - '1' as usize)?,
            _ => return None,
        };
        choices.contains(&choice).then_some(choice)
    }

    pub fn labels(&self, l: crate::Language, short: bool) -> Vec<&'static str> {
        // Some requests save a permission, and their text says so.
        let action = self.file.is_some() || self.command.is_some();
        let label = |choice: &Choice| match (choice, short || !action) {
            (Choice::Once, _) if !self.session && !action => l.text("Allow (y)", "允许 (y)"),
            (Choice::Once, _) => l.text("Allow once (y)", "允许这一次 (y)"),
            (Choice::Session, true) => l.text("Allow in this session (a)", "本次会话都允许 (a)"),
            (Choice::Session, false) if self.file.is_some() => l.text(
                "Allow, and do not ask again for this file in this session (a)",
                "允许，本次会话里改这个文件不再询问 (a)",
            ),
            (Choice::Session, false) => l.text(
                "Allow, and do not ask again for this exact command in this session (a)",
                "允许，本次会话里完全相同的命令不再询问 (a)",
            ),
            (Choice::Refuse, true) => l.text("Do not allow (n)", "不允许 (n)"),
            (Choice::Refuse, false) => l.text(
                "Do not allow, and let the agent try something else (n)",
                "不允许，让它换个办法 (n)",
            ),
            (Choice::Stop, _) => l.text(
                "Stop and explain what to do (Esc)",
                "停下来，我来说怎么做 (Esc)",
            ),
        };
        self.choices().iter().map(label).collect()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Language::English;

    #[test]
    fn the_words_match_what_an_answer_covers() {
        let command = || Command {
            check: false,
            background: false,
            proxy: false,
            text: "git push".into(),
        };
        // A request that saves a permission is not allowed only once.
        let mut decision = Decision::new(None, Details::default(), false);
        assert_eq!(decision.labels(English, false)[0], "Allow (y)");
        decision.command = Some(command());
        let labels = decision.labels(English, false);
        assert_eq!(labels[0], "Allow once (y)");
        assert!(labels.len() == 3 && labels.iter().all(|label| !label.contains("(a)")));
        assert_eq!(decision.choices()[decision.selected], Choice::Refuse);
        let mut decision = Decision::new(None, Details::default(), true);
        decision.command = Some(command());
        assert!(decision.labels(English, false)[1].contains("this exact command"));
        assert_eq!(decision.choice('4'), Some(Choice::Stop));
        assert_eq!(decision.choice('5'), None);
    }
}
