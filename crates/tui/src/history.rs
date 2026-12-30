//! Everything that happened in the session, in order.
mod rows;
use ievolve_core::{AgentEvent, Check, CheckResult, Effect, Verdict};
use ievolve_runtime::ToolUpdate;
#[cfg(test)]
pub(crate) use rows::timing;
pub(crate) use rows::{entry_rows, report_lines};
use std::{
    borrow::Cow,
    collections::HashMap,
    time::{Duration, Instant},
};

#[derive(Debug, PartialEq, Eq)]
pub struct Tool {
    pub id: String,
    pub name: String,
    pub effects: Vec<Effect>,
    pub ok: Option<bool>,
    pub pending_check: bool,
    pub elapsed: Option<Duration>,
    pub wait: Duration,
    /// Only the active controller receives this. It is empty after a restart.
    pub command: Option<Command>,
    /// Files that this call has written. Also only for the active controller.
    pub edits: Vec<crate::changes::FileChange>,
    started: Option<Instant>,
    finished: Option<Instant>,
}

/// A masked command and what came of it.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Command {
    pub text: String,
    pub result: Option<CommandResult>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct CommandResult {
    pub output: String,
    pub hidden: usize,
    pub exit: Option<i64>,
    pub ok: bool,
    pub elapsed: Duration,
}

impl Tool {
    pub fn active_since(&self) -> Option<Instant> {
        self.started
    }

    /// The changed lines take another route than the end of the call. They can
    /// also be missing, for example if they cannot be shown safely.
    fn expects_edits(&self) -> bool {
        const LATE: Duration = Duration::from_millis(500);
        self.ok == Some(true)
            && self.edits.is_empty()
            && self.effects.iter().any(|e| matches!(e, Effect::Write(_)))
            && self.finished.is_some_and(|at| at.elapsed() < LATE)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    pub repair: Option<Repair>,
    pub stats: Vec<ievolve_runtime::LineStats>,
    pub changed: Vec<String>,
    pub required: Vec<Check>,
    pub checks: Vec<CheckResult>,
    pub verdict: Verdict,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Repair {
    pub failed: Option<(u32, u32)>,
    pub edit: Option<String>,
    pub passed: Option<(u32, u32)>,
}

impl Repair {
    fn from_turn(lines: &[Entry], changed: &[String], checks: &[CheckResult]) -> Option<Self> {
        let start = lines
            .iter()
            .rposition(|row| matches!(row, Entry::User { .. } | Entry::Summary(_)))
            .map_or(0, |i| i + 1);
        let turn = &lines[start..];
        let (index, failed, passed) = turn.iter().enumerate().find_map(|(i, entry)| {
            let Entry::Checked(r, _) = entry else {
                return None;
            };
            let pass = checks
                .iter()
                .find(|c| c.check == r.check && c.verdict == Verdict::Passed)?;
            (r.verdict == Verdict::Failed).then_some((i, r, pass))
        })?;
        let actions = &turn[index + 1..];
        let (write, path) = actions.iter().enumerate().rev().find_map(|(i, entry)| {
            let Entry::Tool(tool) = entry else {
                return None;
            };
            if tool.ok != Some(true) {
                return None;
            }
            tool.effects.iter().find_map(|e| match e {
                Effect::Write(path) => changed
                    .iter()
                    .find(|s| std::path::Path::new(s) == path)
                    .map(|s| (i, s)),
                _ => None,
            })
        })?;
        let edit = actions[write + 1..]
            .iter()
            .take_while(|e| !matches!(e, Entry::Tool(_) | Entry::Checked(_, _)))
            .find_map(|e| match e {
                Entry::Label {
                    text: Message::Approval(details),
                    ..
                } => details.literal_edit(path),
                _ => None,
            });
        Some(Self {
            failed: crate::checks::evidence(failed).counts,
            edit,
            passed: crate::checks::evidence(passed).counts,
        })
    }
}

impl Report {
    // Match the command as well as its name. A receipt from an earlier
    // attempt or a replaced command cannot discharge a final requirement.
    fn result(&self, check: &Check) -> Option<&CheckResult> {
        self.checks.iter().find(|r| &r.check == check)
    }

    pub fn missing(&self) -> impl Iterator<Item = &Check> {
        self.required.iter().filter(|c| self.result(c).is_none())
    }

    pub fn counts(&self) -> (usize, usize) {
        let passed = self
            .required
            .iter()
            .filter(|c| self.result(c).is_some_and(|r| r.verdict == Verdict::Passed))
            .count();
        (passed, self.required.len())
    }

    pub fn display_verdict(&self) -> Verdict {
        if self.verdict != Verdict::Passed {
            return self.verdict;
        }
        let (passed, total) = self.counts();
        let mut seen = std::collections::HashSet::new();
        if self.changed.is_empty()
            || total == 0
            || passed != total
            || self.checks.len() != total
            || self.required.iter().any(|c| !seen.insert(&c.requirement))
        {
            return Verdict::NotVerified;
        }
        self.verdict
    }
}

// Store local copy separately from raw payloads. Switching the display
// language must not require replaying a session or parsing its output.
#[derive(Debug, PartialEq, Eq)]
pub enum Message {
    Raw(String),
    Localized { english: String, chinese: String },
    Approval(crate::decision::Details),
}

impl Message {
    pub fn render(&self, language: crate::Language) -> Cow<'_, str> {
        match self {
            Self::Raw(text) => Cow::Borrowed(text),
            Self::Localized { english, chinese } => Cow::Borrowed(match language {
                crate::Language::English => english,
                crate::Language::Chinese => chinese,
            }),
            Self::Approval(details) => Cow::Owned(details.text(language)),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Entry {
    Label {
        label: String,
        text: Message,
    },
    User {
        message: usize,
        goal: Option<String>,
    },
    Text(String),
    Thinking(String),
    Tool(Tool),
    Acceptance(Vec<Check>),
    Checked(CheckResult, Duration),
    Summary(Report),
}

// Only local display messages use a label prefix. Keep streamed text and
// effects intact until the view escapes them for the terminal.
impl From<String> for Entry {
    fn from(mut line: String) -> Self {
        let Some(at) = line.find("  ") else {
            return Self::Label {
                label: String::new(),
                text: Message::Raw(line),
            };
        };
        let text = line.split_off(at + 2);
        line.truncate(at);
        Self::Label {
            label: line,
            text: Message::Raw(text),
        }
    }
}

impl From<&str> for Entry {
    fn from(line: &str) -> Self {
        line.to_owned().into()
    }
}

impl Entry {
    /// The text of a reply, which grows while the model writes it.
    fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) | Self::Thinking(text) => Some(text),
            _ => None,
        }
    }
}

#[cfg(test)]
impl Entry {
    pub fn as_line(&self) -> Option<String> {
        match self {
            Self::Label { label, text } => Some(format!(
                "{label}  {}",
                text.render(crate::Language::English)
            )),
            _ => None,
        }
    }
}

#[derive(Default)]
struct Run {
    message: Option<usize>,
    required: Option<Vec<Check>>,
    changed: bool,
}

#[derive(Default)]
pub struct Transcript {
    pub lines: Vec<Entry>,
    run: Run,
    checkpoints: Vec<(usize, usize)>,
    #[cfg(feature = "learning")]
    pack_notices: HashMap<(String, u32, String), usize>,
    active: HashMap<String, usize>,
    /// Commands whose tool has not appeared yet.
    early: HashMap<String, (Option<Command>, Vec<crate::changes::FileChange>)>,
    pending_writes: Vec<usize>,
    check_wait: Option<Duration>,
    /// A v1 tool span immediately precedes its ordered finish event.
    measured: Option<(Duration, Duration)>,
    partial: Option<usize>,
    pub pending_goal: Option<String>,
    /// What the messages of this session cost so far.
    pub used: Used,
    written: Written,
}

/// Tokens and money. Local models have no price.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Used {
    pub input: u64,
    pub output: u64,
    usd_micros: Option<u64>,
}

impl Used {
    fn add(&mut self, tokens: ievolve_core::Usage, usd_micros: Option<u64>) {
        self.input = self.input.saturating_add(tokens.input);
        self.output = self.output.saturating_add(tokens.output);
        if let Some(cost) = usd_micros {
            self.usd_micros = Some(self.usd_micros.unwrap_or_default().saturating_add(cost));
        }
    }

    pub fn cost(&self) -> Option<String> {
        self.usd_micros
            .map(|n| format!("${}.{:06}", n / 1_000_000, n % 1_000_000))
    }
}

/// The part that is already in the history of the terminal.
#[derive(Default)]
struct Written {
    entries: usize,
    /// Bytes of the next entry, up to the end of a line.
    bytes: usize,
}

impl Transcript {
    pub fn line_stats(&mut self, message: usize, mut stats: Vec<ievolve_runtime::LineStats>) {
        if self.undo_message() != Some(message) {
            return;
        }
        if let Some(Entry::Summary(report)) = self
            .lines
            .iter_mut()
            .rev()
            .find(|e| matches!(e, Entry::Summary(_)))
        {
            stats.retain(|s| report.changed.contains(&s.path));
            report.stats = stats;
        }
    }

    /// Take the rows that can no longer change. Each row is returned once.
    pub fn settle(
        &mut self,
        width: usize,
        display: crate::DisplayOptions,
        running: bool,
    ) -> Vec<ratatui::text::Line<'static>> {
        let mut rows = Vec::new();
        while let Some(entry) = self.lines.get(self.written.entries) {
            let last = self.written.entries + 1 == self.lines.len();
            let open = running
                && match entry {
                    Entry::Tool(tool) => {
                        self.active.values().any(|i| *i == self.written.entries)
                            || tool.command.as_ref().is_some_and(|c| c.result.is_none())
                            || tool.expects_edits()
                    }
                    Entry::Text(_) | Entry::Thinking(_) => last && self.partial.is_some(),
                    // The added and removed lines arrive separately.
                    Entry::Summary(report) => {
                        last && report.stats.is_empty() && !report.changed.is_empty()
                    }
                    _ => false,
                };
            if open {
                if let Some(end) = entry.text().and_then(|text| text.rfind('\n'))
                    && end > self.written.bytes
                {
                    rows.extend(rows::part(entry, self.written.bytes..end, width, display));
                    self.written.bytes = end + 1;
                }
                break;
            }
            rows.extend(rows::part(
                entry,
                self.written.bytes..usize::MAX,
                width,
                display,
            ));
            self.written = Written {
                entries: self.written.entries + 1,
                bytes: 0,
            };
        }
        rows
    }

    /// The rows after those that `settle` returned.
    pub fn unsettled(
        &self,
        width: usize,
        display: crate::DisplayOptions,
    ) -> Vec<ratatui::text::Line<'static>> {
        let mut start = self.written.bytes;
        let mut rows = Vec::new();
        for entry in self.lines.iter().skip(self.written.entries) {
            rows.extend(rows::part(entry, start..usize::MAX, width, display));
            start = 0;
        }
        rows
    }

    pub fn undo_message(&self) -> Option<usize> {
        self.run.message.filter(|_| self.run.changed)
    }

    pub fn push(&mut self, line: String) {
        self.lines.push(line.into());
    }

    pub fn push_localized(&mut self, label: &'static str, english: String, chinese: String) {
        self.lines.push(Entry::Label {
            label: label.into(),
            text: Message::Localized { english, chinese },
        });
    }

    /// The last complete reply. A task can end with several parts.
    pub fn last_reply(&self) -> Option<String> {
        let from_end = self.lines.iter().rev();
        let mut parts: Vec<&str> = from_end
            .skip_while(|entry| !matches!(entry, Entry::Text(_)))
            .map_while(|entry| match entry {
                Entry::Text(text) => Some(text.trim()),
                _ => None,
            })
            .collect();
        parts.reverse();
        let reply = parts.join("\n\n");
        (!reply.is_empty()).then_some(reply)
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

    /// Events and tool reports take different routes, so either can come first.
    pub fn tool(&mut self, update: ToolUpdate) {
        let (ToolUpdate::Started { id, .. }
        | ToolUpdate::Finished { id, .. }
        | ToolUpdate::Edited { id, .. }) = &update;
        // Checks report their command and result in the receipt.
        if id.starts_with("accept-") {
            return;
        }
        // An earlier message can hold the same ID.
        let tool = self
            .lines
            .iter_mut()
            .rev()
            .take_while(|entry| !matches!(entry, Entry::User { .. }))
            .find_map(|entry| match entry {
                Entry::Tool(tool) if tool.id == *id => Some(tool),
                _ => None,
            });
        let (command, edits) = match tool {
            Some(tool) => (&mut tool.command, &mut tool.edits),
            None => {
                let early = self.early.entry(id.clone()).or_default();
                (&mut early.0, &mut early.1)
            }
        };
        match update {
            ToolUpdate::Started { command: text, .. } => {
                command.get_or_insert_default().text = text;
            }
            ToolUpdate::Finished {
                output,
                hidden,
                exit,
                ok,
                elapsed,
                ..
            } => {
                command.get_or_insert_default().result = Some(CommandResult {
                    output,
                    hidden,
                    exit,
                    ok,
                    elapsed,
                });
            }
            ToolUpdate::Edited { files, .. } => {
                edits.extend(files.iter().map(crate::changes::FileChange::new));
            }
        }
    }

    pub fn begin_check(&mut self) {
        self.check_wait = Some(Duration::ZERO);
    }

    pub fn waited(&mut self, delay: Duration) {
        // Verification emits Working before Checked. Consume its timer only
        // with the receipt. Never apportion a delay across parallel tools.
        if let Some(wait) = &mut self.check_wait {
            *wait += delay;
        } else if self.active.len() == 1
            && let Some(index) = self.active.values().next()
            && let Entry::Tool(tool) = &mut self.lines[*index]
        {
            tool.wait += delay;
        }
    }

    fn clear_pending_writes(&mut self) {
        for index in self.pending_writes.drain(..) {
            if let Some(Entry::Tool(tool)) = self.lines.get_mut(index) {
                tool.pending_check = false;
            }
        }
    }

    // An interrupted call has no result. Retain its row but stop timing it
    // and never match its ID with a later run.
    pub fn finish(&mut self) {
        self.clear_pending_writes();
        self.check_wait = None;
        self.measured = None;
        self.partial = None;
        self.early.clear();
        for (_, index) in self.active.drain() {
            if let Entry::Tool(tool) = &mut self.lines[index] {
                tool.started = None;
            }
        }
    }

    pub fn apply(&mut self, event: AgentEvent) {
        self.reduce(event, None);
    }

    // Project advice belongs only to the controller. On reopening a session,
    // use current project notices instead of stale notices in the journal.
    pub(super) fn apply_shared(&mut self, event: AgentEvent) {
        if !matches!(event, AgentEvent::PackNotice { .. }) {
            self.apply(event);
        }
    }

    #[cfg(feature = "learning")]
    pub(crate) fn pack_notice(&mut self, notice: ievolve_runtime::pack::PackNotice) {
        let key = (notice.pack, notice.version, notice.reason);
        let std::collections::hash_map::Entry::Vacant(slot) = self.pack_notices.entry(key) else {
            return;
        };
        let (pack, version, reason) = slot.key();
        if let Some((en, zh)) =
            crate::packs::notices::render(pack, *version, &notice.effect_claim, reason)
        {
            slot.insert(self.lines.len());
            self.push_localized("Pack", en, zh);
        }
    }

    pub fn apply_live(&mut self, event: AgentEvent, now: Instant) {
        self.reduce(event, Some(now));
    }

    fn reduce(&mut self, event: AgentEvent, now: Option<Instant>) {
        use AgentEvent::*;
        let measured = self.measured.take();
        if !matches!(event, Text(_) | Thinking(_) | Discarded | Timing(_)) {
            self.partial = None;
        }
        match event {
            Text(text) => self.append(Entry::Text(text)),
            Thinking(text) => self.append(Entry::Thinking(text)),
            Discarded => {
                if let Some(i) = self.partial.take() {
                    let reply = |row: &Entry| matches!(row, Entry::Text(_) | Entry::Thinking(_));
                    let seen = self.written.entries.saturating_sub(i);
                    let gone = self.lines[i..]
                        .iter()
                        .take(seen)
                        .filter(|row| reply(row))
                        .count();
                    let shown = gone > 0 || self.written.bytes > 0;
                    self.written.entries -= gone;
                    self.written.bytes = 0;
                    // A steering message may have arrived between deltas.
                    self.lines.extract_if(i.., |row| reply(row)).for_each(drop);
                    if shown {
                        self.push_localized(
                            "Notice",
                            "The reply above was incomplete. The model is starting it again."
                                .into(),
                            "上面的答复不完整，模型正在重新回答。".into(),
                        );
                    }
                }
            }
            Session { .. } => {
                self.finish();
                self.run = Run::default();
            }
            MemoryLoaded { run, entries } => self.push_localized(
                "Memory",
                format!("Run {run} · loaded {entries:?}"),
                format!("第 {run} 轮 · 已加载 {entries:?}"),
            ),
            MemoryCited { run, entries } => self.push_localized(
                "Memory",
                format!("Run {run} · used {entries:?}"),
                format!("第 {run} 轮 · 已引用 {entries:?}"),
            ),
            Pack(pack) => {
                let title = format!("{} v{}", pack.id, pack.version);
                let action = format!("{} → {}", pack.action, pack.result);
                let benefit_zh = match pack.effect_claim.as_str() {
                    "unproven" => "效果尚未证实".into(),
                    claim => format!("效果 {claim}"),
                };
                self.push_localized(
                    "Pack",
                    format!(
                        "{title} · Benefit {}\n{} · reason {} · {action}",
                        pack.effect_claim, pack.moment, pack.reason
                    ),
                    format!(
                        "{title} · {benefit_zh}\n{} · 原因 {} · {action}",
                        pack.moment, pack.reason
                    ),
                );
            }
            #[cfg(feature = "learning")]
            PackNotice {
                pack,
                version,
                effect_claim,
                reason,
                ..
            } => {
                self.pack_notice(ievolve_runtime::pack::PackNotice {
                    pack,
                    version,
                    effect_claim,
                    reason,
                });
            }
            #[cfg(not(feature = "learning"))]
            PackNotice { .. } => {}
            Notice(text) => self.push(format!("Notice  {text}")),
            Paused => self.push_localized("", "Paused by user".into(), "用户已暂停任务".into()),
            Resumed => self.push_localized("", "Resumed by user".into(), "用户已继续任务".into()),
            ToolSkipped { name, .. } => self.push_localized(
                "",
                format!("Skipped while pausing · {name}"),
                format!("暂停时已跳过 · {name}"),
            ),
            Compacted { summary } => self.push(format!("Summary  {summary}")),
            Checkpoint { message } => {
                self.finish();
                self.run = Run {
                    message: Some(message),
                    ..Run::default()
                };
                self.checkpoints.push((message, self.lines.len()));
                self.lines.push(Entry::User {
                    message,
                    goal: self.pending_goal.take(),
                });
            }
            Rewound { message } => {
                self.finish();
                self.run = Run::default();
                if let Some(i) = self.checkpoints.iter().position(|(n, _)| *n == message) {
                    self.lines.truncate(self.checkpoints[i].1);
                    #[cfg(feature = "learning")]
                    self.pack_notices.retain(|_, i| *i < self.lines.len());
                    self.checkpoints.truncate(i);
                    if self.written.entries >= self.lines.len() {
                        self.written = Written {
                            entries: self.lines.len(),
                            bytes: 0,
                        };
                    }
                }
                self.push_localized(
                    "",
                    format!("Restored before message #{message}"),
                    format!("已恢复到消息 #{message} 之前"),
                );
            }
            PlanUpdated(plan) => self.push(plan.lines().join("\n")),
            Plan(steps) => self.push(format!("Plan  {}", steps.join("\n"))),
            Question { question, options } => {
                self.push(format!("Question  {question}\n{}", options.join("  /  ")))
            }
            ApprovalRequested { request, effects } => self.lines.push(Entry::Label {
                label: "Review".into(),
                text: Message::Approval(crate::decision::Details::new(&request, &effects)),
            }),
            ToolStarted { id, name, effects } => {
                if self.active.contains_key(&id) {
                    return;
                }
                self.active.insert(id.clone(), self.lines.len());
                let (command, edits) = self.early.remove(&id).unwrap_or_default();
                self.lines.push(Entry::Tool(Tool {
                    command,
                    edits,
                    id,
                    name,
                    effects,
                    started: now,
                    finished: None,
                    ok: None,
                    pending_check: false,
                    elapsed: None,
                    wait: Duration::ZERO,
                }));
            }
            Timing(t) if t.version == 1 => match t.work {
                ievolve_core::Work::Tool { approval_ms, .. } => {
                    self.measured = Some((
                        Duration::from_millis(t.elapsed_ms),
                        Duration::from_millis(approval_ms.min(t.elapsed_ms)),
                    ));
                }
                ievolve_core::Work::Verification { approval_ms, .. } => {
                    self.check_wait = Some(Duration::from_millis(approval_ms.min(t.elapsed_ms)));
                }
                _ => {}
            },
            Timing(_) => {}
            Child(task) => {
                use ievolve_core::ChildState::*;
                let (en, zh) = match task.state {
                    Running => ("running", "运行中"),
                    Completed => ("completed", "已完成"),
                    Cancelled => ("cancelled", "已取消"),
                    Failed => ("failed", "失败"),
                    Stale => ("stale", "项目已变更，结论过期"),
                    Interrupted => ("interrupted", "已中断"),
                };
                self.push_localized(
                    "",
                    format!("Read-only child {} · {en}", task.child),
                    format!("只读子任务 {} · {zh}", task.child),
                );
            }
            Worker(step) => {
                self.push(ievolve_runtime::agents::progress::ProgressLine::from(step).to_string())
            }
            ToolFinished { id, ok } => {
                if let Some(index) = self.active.remove(&id)
                    && let Entry::Tool(tool) = &mut self.lines[index]
                {
                    tool.ok = Some(ok);
                    tool.finished = now;
                    if ok && tool.effects.iter().any(|e| matches!(e, Effect::Write(_))) {
                        tool.pending_check = true;
                        self.pending_writes.push(index);
                    }
                    let observed = tool
                        .started
                        .take()
                        .zip(now)
                        .and_then(|(start, end)| end.checked_duration_since(start));
                    if let Some((elapsed, wait)) = measured {
                        tool.elapsed = Some(elapsed);
                        tool.wait = wait;
                    } else {
                        tool.elapsed = observed;
                    }
                }
            }
            Acceptance(checks) => {
                self.run.required = Some(checks.clone());
                self.lines.push(Entry::Acceptance(checks));
            }
            Publication(status) => {
                let counts = (
                    status.applied.len(),
                    status.pending.len(),
                    status.conflicts.len(),
                );
                self.push_localized(
                    "Notice",
                    format!(
                        "Files on disk {} · Pending {} · Conflicts {}",
                        counts.0, counts.1, counts.2
                    ),
                    format!(
                        "已写入 {} · 待写入 {} · 冲突 {}",
                        counts.0, counts.1, counts.2
                    ),
                );
                if status.revised {
                    self.push_localized("Notice",
                        "The revised specification passed a fresh check. The original requirement failed.".into(),
                        "新规格已重新验收通过，原要求仍未通过。".into());
                }
            }
            Checked(receipt) => {
                self.clear_pending_writes();
                self.lines.push(Entry::Checked(
                    receipt,
                    self.check_wait.take().unwrap_or_default(),
                ));
            }
            Summary {
                changed,
                checks,
                verdict,
            } => {
                self.finish();
                self.run.changed = !changed.is_empty();
                // A stream without Acceptance can only describe the checks in
                // the final summary. An explicitly empty list stays empty.
                let required = self
                    .run
                    .required
                    .take()
                    .unwrap_or_else(|| checks.iter().map(|r| r.check.clone()).collect());
                self.lines.push(Entry::Summary(Report {
                    repair: Repair::from_turn(&self.lines, &changed, &checks),
                    stats: vec![],
                    changed,
                    required,
                    checks,
                    verdict,
                }));
            }
            Usage { tokens, usd_micros } => {
                self.used.add(tokens, usd_micros);
                let cost = usd_micros
                    .map(|n| format!("  ·  ${}.{:06}", n / 1_000_000, n % 1_000_000))
                    .unwrap_or_default();
                self.push_localized(
                    "Usage",
                    format!("{} in  ·  {} out{cost}", tokens.input, tokens.output),
                    format!("输入 {}  ·  输出 {}{cost}", tokens.input, tokens.output),
                );
            }
            Unknown { .. } => self.push_localized("", "Unknown event".into(), "未知事件".into()),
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
    fn an_interrupted_reader_replays_as_a_label_without_charging_the_parent() {
        let mut chat = Transcript::default();
        chat.apply(Child(ievolve_core::ChildTask {
            child: "abc".into(),
            baseline: "private-snapshot".into(),
            state: ievolve_core::ChildState::Interrupted,
            requests: 1,
            tokens: Default::default(),
            usd_micros: 100,
        }));
        assert!(matches!(chat.lines.as_slice(), [Entry::Label {
            text: Message::Localized { english, chinese }, ..
        }] if english == "Read-only child abc · interrupted" && chinese == "只读子任务 abc · 已中断"));
    }

    #[test]
    fn measured_time_replaces_arrival_delays_on_live_and_replayed_calls() {
        for live in [true, false] {
            let now = Instant::now();
            let mut chat = Transcript::default();
            for id in ["a", "b"] {
                chat.reduce(start(id, vec![]), live.then_some(now));
            }
            let later = live.then_some(now + Duration::from_secs(6));
            chat.reduce(end("a", true), later);
            chat.waited(Duration::from_secs(1));
            chat.reduce(
                Timing(ievolve_core::Timing {
                    version: 1,
                    run: 1,
                    turn: 1,
                    start_ms: 0,
                    elapsed_ms: 90,
                    outcome: ievolve_core::TimingOutcome::Completed,
                    work: ievolve_core::Work::Tool {
                        call: 2,
                        queued_ms: 10,
                        running_ms: 60,
                        approval_ms: 30,
                        child: None,
                    },
                }),
                later,
            );
            chat.reduce(end("b", true), later);
            let [Entry::Tool(a), Entry::Tool(b)] = chat.lines.as_slice() else {
                panic!("missing ordered tool rows")
            };
            assert_eq!(a.elapsed, live.then_some(Duration::from_secs(6)));
            assert_eq!(b.elapsed, Some(Duration::from_millis(90)));
            assert_eq!(b.wait, Duration::from_millis(30));
        }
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
    fn a_command_joins_its_tool_whichever_comes_first() {
        let begun = |id: &str| ToolUpdate::Started {
            id: id.into(),
            command: "npm test".into(),
        };
        let done = |id: &str| ToolUpdate::Finished {
            id: id.into(),
            output: "3 passed".into(),
            hidden: 2,
            exit: Some(0),
            ok: true,
            elapsed: Duration::from_secs(1),
        };
        for early in [true, false] {
            let mut chat = Transcript::default();
            if early {
                chat.tool(begun("a"));
                assert!(chat.lines.is_empty());
            }
            chat.apply(start("a", vec![]));
            if !early {
                chat.tool(begun("a"));
            }
            chat.apply(end("a", true));
            chat.tool(done("a"));
            chat.tool(begun("accept-1"));
            let [Entry::Tool(tool)] = chat.lines.as_slice() else {
                panic!("expected one tool");
            };
            let command = tool.command.as_ref();
            assert_eq!(command.map(|c| c.text.as_str()), Some("npm test"));
            assert!(command.is_some_and(|c| c.result.as_ref().is_some_and(|r| r.hidden == 2)));
        }
    }

    /// Printed rows cannot change, so an edit waits a moment for its lines.
    #[test]
    fn an_edit_is_printed_together_with_its_changed_lines() {
        let display = crate::DisplayOptions::default();
        for sent in [true, false] {
            let mut chat = Transcript::default();
            let now = Instant::now();
            let effects = vec![Effect::Write("a.js".into())];
            chat.apply_live(start("a", effects), now);
            chat.apply_live(end("a", true), now);
            assert!(chat.settle(80, display, true).is_empty());
            assert!(!chat.unsettled(80, display).is_empty());
            if sent {
                chat.tool(ToolUpdate::Edited {
                    id: "a".into(),
                    files: vec![ievolve_runtime::ReplacementPreview {
                        path: "a.js".into(),
                        before: None,
                        after: "one\n".into(),
                    }],
                });
            } else {
                std::thread::sleep(Duration::from_millis(510));
            }
            let rows = plain(chat.settle(80, display, true));
            assert_eq!(rows.len(), if sent { 2 } else { 1 }, "{rows:?}");
        }
    }

    fn plain(rows: Vec<ratatui::text::Line<'static>>) -> Vec<String> {
        rows.iter()
            .map(|row| row.to_string().trim_end().to_owned())
            .collect()
    }

    /// Each row is final when it is returned, whatever arrives later.
    #[test]
    fn settled_rows_add_up_to_the_whole_conversation() {
        let display = crate::DisplayOptions::default();
        for width in [8, 40, 80] {
            let mut chat = Transcript::default();
            let mut seen = vec![];
            let events = [
                Checkpoint { message: 1 },
                Text("First ".into()),
                Text("line\nSecond 第二行".into()),
                Text(" goes on\n\nThird".into()),
                start("a", vec![]),
                start("b", vec![]),
                end("b", true),
                Text("While a runs\nmore".into()),
                end("a", true),
                Thinking("hm\nhm".into()),
                Text("Done.\n".into()),
            ];
            for event in events {
                chat.apply(event);
                seen.extend(plain(chat.settle(width, display, true)));
                let mut now = seen.clone();
                now.extend(plain(chat.unsettled(width, display)));
                let mut whole: Vec<_> = chat
                    .lines
                    .iter()
                    .flat_map(|e| plain(entry_rows(e, width, display, false)))
                    .collect();
                // A line break at the end shows no empty row while it is last.
                if whole.last().is_some_and(String::is_empty) && now.len() < whole.len() {
                    whole.pop();
                }
                assert_eq!(now, whole);
            }
            // The row of a waits for its result, and b keeps its place after a.
            chat.finish();
            seen.extend(plain(chat.settle(width, display, false)));
            assert!(chat.unsettled(width, display).is_empty());
            assert!(chat.settle(width, display, false).is_empty());
            let at = |text: &str| seen.iter().position(|row| row.contains(text));
            assert!(at("First") < at("Third") && at("Third") < at("While"));
        }
    }

    #[test]
    fn a_withdrawn_reply_and_an_undo_add_an_explanation() {
        let display = crate::DisplayOptions::default();
        let mut chat = Transcript::default();
        let notice = |rows: Vec<String>| rows.iter().any(|row| row.contains("incomplete"));
        // Nothing was written yet, so there is nothing to explain.
        chat.apply(Checkpoint { message: 1 });
        chat.apply(Text("Half a line".into()));
        assert_eq!(plain(chat.settle(40, display, true)).len(), 1);
        chat.apply(Discarded);
        assert!(!notice(plain(chat.settle(40, display, true))));
        chat.apply(Text("A line\nand a half".into()));
        assert_eq!(plain(chat.settle(40, display, true)).len(), 1);
        chat.apply(Discarded);
        assert!(notice(plain(chat.settle(40, display, true))));
        chat.apply(Text("Again".into()));
        chat.finish();
        assert_eq!(
            plain(chat.settle(40, display, false)),
            ["● Model note  Again"]
        );
        chat.apply(Checkpoint { message: 2 });
        chat.push("Notice  kept".into());
        chat.settle(40, display, false);
        chat.apply(Rewound { message: 2 });
        assert_eq!(
            plain(chat.settle(40, display, false)),
            ["Restored before message #2"]
        );
        chat.push("Notice  next".into());
        assert_eq!(plain(chat.settle(40, display, false)), ["Notice  next"]);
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

    #[test]
    fn approval_time_belongs_only_to_the_current_operation() {
        let mut chat = Transcript::default();
        let now = Instant::now();
        let delay = Duration::from_secs(10);
        let work = Duration::from_millis(23);
        chat.apply_live(start("write", vec![]), now);
        chat.waited(delay);
        chat.apply_live(end("write", true), now + delay + work);
        chat.begin_check();
        chat.waited(delay);
        chat.waited(delay);
        chat.apply_live(Checked(receipt(Verdict::Passed, "")), now);
        chat.begin_check();
        chat.apply_live(Checked(receipt(Verdict::Failed, "")), now);
        let [
            Entry::Tool(tool),
            Entry::Checked(_, first),
            Entry::Checked(_, next),
        ] = chat.lines.as_slice()
        else {
            panic!("expected tool and checks")
        };
        assert_eq!(
            tool.elapsed.map(|d| d.saturating_sub(tool.wait)),
            Some(work)
        );
        assert_eq!((*first, *next), (delay * 2, Duration::ZERO));
    }

    fn receipt(verdict: Verdict, output: &str) -> CheckResult {
        CheckResult {
            evidence: None,
            check: Check {
                shell: ievolve_core::CheckShell::PosixSh,
                requirement: "Empty cart default".into(),
                command: "grep -Fq 'totalCents(cart = [])' cart.js".into(),
            },
            started_ms: 120,
            duration_ms: 71,
            verdict,
            output: output.into(),
        }
    }

    fn summary(checks: Vec<CheckResult>, verdict: Verdict) -> AgentEvent {
        Summary {
            changed: vec!["cart.js".into()],
            checks,
            verdict,
        }
    }

    #[test]
    fn only_the_final_revision_counts_but_replay_keeps_failed_attempts() {
        let fail = receipt(Verdict::Failed, "missing_empty_array");
        let pass = receipt(Verdict::Passed, "");
        let mut live = Transcript::default();
        let mut replay = Transcript::default();
        for event in [
            Checkpoint { message: 7 },
            Acceptance(vec![pass.check.clone()]),
            Checked(fail.clone()),
            Text("fixed".into()),
            Checked(pass.clone()),
            summary(vec![pass.clone()], Verdict::Passed),
        ] {
            live.apply_live(event.clone(), Instant::now());
            replay.apply(event);
        }
        assert_eq!(live.lines, replay.lines);
        assert_eq!(live.undo_message(), Some(7));
        let [
            _,
            Entry::Acceptance(required),
            Entry::Checked(first, _),
            _,
            Entry::Checked(last, _),
            Entry::Summary(report),
        ] = live.lines.as_slice()
        else {
            panic!("expected the two attempts and one final report")
        };
        assert_eq!(required, &report.required);
        assert_eq!((first, last), (&fail, &pass));
        assert_eq!(report.checks, [pass]);
        assert_eq!(report.counts(), (1, 1));
        assert_eq!(report.display_verdict(), Verdict::Passed);
        assert_eq!(report.missing().count(), 0);
    }

    #[test]
    fn a_missing_or_incomplete_check_cannot_promote_a_verdict() {
        let pass = receipt(Verdict::Passed, "");
        let mut report = Report {
            repair: None,
            stats: vec![],
            changed: vec!["cart.js".into()],
            required: vec![pass.check.clone()],
            checks: vec![pass],
            verdict: Verdict::NotVerified,
        };
        assert_eq!(report.display_verdict(), Verdict::NotVerified);
        report.verdict = Verdict::Failed;
        assert_eq!(report.display_verdict(), Verdict::Failed);
        report.verdict = Verdict::Passed;
        for exit in [126, 127] {
            report.checks[0] = receipt(Verdict::NotVerified, &format!("exit {exit}"));
            assert_eq!(report.display_verdict(), Verdict::NotVerified);
        }
        report.checks[0] = receipt(Verdict::Passed, "");
        report.required[0].command = "node --test".into();
        assert_eq!(report.counts(), (0, 1));
        assert_eq!(report.missing().next(), report.required.first());
        assert_eq!(report.display_verdict(), Verdict::NotVerified);
        report.required.clear();
        report.checks.clear();
        assert_eq!(report.display_verdict(), Verdict::NotVerified);
    }

    #[test]
    fn no_edit_and_rewound_runs_never_reuse_completion_guidance() {
        let pass = receipt(Verdict::Passed, "");
        let mut chat = Transcript::default();
        chat.apply(Checkpoint { message: 1 });
        chat.apply(Text("done".into()));
        chat.apply(Checked(pass.clone()));
        assert!(
            chat.lines
                .iter()
                .all(|row| !matches!(row, Entry::Summary(_)))
        );
        assert_eq!(chat.undo_message(), None);
        chat.apply(summary(vec![pass], Verdict::Passed));
        chat.finish();
        assert_eq!(chat.undo_message(), Some(1));
        chat.apply(Checkpoint { message: 2 });
        assert_eq!(chat.undo_message(), None);
        chat.apply(summary(vec![], Verdict::NotVerified));
        assert_eq!(chat.undo_message(), Some(2));
        chat.apply(Rewound { message: 2 });
        assert_eq!(chat.undo_message(), None);
        assert_eq!(
            chat.lines
                .iter()
                .filter(|row| matches!(row, Entry::Summary(_)))
                .count(),
            1
        );
        chat.apply(Session {
            id: "another".into(),
        });
        chat.apply(summary(vec![], Verdict::NotVerified));
        assert_eq!(chat.undo_message(), None);
    }
}
