//! A list below the draft: commands, files and earlier messages.
use crate::{
    DisplayOptions, Language, Theme, command,
    composer::Menu,
    motion::AMBER,
    text::{MUTED, RULE, clipped, put, safe, start},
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
}

#[derive(Clone, Debug)]
pub(crate) struct List {
    pub kind: Kind,
    pub rows: Vec<String>,
    pub selected: usize,
    /// More entries can appear soon.
    pub loading: bool,
}

/// A message on one row.
pub(crate) fn one_row(text: &str) -> String {
    text.trim().replace('\n', " ↵ ").replace('\t', " ")
}

impl List {
    pub fn commands(menu: &Menu) -> Self {
        Self {
            kind: Kind::Commands,
            rows: menu.names.iter().map(|name| (*name).to_owned()).collect(),
            selected: menu.selected,
            loading: false,
        }
    }

    fn title(&self, l: Language) -> Option<&'static str> {
        match self.kind {
            Kind::Commands | Kind::Files => None,
            Kind::Earlier => Some(l.text("Search earlier messages", "搜索以前的消息")),
            Kind::Undo => Some(l.text(
                "Undo the conversation and file changes from",
                "撤销对话和文件改动，从这条消息开始",
            )),
        }
    }

    pub fn height(&self) -> u16 {
        const SHOWN: usize = 8;
        let rows = match self.kind {
            Kind::Commands => self.rows.len(),
            _ => self.rows.len().min(SHOWN),
        };
        let title = self.title(Language::English).is_some();
        rows.max(1) as u16 + 2 + u16::from(title)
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
        let first = (self.selected + 1).saturating_sub(rows);
        for (i, text) in self.rows.iter().enumerate().skip(first).take(rows) {
            let on = i == self.selected;
            let marker = if on { "❯ " } else { "  " };
            let mut line = Line::from(marker.bold());
            match self.kind {
                Kind::Commands => {
                    let about = command::find(text).map_or("", |c| l.text(c.about.0, c.about.1));
                    let gap = if width >= 70 { 18 } else { 13 };
                    line.push_span(format!("/{text:<gap$}").bold());
                    line.push_span(about.fg(if on { AMBER } else { MUTED }));
                }
                // The end of a path says more than its start.
                Kind::Files => line.push_span(clipped(&safe(text), width.saturating_sub(2))),
                Kind::Earlier | Kind::Undo => {
                    line.push_span(start(&safe(text), width.saturating_sub(2)));
                }
            }
            if on {
                line.push_span(" ".repeat(width.saturating_sub(line.width())));
                line = line.fg(AMBER);
                if display.theme == Theme::Dark {
                    line = line.bg(Color::Rgb(58, 44, 34));
                } else {
                    line = line.reversed();
                }
            }
            lines.push(line);
        }
        if self.rows.is_empty() && rows > 0 {
            let note = match self.kind {
                _ if self.loading => l.text("Loading…", "正在读取…"),
                Kind::Commands => l.text("No matching commands", "无匹配命令"),
                Kind::Files => l.text("No matching files", "无匹配文件"),
                Kind::Earlier | Kind::Undo => l.text("No matching messages", "无匹配消息"),
            };
            lines.push(Line::from(note).fg(MUTED));
        }
        if area.height > 1 {
            lines.push(Line::from("─".repeat(width)).fg(RULE));
        }
        let noun = match self.kind {
            Kind::Commands => l.text("command", "个命令"),
            Kind::Files => l.text("file", "个文件"),
            Kind::Earlier | Kind::Undo => l.text("message", "条消息"),
        };
        let plural = l == Language::English && self.rows.len() != 1;
        let end = if plural { "s" } else { "" };
        let count = format!("{} {noun}{end}", self.rows.len());
        let [long, middle, short, least] = self.keys(l);
        let keys = match width {
            58.. => long,
            30.. => middle,
            13.. => short,
            _ => least,
        };
        let count = if width > keys.width() + count.width() {
            count
        } else {
            String::new()
        };
        let gap = width.saturating_sub(keys.width() + count.width());
        lines.push(Line::from(vec![
            keys.into(),
            " ".repeat(gap).into(),
            count.fg(MUTED),
        ]));
        put(buf, Paragraph::new(lines), area);
    }
}
