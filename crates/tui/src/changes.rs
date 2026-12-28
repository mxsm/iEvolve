//! Changed lines of files, for a finished edit and for the whole session.
use crate::{
    Language,
    motion::AMBER,
    text::{AQUA, FAILURE, MUTED, RULE, clipped, put, safe, wrap},
    view::View,
};
use ievolve_runtime::{CloudAccess, ReplacementPreview, desktop::DiffSign};
use ratatui::{buffer::Buffer, layout::Rect, style::Stylize, text::Line, widgets::Paragraph};
use std::{
    cell::Cell,
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};
use unicode_width::UnicodeWidthStr;

/// The lines of one file that are kept for display.
const KEPT: usize = 400;
/// The lines of all files on the page for a session.
const LISTED: u32 = 5000;

#[derive(Debug, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    pub added: usize,
    pub removed: usize,
    rows: Vec<Row>,
    /// Lines that are not in `rows`.
    omitted: usize,
}

#[derive(Debug, PartialEq, Eq)]
struct Row {
    sign: char,
    number: usize,
    text: String,
}

impl FileChange {
    /// Keep only the lines that differ.
    pub fn new(file: &ReplacementPreview) -> Self {
        let mut change = Self {
            path: file.path.clone(),
            added: 0,
            removed: 0,
            rows: vec![],
            omitted: 0,
        };
        let before = file.before.as_deref().unwrap_or_default();
        let edits = crate::overlay::changed(before, &file.after);
        for (sign, number, text) in edits {
            match sign {
                '+' => change.added += 1,
                _ => change.removed += 1,
            }
            if change.rows.len() < KEPT {
                change.rows.push(Row { sign, number, text });
            } else {
                change.omitted += 1;
            }
        }
        change
    }

    pub fn title(&self) -> Line<'static> {
        let mut line = Line::from(safe(&self.path).into_owned().bold());
        self.count(&mut line);
        line
    }

    pub fn count(&self, line: &mut Line<'static>) {
        if self.added + self.removed > 0 {
            line.push_span(format!("  +{}", self.added).fg(AQUA));
            line.push_span(format!(" -{}", self.removed).fg(FAILURE));
        }
    }

    /// At most `limit` lines with one row each, or every line with as many
    /// rows as it needs. The number of lines that are left out comes second.
    pub fn rows(&self, width: usize, limit: Option<usize>) -> (Vec<Line<'static>>, usize) {
        let digits = self.rows.iter().map(|row| row.number).max();
        let digits = digits.unwrap_or_default().to_string().len().max(3);
        let room = width.saturating_sub(digits + 3).max(1);
        let shown = limit.unwrap_or(usize::MAX).min(self.rows.len());
        let mut lines = vec![];
        for row in &self.rows[..shown] {
            let parts = match limit {
                Some(_) => vec![crate::text::start(&row.text, room)],
                None => wrap(&row.text, room)
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
            };
            for (i, part) in parts.into_iter().enumerate() {
                let gutter = if i == 0 {
                    format!("{:>digits$} {} ", row.number, row.sign)
                } else {
                    " ".repeat(digits + 3)
                };
                let line = Line::from(vec![gutter.into(), part.into()]);
                lines.push(match row.sign {
                    '+' => line.fg(AQUA),
                    '-' => line.fg(FAILURE),
                    _ => line.fg(MUTED),
                });
            }
        }
        (lines, self.rows.len() - shown + self.omitted)
    }
}

#[derive(Default)]
struct Session {
    files: Vec<FileChange>,
    /// Files whose content or name must not be shown.
    withheld: usize,
    /// Something else changed the files, so earlier changes are left out.
    partial: bool,
}

enum State {
    Loading(Receiver<Result<Session, String>>),
    Ready(Session),
    Failed(String),
}

/// A page with everything that the session changed.
pub(crate) struct Changes {
    state: State,
    /// The first visible row.
    pub top: Cell<usize>,
}

fn load(client: &CloudAccess, project: &std::path::Path, id: &str) -> Result<Session, String> {
    let pages = client.session_pages(project, id).map_err(|e| e.code)?;
    let (pages, partial) = pages.whole_session();
    let mut session = Session {
        partial,
        ..Session::default()
    };
    let mut budget = LISTED;
    for (index, file) in pages.files().map_err(|e| e.code)?.into_iter().enumerate() {
        let Some(file) = file else {
            session.withheld += 1;
            continue;
        };
        let mut rows = vec![];
        while (rows.len() as u32) < file.count && budget > 0 {
            let size = budget.min(512);
            let page = pages
                .diff(index as u32, rows.len() as u32, size)
                .map_err(|e| e.code)?;
            if page.rows.is_empty() {
                break;
            }
            budget = budget.saturating_sub(page.rows.len() as u32);
            rows.extend(page.rows.into_iter().map(|line| Row {
                sign: match line.sign {
                    DiffSign::Added => '+',
                    DiffSign::Removed => '-',
                    DiffSign::Context => ' ',
                },
                number: line.n.unwrap_or_default() as usize,
                text: safe(line.text.trim_end_matches(['\r', '\n'])).into_owned(),
            }));
        }
        session.files.push(FileChange {
            path: file.data.dir + &file.data.name,
            added: file.data.add as usize,
            removed: file.data.del as usize,
            omitted: file.count as usize - rows.len(),
            rows,
        });
    }
    Ok(session)
}

impl Changes {
    /// Read the changes without blocking the interface.
    pub fn open(client: &CloudAccess, project: PathBuf, id: Option<String>) -> Self {
        let (tx, rx) = mpsc::channel();
        let client = client.clone();
        thread::spawn(move || {
            let result = match id {
                Some(id) => load(&client, &project, &id),
                None => Ok(Session::default()),
            };
            let _ = tx.send(result);
        });
        Self {
            state: State::Loading(rx),
            top: Cell::new(0),
        }
    }

    pub fn loading(&self) -> bool {
        matches!(self.state, State::Loading(_))
    }

    /// Return whether the page has something new to show.
    pub fn poll(&mut self) -> bool {
        let State::Loading(rx) = &self.state else {
            return false;
        };
        self.state = match rx.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => State::Failed("diff_unavailable".into()),
            Ok(Ok(session)) => State::Ready(session),
            Ok(Err(code)) => State::Failed(code),
        };
        true
    }

    pub fn scroll(&self, rows: isize) {
        self.top.set(self.top.get().saturating_add_signed(rows));
    }

    fn rows(&self, width: usize, l: Language) -> Vec<Line<'static>> {
        let session = match &self.state {
            State::Loading(_) => {
                return vec![Line::from(l.text("Loading…", "正在读取…")).fg(MUTED)];
            }
            State::Failed(code) => {
                return vec![
                    Line::from(l.text("The changes are not available.", "无法读取改动。")),
                    Line::from(safe(code).into_owned()).fg(MUTED),
                ];
            }
            State::Ready(session) => session,
        };
        let mut lines = vec![];
        for file in &session.files {
            let mut title = Line::from(clipped(&safe(&file.path), width.saturating_sub(16)).bold());
            file.count(&mut title);
            lines.push(title);
            let (rows, omitted) = file.rows(width, None);
            lines.extend(rows);
            if omitted > 0 {
                lines.push(Line::from(more(omitted, l)).fg(MUTED));
            }
            lines.push(Line::default());
        }
        if session.withheld > 0 {
            let n = session.withheld;
            lines.push(
                Line::from(match l {
                    Language::English => format!("{n} more changed, but cannot be shown safely."),
                    Language::Chinese => format!("另有 {n} 个文件有改动，但不能安全显示。"),
                })
                .fg(AMBER),
            );
        }
        if session.partial {
            let note = l.text(
                "Something else changed files during this session. Earlier changes are not listed.",
                "会话期间有其他程序改过文件，更早的改动没有列出。",
            );
            for part in wrap(note, width.max(1)) {
                lines.push(Line::from(part.to_owned()).fg(AMBER));
            }
        } else if lines.is_empty() {
            lines.push(Line::from(l.text(
                "This session has not changed any files.",
                "本次会话没有改动文件。",
            )));
        }
        lines
    }

    pub fn draw(&self, buf: &mut Buffer, area: Rect, view: &View<'_>) {
        let l = view.display.language;
        let width = usize::from(area.width);
        let row = |y, h| Rect::new(area.x, y, area.width, h);
        let rows = self.rows(width, l);
        let framed = area.height >= 6;
        let mut body = area;
        if framed {
            let mut title = Line::from(l.text("Changes in this session", "本次会话的改动").bold());
            if let State::Ready(session) = &self.state
                && !session.files.is_empty()
            {
                let n = session.files.len();
                let sum = |f: fn(&FileChange) -> usize| session.files.iter().map(f).sum::<usize>();
                title.push_span(match (n, l) {
                    (1, Language::English) => "  1 file".to_owned(),
                    (_, Language::English) => format!("  {n} files"),
                    (_, Language::Chinese) => format!("  {n} 个文件"),
                });
                title.push_span(format!("  +{}", sum(|f| f.added)).fg(AQUA));
                title.push_span(format!(" -{}", sum(|f| f.removed)).fg(FAILURE));
            }
            put(buf, title, row(area.y, 1));
            let rule = || Line::from("─".repeat(width)).fg(RULE);
            put(buf, rule(), row(area.y + 1, 1));
            put(buf, rule(), row(area.bottom() - 2, 1));
            body = row(area.y + 2, area.height - 4);
        }
        let height = usize::from(body.height);
        let top = self.top.get().min(rows.len().saturating_sub(height));
        self.top.set(top);
        if framed {
            let mut keys = Line::from(
                l.text(
                    "↑↓ PgUp/PgDn Scroll   Esc Close",
                    "↑↓ PgUp/PgDn 滚动   Esc 关闭",
                )
                .fg(MUTED),
            );
            if rows.len() > height {
                let place = format!("{}–{}/{}", top + 1, top + height, rows.len());
                let gap = width.saturating_sub(keys.width() + place.width());
                if gap > 1 {
                    keys.push_span(" ".repeat(gap));
                    keys.push_span(place.fg(MUTED));
                }
            }
            put(buf, keys, row(area.bottom() - 1, 1));
        }
        let shown: Vec<_> = rows.into_iter().skip(top).take(height).collect();
        put(buf, Paragraph::new(shown), body);
    }
}

pub(crate) fn more(lines: usize, l: Language) -> String {
    match l {
        Language::English => format!("… {lines} more changed lines"),
        Language::Chinese => format!("… 另有 {lines} 行改动"),
    }
}

#[cfg(test)]
impl Changes {
    pub(crate) fn sample(files: Vec<FileChange>, withheld: usize) -> Self {
        Self {
            state: State::Ready(Session {
                files,
                withheld,
                partial: true,
            }),
            top: Cell::new(0),
        }
    }
}
