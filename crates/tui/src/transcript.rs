use ievolve_core::AgentEvent;

#[derive(Default)]
pub struct Transcript {
    pub lines: Vec<String>,
    checkpoints: Vec<(usize, usize)>,
    partial: Option<usize>,
    pub pending_goal: Option<String>,
}

impl Transcript {
    pub fn push(&mut self, line: String) {
        self.partial = None;
        self.lines.push(line);
    }
    fn append(&mut self, label: &str, text: &str) {
        let index = *self.partial.get_or_insert(self.lines.len());
        if self.lines.len() > index
            && let Some(last) = self.lines.last_mut()
            && last.starts_with(label)
        {
            last.push_str(text);
        } else {
            self.lines.push(format!("{label}{text}"));
        }
    }
    pub fn apply(&mut self, event: AgentEvent) {
        use AgentEvent::*;
        match event {
            Session { .. } => {}
            MemoryLoaded { run, entries } => {
                self.push(format!("Memory  Run {run} · loaded {entries:?}"))
            }
            MemoryCited { run, entries } => {
                self.push(format!("Memory  Run {run} · used {entries:?}"))
            }
            Notice(text) => self.push(format!("Notice  {text}")),
            Compacted { summary } => self.push(format!("Summary  {summary}")),
            Checkpoint { message } => {
                self.checkpoints.push((message, self.lines.len()));
                let goal = self.pending_goal.take().unwrap_or_default();
                self.push(format!("You  #{message}  {goal}"));
            }
            Rewound { message } => {
                if let Some(i) = self.checkpoints.iter().position(|(n, _)| *n == message) {
                    self.lines.truncate(self.checkpoints[i].1);
                    self.checkpoints.truncate(i);
                }
                self.push(format!("Restored before message #{message}"));
            }
            Text(text) => self.append("Agent  ", &text),
            Thinking(text) => self.append("Thinking  ", &text),
            Discarded => {
                if let Some(i) = self.partial.take() {
                    self.lines.truncate(i);
                }
            }
            Plan(steps) => self.push(format!("Plan  {}", steps.join("\n"))),
            Question { question, options } => {
                self.push(format!("Question  {question}\n{}", options.join("  /  ")))
            }
            ApprovalRequested { request, effects } => {
                self.push(format!("Review  {request:?}\nEffects  {effects:?}"))
            }
            ToolStarted { name, .. } => self.push(format!("Tool  {name}")),
            ToolFinished { ok, .. } => {
                self.push(if ok { "Tool  complete" } else { "Tool  failed" }.into())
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
    #[test]
    fn streaming_discard_and_undo_restore_the_visible_conversation() {
        let mut chat = Transcript::default();
        chat.apply(AgentEvent::Checkpoint { message: 1 });
        chat.apply(AgentEvent::Text("Hel".into()));
        chat.apply(AgentEvent::Text("lo".into()));
        chat.apply(AgentEvent::Checkpoint { message: 2 });
        chat.apply(AgentEvent::Text("retry".into()));
        chat.apply(AgentEvent::Discarded);
        assert!(!chat.lines.join("").contains("retry"));
        chat.apply(AgentEvent::Text("later".into()));
        chat.apply(AgentEvent::Rewound { message: 2 });
        assert!(chat.lines.join("").contains("Hello"));
        assert!(!chat.lines.join("").contains("later"));
    }
}
