//! The list for everything that the user can choose from.
use crate::{
    DisplayOptions, Language, Theme, command,
    composer::Menu,
    motion::AMBER,
    text::{MUTED, RULE, clipped, put, safe, start, wrap, wrap_words},
};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Stylize},
    text::Line,
    widgets::Paragraph,
};
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Commands,
    Files,
    /// Results of a search in the draft.
    Earlier,
    /// Where undo can go back to.
    Undo,
    Models,
    Efforts,
    Modes,
    Sessions,
    /// Suggested answers to a question from the model.
    Answers,
    Servers,
    /// A decision with this title.
    Ask(&'static str),
    /// Something hidden goes into the draft. The rows explain it.
    Key(&'static str),
    Shortcuts,
    Help,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Row {
    pub text: String,
    pub about: String,
}

impl From<String> for Row {
    fn from(text: String) -> Self {
        Self {
            text,
            about: String::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct List {
    pub kind: Kind,
    pub rows: Vec<Row>,
    pub selected: usize,
    /// More entries can appear soon.
    pub loading: bool,
    /// Keys count. Until then no entry looks selected.
    pub ready: bool,
}

/// A message on one row.
pub(crate) fn one_row(text: &str) -> String {
    text.trim().replace('\n', " ↵ ").replace('\t', " ")
}

fn selected_row(mut line: Line<'static>, width: usize, display: DisplayOptions) -> Line<'static> {
    line.push_span(" ".repeat(width.saturating_sub(line.width())));
    line = line.fg(AMBER);
    if display.theme == Theme::Dark {
        line.bg(Color::Rgb(58, 44, 34))
    } else {
        line.reversed()
    }
}

/// Numbered choices with their complete text. Each row comes with the number of
/// its choice.
pub(crate) fn choices<'a>(
    labels: impl IntoIterator<Item = &'a str>,
    selected: Option<usize>,
    width: usize,
    display: DisplayOptions,
) -> Vec<(usize, Line<'static>)> {
    let mut rows = Vec::new();
    for (i, label) in labels.into_iter().enumerate() {
        let on = selected == Some(i);
        let number = format!("{} {}. ", if on { "❯" } else { " " }, i + 1);
        let indent = " ".repeat(number.width());
        let label = safe(label);
        let room = width.saturating_sub(number.width()).max(1);
        for (n, part) in wrap(&label, room).into_iter().enumerate() {
            let start = if n == 0 { &number } else { &indent };
            let line = Line::from(vec![start.clone().bold(), part.to_owned().into()]);
            let line = if on {
                selected_row(line, width, display)
            } else {
                line
            };
            rows.push((i, line));
        }
    }
    rows
}

impl List {
    pub fn new(kind: Kind, rows: Vec<Row>, selected: usize) -> Self {
        Self {
            kind,
            selected: selected.min(rows.len().saturating_sub(1)),
            rows,
            loading: false,
            ready: true,
        }
    }

    pub fn commands(menu: &Menu, running: bool, l: Language) -> Self {
        let rows = menu.names.iter().map(|name| {
            let about = command::find(name).map(|command| {
                let about = l.text(command.about.0, command.about.1);
                match command.running.about(l) {
                    rule if running && !rule.is_empty() => format!("{rule} · {about}"),
                    _ => about.into(),
                }
            });
            Row {
                text: (*name).into(),
                about: about.unwrap_or_default(),
            }
        });
        Self::new(Kind::Commands, rows.collect(), menu.selected)
    }

    fn title(&self, l: Language) -> Option<&'static str> {
        Some(match self.kind {
            Kind::Commands | Kind::Files | Kind::Answers => return None,
            Kind::Earlier => l.text("Search earlier messages", "搜索以前的消息"),
            Kind::Undo => l.text(
                "Undo the conversation and file changes from",
                "撤销对话和文件改动，从这条消息开始",
            ),
            Kind::Models => l.text("Model", "模型"),
            Kind::Efforts => l.text("Reasoning effort", "推理强度"),
            Kind::Modes => l.text("Permissions", "权限模式"),
            Kind::Sessions => l.text("Resume a session", "继续以前的会话"),
            Kind::Servers => l.text("MCP servers", "MCP 服务"),
            Kind::Ask(title) | Kind::Key(title) => title,
            Kind::Shortcuts => l.text("Shortcuts", "快捷键"),
            Kind::Help => l.text("Commands and shortcuts", "命令和快捷键"),
        })
    }

    /// The complete text matters, so it can use several rows.
    fn numbered(&self) -> bool {
        matches!(self.kind, Kind::Answers | Kind::Ask(_))
    }

    fn body(&self, width: usize, display: DisplayOptions) -> Vec<(usize, Line<'static>)> {
        if self.numbered() {
            let labels = self.rows.iter().map(|row| row.text.as_str());
            return choices(labels, self.ready.then_some(self.selected), width, display);
        }
        if let Kind::Key(_) = self.kind {
            let rows = self.rows.iter().enumerate();
            let wrapped = |(i, row): (usize, &Row)| {
                let rows = wrap(&row.text, width.max(1)).into_iter();
                let line = |text: &str| (i, Line::from(text.to_owned()).fg(MUTED));
                rows.map(line).collect::<Vec<_>>()
            };
            return rows.flat_map(wrapped).collect();
        }
        if self.kind == Kind::Help {
            return self.help(width);
        }
        let room = width.saturating_sub(2);
        let widest = self.rows.iter().map(|row| row.text.width()).max();
        let gap = match self.kind {
            Kind::Commands if width >= 70 => 19,
            Kind::Commands => 14,
            _ => widest.unwrap_or_default() + 2,
        };
        let row = |(i, row): (usize, &Row)| {
            let on = i == self.selected && self.ready && self.kind != Kind::Shortcuts;
            let mut line = Line::from(if on { "❯ " } else { "  " }.bold());
            match self.kind {
                Kind::Commands => {
                    line.push_span(format!("/{}", row.text).bold());
                }
                // The end of a path says more than its start.
                Kind::Files => line.push_span(clipped(&safe(&row.text), room)),
                Kind::Models | Kind::Efforts | Kind::Modes | Kind::Servers | Kind::Shortcuts => {
                    line.push_span(start(&safe(&row.text), room).bold());
                }
                _ => line.push_span(start(&safe(&row.text), room)),
            }
            if !row.about.is_empty() {
                line.push_span(" ".repeat((gap + 2).saturating_sub(line.width()).max(1)));
                let about = start(&safe(&row.about), width.saturating_sub(line.width()));
                line.push_span(about.fg(if on { AMBER } else { MUTED }));
            }
            let line = if on {
                selected_row(line, width, display)
            } else {
                line
            };
            (i, line)
        };
        self.rows.iter().enumerate().map(row).collect()
    }

    /// Every text is complete. On narrow screens it starts below its command.
    fn help(&self, width: usize) -> Vec<(usize, Line<'static>)> {
        let widest = self.rows.iter().map(|row| row.text.width()).max();
        let indent = match widest.unwrap_or_default() + 4 {
            wide if wide * 2 > width => 4.min(width / 2),
            fits => fits,
        };
        let mut lines = Vec::new();
        for (i, row) in self.rows.iter().enumerate() {
            let mut line = Line::from(vec!["  ".into(), row.text.clone().bold()]);
            if line.width() + 1 > indent {
                lines.push((i, std::mem::take(&mut line)));
            }
            for part in wrap_words(&row.about, width.saturating_sub(indent).max(1)) {
                line.push_span(" ".repeat(indent.saturating_sub(line.width())));
                line.push_span(part.to_owned().fg(MUTED));
                lines.push((i, std::mem::take(&mut line)));
            }
        }
        lines
    }

    pub fn height(&self, width: usize) -> u16 {
        const SHOWN: usize = 8;
        let rows = match self.kind {
            Kind::Shortcuts | Kind::Models => self.rows.len(),
            Kind::Help => 12,
            Kind::Key(_) => self.body(width, DisplayOptions::default()).len(),
            _ if self.numbered() => self.body(width, DisplayOptions::default()).len(),
            _ => self.rows.len().min(SHOWN),
        };
        let title = self.title(Language::English).is_some();
        u16::try_from(rows.max(1) + 2 + usize::from(title)).unwrap_or(u16::MAX)
    }

    fn keys(&self, l: Language) -> [&'static str; 4] {
        match self.kind {
            Kind::Commands | Kind::Files | Kind::Earlier => [
                l.text(
                    "↑↓ Select   Tab / Enter Fill   Esc Close",
                    "↑↓ 选择   Tab / Enter 填入   Esc 关闭",
                ),
                "↑↓  Tab/Enter  Esc",
                "Tab/Enter Esc",
                "Tab",
            ],
            Kind::Undo => [
                l.text(
                    "↑↓ Select   Enter Undo   Esc Close",
                    "↑↓ 选择   Enter 撤销   Esc 关闭",
                ),
                "↑↓  Enter  Esc",
                "Enter Esc",
                "Esc",
            ],
            Kind::Answers => [
                l.text(
                    "↑↓ Select   Enter Answer   Esc Stop the task",
                    "↑↓ 选择   Enter 回答   Esc 停止任务",
                ),
                "↑↓  Enter  Esc",
                "Enter Esc",
                "Esc",
            ],
            Kind::Key(_) => [
                l.text(
                    "Enter Save   Ctrl+U Clear   Esc Cancel",
                    "Enter 保存   Ctrl+U 清空   Esc 取消",
                ),
                "Enter  Ctrl+U  Esc",
                "Enter Esc",
                "Esc",
            ],
            Kind::Shortcuts | Kind::Help => [
                l.text(
                    "↑↓ Scroll   Esc Close   or just keep typing",
                    "↑↓ 滚动   Esc 关闭   也可以直接输入",
                ),
                "↑↓  Esc",
                "↑↓ Esc",
                "Esc",
            ],
            Kind::Models
            | Kind::Efforts
            | Kind::Modes
            | Kind::Sessions
            | Kind::Servers
            | Kind::Ask(_) => [
                l.text(
                    "↑↓ Select   Enter Choose   Esc Close",
                    "↑↓ 选择   Enter 确定   Esc 关闭",
                ),
                "↑↓  Enter  Esc",
                "Enter Esc",
                "Esc",
            ],
        }
    }

    /// What to say when there is nothing to choose, and the word for counting.
    fn words(&self, l: Language) -> (&'static str, &'static str) {
        match self.kind {
            Kind::Commands => (
                l.text("No matching commands", "无匹配命令"),
                l.text("command", "个命令"),
            ),
            Kind::Files => (
                l.text("No matching files", "无匹配文件"),
                l.text("file", "个文件"),
            ),
            Kind::Earlier | Kind::Undo => (
                l.text("No matching messages", "无匹配消息"),
                l.text("message", "条消息"),
            ),
            Kind::Sessions => (
                l.text("No matching sessions", "没有匹配的会话"),
                l.text("session", "个会话"),
            ),
            _ => ("", ""),
        }
    }

    pub fn draw(&self, buf: &mut Buffer, area: Rect, display: DisplayOptions) {
        let l = display.language;
        let width = usize::from(area.width);
        let mut lines = Vec::new();
        let mut rows = usize::from(area.height.saturating_sub(2));
        if let Some(title) = self.title(l)
            && rows > 1
        {
            rows -= 1;
            lines.push(Line::from(start(title, width)).fg(AMBER).bold());
        }
        let body = self.body(width, display);
        let first = if matches!(self.kind, Kind::Shortcuts | Kind::Help) {
            self.selected.min(body.len().saturating_sub(rows))
        } else {
            // Show the whole selected entry if possible.
            let end = body.iter().rposition(|(i, _)| *i == self.selected);
            let start = body.iter().position(|(i, _)| *i == self.selected);
            let first = end.map_or(0, |end| (end + 1).saturating_sub(rows));
            first.min(start.unwrap_or_default())
        };
        lines.extend(
            body.into_iter()
                .skip(first)
                .take(rows)
                .map(|(_, line)| line),
        );
        let (nothing, noun) = self.words(l);
        if self.rows.is_empty() && rows > 0 && !matches!(self.kind, Kind::Key(_)) {
            let note = if self.loading {
                l.text("Loading…", "正在读取…")
            } else {
                nothing
            };
            lines.push(Line::from(note).fg(MUTED));
        }
        if area.height > 1 {
            lines.push(Line::from("─".repeat(width)).fg(RULE));
        }
        let plural = l == Language::English && self.rows.len() != 1;
        let end = if plural { "s" } else { "" };
        let mut count = format!("{} {noun}{end}", self.rows.len());
        let [long, middle, short, least] = self.keys(l);
        let keys = match width {
            58.. => long,
            30.. => middle,
            13.. => short,
            _ => least,
        };
        if noun.is_empty() || width <= keys.width() + count.width() {
            count.clear();
        }
        let gap = width.saturating_sub(keys.width() + count.width());
        lines.push(Line::from(vec![
            keys.into(),
            " ".repeat(gap).into(),
            count.fg(MUTED),
        ]));
        put(buf, Paragraph::new(lines), area);
    }
}
