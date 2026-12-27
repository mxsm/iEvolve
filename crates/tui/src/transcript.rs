use ievolve_core::{AgentEvent, Effect};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

#[derive(Debug, PartialEq, Eq)]
pub struct Tool {
    pub id: String,
    pub name: String,
    pub effects: Vec<Effect>,
    pub ok: Option<bool>,
    pub elapsed: Option<Duration>,
    started: Option<Instant>,
}

impl Tool {
    pub fn active_since(&self) -> Option<Instant> {
        self.started
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Entry {
    Label {
        label: String,
        text: String,
    },
    User {
        message: usize,
        goal: Option<String>,
    },
    Text(String),
    Thinking(String),
    Tool(Tool),
}

// Only local display messages use a label prefix. Keep streamed text and
// effects intact until the view escapes them for the terminal.
impl From<String> for Entry {
    fn from(mut line: String) -> Self {
        let Some(at) = line.find("  ") else {
            return Self::Label {
                label: String::new(),
                text: line,
            };
        };
        let text = line.split_off(at + 2);
        line.truncate(at);
        Self::Label { label: line, text }
    }
}

impl From<&str> for Entry {
    fn from(line: &str) -> Self {
        line.to_owned().into()
    }
}

#[cfg(test)]
impl Entry {
    pub fn as_line(&self) -> Option<String> {
        match self {
            Self::Label { label, text } => Some(format!("{label}  {text}")),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct Transcript {
    pub lines: Vec<Entry>,
    checkpoints: Vec<(usize, usize)>,
    active: HashMap<String, usize>,
    partial: Option<usize>,
    pub pending_goal: Option<String>,
}

impl Transcript {
    pub fn push(&mut self, line: String) {
        self.lines.push(line.into());
    }

    fn append(&mut self, entry: Entry) {
        let start = *self.partial.get_or_insert(self.lines.len());
        if self.lines.len() > start
            && let (Some(Entry::Text(last)), Entry::Text(delta))
            | (Some(Entry::Thinking(last)), Entry::Thinking(delta)) =
                (self.lines.last_mut(), &entry)
        {
            last.push_str(delta);
        } else {
            self.lines.push(entry);
        }
    }

    // An interrupted call has no result. Retain its row but stop timing it
    // and never match its ID with a later run.
    pub fn finish(&mut self) {
        self.partial = None;
        for (_, index) in self.active.drain() {
            if let Entry::Tool(tool) = &mut self.lines[index] {
                tool.started = None;
            }
        }
    }

    pub fn apply(&mut self, event: AgentEvent) {
        self.reduce(event, None);
    }

    pub fn apply_live(&mut self, event: AgentEvent, now: Instant) {
        self.reduce(event, Some(now));
    }

    fn reduce(&mut self, event: AgentEvent, now: Option<Instant>) {
        use AgentEvent::*;
        if !matches!(event, Text(_) | Thinking(_) | Discarded) {
            self.partial = None;
        }
        match event {
            Text(text) => self.append(Entry::Text(text)),
            Thinking(text) => self.append(Entry::Thinking(text)),
            Discarded => {
                if let Some(i) = self.partial.take() {
                    // A steering message may have arrived between deltas.
                    self.lines
                        .extract_if(i.., |row| {
                            matches!(row, Entry::Text(_) | Entry::Thinking(_))
                        })
                        .for_each(drop);
                }
            }
            Session { .. } => self.finish(),
            MemoryLoaded { run, entries } => {
                self.push(format!("Memory  Run {run} · loaded {entries:?}"))
            }
            MemoryCited { run, entries } => {
                self.push(format!("Memory  Run {run} · used {entries:?}"))
            }
            Notice(text) => self.push(format!("Notice  {text}")),
            Compacted { summary } => self.push(format!("Summary  {summary}")),
            Checkpoint { message } => {
                self.finish();
                self.checkpoints.push((message, self.lines.len()));
                self.lines.push(Entry::User {
                    message,
                    goal: self.pending_goal.take(),
                });
            }
            Rewound { message } => {
                self.finish();
                if let Some(i) = self.checkpoints.iter().position(|(n, _)| *n == message) {
                    self.lines.truncate(self.checkpoints[i].1);
                    self.checkpoints.truncate(i);
                }
                self.push(format!("Restored before message #{message}"));
            }
            Plan(steps) => self.push(format!("Plan  {}", steps.join("\n"))),
            Question { question, options } => {
                self.push(format!("Question  {question}\n{}", options.join("  /  ")))
            }
            ApprovalRequested { request, effects } => {
                self.push(format!("Review  {request:?}\nEffects  {effects:?}"))
            }
            ToolStarted { id, name, effects } => {
                if self.active.contains_key(&id) {
                    return;
                }
                self.active.insert(id.clone(), self.lines.len());
                self.lines.push(Entry::Tool(Tool {
                    id,
                    name,
                    effects,
                    started: now,
                    ok: None,
                    elapsed: None,
                }));
            }
            ToolFinished { id, ok } => {
                if let Some(index) = self.active.remove(&id)
                    && let Entry::Tool(tool) = &mut self.lines[index]
                {
                    tool.ok = Some(ok);
                    tool.elapsed = tool
                        .started
                        .take()
                        .zip(now)
                        .and_then(|(start, end)| end.checked_duration_since(start));
                }
            }
            Acceptance(checks) => {
                for c in checks {
                    self.push(format!("Check  {}  {}", c.requirement, c.command));
                }
            }
            Checked(c) => self.push(format!(
                "Check  {}  {:?}\n{}",
                c.check.requirement, c.verdict, c.output
            )),
            Summary {
                changed, verdict, ..
            } => self.push(format!("Changes  {}  ·  {verdict:?}", changed.join(", "))),
            Usage { tokens, usd_micros } => {
                let cost = usd_micros
                    .map(|n| format!("  ·  ${}.{:06}", n / 1_000_000, n % 1_000_000))
                    .unwrap_or_default();
                self.push(format!(
                    "Usage  {} in  ·  {} out{cost}",
                    tokens.input, tokens.output
                ));
            }
            Unknown { .. } => self.push("Unknown event".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use AgentEvent::*;

    fn start(id: &str, effects: Vec<Effect>) -> AgentEvent {
        ToolStarted {
            id: id.into(),
            name: "read".into(),
            effects,
        }
    }

    fn end(id: &str, ok: bool) -> AgentEvent {
        ToolFinished { id: id.into(), ok }
    }

    #[test]
    fn interleaved_calls_keep_their_start_order_effects_and_observed_times() {
        let mut chat = Transcript::default();
        let now = Instant::now();
        let step = Duration::from_millis(300);
        let effects = vec![Effect::Read("文件\u{1b}[2J".into())];
        chat.apply_live(start("a", effects.clone()), now);
        chat.apply_live(start("b", vec![]), now + step);
        chat.apply_live(end("b", false), now + step * 2);
        assert!(matches!(&chat.lines[0], Entry::Tool(tool) if tool.active_since() == Some(now)));
        chat.apply_live(end("a", true), now + step * 3);
        chat.apply_live(end("b", true), now + step * 4);
        let [Entry::Tool(a), Entry::Tool(b)] = chat.lines.as_slice() else {
            panic!("each call needs exactly one row")
        };
        assert_eq!(a.effects, effects);
        assert_eq!((&*a.id, a.ok, a.elapsed), ("a", Some(true), Some(step * 3)));
        assert_eq!((&*b.id, b.ok, b.elapsed), ("b", Some(false), Some(step)));
        assert!(b.effects.is_empty() && a.active_since().is_none() && b.active_since().is_none());
    }

    #[test]
    fn replay_continues_in_place_without_inventing_goals_or_durations() {
        let mut chat = Transcript::default();
        chat.apply(Checkpoint { message: 1 });
        chat.apply(start("a", vec![]));
        chat.apply(end("unknown", true));
        chat.apply_live(end("a", false), Instant::now());
        assert!(matches!(
            chat.lines.as_slice(),
            [
                Entry::User {
                    message: 1,
                    goal: None
                },
                Entry::Tool(Tool {
                    ok: Some(false),
                    elapsed: None,
                    ..
                })
            ]
        ));
    }

    #[test]
    fn cancelling_and_rewinding_retire_pending_ids_before_reuse() {
        let mut chat = Transcript::default();
        let now = Instant::now();
        chat.apply(Checkpoint { message: 1 });
        chat.apply_live(start("a", vec![]), now);
        chat.apply(Checkpoint { message: 2 });
        chat.apply(end("a", true));
        assert!(
            matches!(&chat.lines[1], Entry::Tool(tool) if tool.ok.is_none() && tool.active_since().is_none())
        );
        chat.apply_live(start("a", vec![]), now);
        chat.apply(Rewound { message: 2 });
        chat.apply(end("a", true));
        assert_eq!(chat.lines.len(), 3);
        assert!(chat.active.is_empty());
        chat.apply(Checkpoint { message: 2 });
        chat.apply(start("a", vec![]));
        chat.apply(end("a", false));
        assert!(matches!(chat.lines.last(), Some(Entry::Tool(tool)) if tool.ok == Some(false)));
    }

    #[test]
    fn streaming_discard_and_undo_restore_the_visible_conversation() {
        let mut chat = Transcript {
            pending_goal: Some("提问".into()),
            ..Transcript::default()
        };
        chat.apply(Checkpoint { message: 1 });
        chat.apply(Text("Hel".into()));
        chat.apply(Text("lo".into()));
        chat.apply(Thinking("consider".into()));
        chat.apply(Text("retry".into()));
        chat.push("You  keep this".into());
        chat.apply(Discarded);
        assert_eq!(
            chat.lines.last().and_then(Entry::as_line).as_deref(),
            Some("You  keep this")
        );
        chat.apply(Text("Hel".into()));
        chat.apply(Text("lo".into()));
        chat.apply(Checkpoint { message: 2 });
        chat.apply(Text("later".into()));
        chat.apply(Rewound { message: 2 });
        assert!(matches!(&chat.lines[0], Entry::User { message: 1, goal: Some(s) } if s == "提问"));
        assert!(matches!(&chat.lines[2], Entry::Text(s) if s == "Hello"));
        assert_eq!(chat.lines.len(), 4);
    }
}
