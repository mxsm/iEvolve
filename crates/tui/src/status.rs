//! What is running, for which project and with which permissions.
use crate::{
    Status, Theme,
    history::Entry,
    motion::AMBER,
    text::{AQUA, MUTED, clipped, safe, wrap},
    view::View,
};
use ratatui::{
    style::{Color, Stylize},
    text::Line,
};
use std::borrow::Cow;
use unicode_width::UnicodeWidthStr;

pub(crate) fn project_name(path: &str) -> String {
    let name = path
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(path);
    safe(name).into_owned()
}

pub(crate) fn atom(nucleus: Color) -> Vec<Line<'static>> {
    const PIXELS: [&[u8; 16]; 14] = [
        b"    ##    ##    ",
        b"   #  #  #  #   ",
        b"   #   ##   #   ",
        b"   #  ####  #   ",
        b"  ####    ####  ",
        b" #  #      #  # ",
        b"#   #  **  #   #",
        b"#   #  **  #   #",
        b" #  #      #  # ",
        b"  ####    ####  ",
        b"   #  ####  #   ",
        b"   #   ##   #   ",
        b"   #  #  #  #   ",
        b"    ##    ##    ",
    ];
    PIXELS
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            let mut line = Line::default();
            for (&a, &b) in pair[0].iter().zip(pair[1]) {
                let span = match (a, b) {
                    (b'*', _) => "█".fg(nucleus),
                    (b'#', b'#') => "█".fg(AQUA),
                    (b'#', _) => "▀".fg(AQUA),
                    (_, b'#') => "▄".fg(AQUA),
                    _ => " ".into(),
                };
                line.push_span(span);
            }
            line
        })
        .collect()
}

pub(crate) fn welcome(view: &View<'_>, width: usize) -> Vec<Line<'static>> {
    let l = view.display.language;
    let mut rows = atom(view.motion.nucleus);
    rows[0].push_span("   iEvolve".fg(AQUA).bold());
    rows[0].push_span(concat!("  v", env!("CARGO_PKG_VERSION")).fg(MUTED));
    let permission = match view.mode {
        "ask" => l.text("ask · confirm each action", "ask · 逐次确认"),
        "auto" => l.text("auto · automatic", "auto · 自动"),
        "plan" => l.text("plan · propose first", "plan · 先出计划"),
        _ => l.text("read-only · no edits", "read-only · 只读"),
    };
    for (i, key, value) in [
        (2, l.text("Project", "项目"), safe(view.project)),
        (4, l.text("Model", "模型"), safe(view.model)),
        (6, l.text("Mode", "权限"), Cow::Borrowed(permission)),
    ] {
        rows[i].push_span(format!("   {key}{}", " ".repeat(9 - key.width())).fg(MUTED));
        rows[i].push_span(clipped(&value, width.saturating_sub(28)));
    }
    let name = project_name(view.project);
    let title = if view.mode == "read-only" {
        format!("{}{}", l.text("Ask about ", "询问项目 "), name)
    } else if l == crate::Language::Chinese {
        format!("今天想在 {name} 里做什么？")
    } else {
        format!("What would you like to do in {name}?")
    };
    let tip = if name == "js-cart" && view.mode != "read-only" {
        l.text(
            "Try  Make totalCents() return 0 without arguments",
            "试试  让 totalCents() 在没有参数时返回 0",
        )
    } else {
        l.text(
            "Try  Explain how this project works",
            "试试  介绍一下这个项目的工作原理",
        )
    };
    rows.extend([
        Line::default(),
        Line::from(title).bold(),
        Line::from(tip).fg(MUTED),
    ]);
    rows
}

/// What a conversation starts with. It never changes, so it has no status.
pub(crate) fn title(view: &View<'_>, width: usize) -> Vec<Line<'static>> {
    let version = concat!("  v", env!("CARGO_PKG_VERSION"));
    let mut rows = vec![
        Line::from(vec!["✣  iEvolve".fg(AQUA).bold(), version.fg(MUTED)]),
        Line::from(clipped(&safe(view.model), width)).fg(MUTED),
        Line::from(clipped(&safe(view.project), width)).fg(MUTED),
    ];
    if let Some(id) = view.session {
        let label = view.display.language.text("session", "会话");
        rows.push(Line::from(format!("{label}  {}", safe(id))).fg(MUTED));
    }
    rows
}

pub(crate) fn header(view: &View<'_>, width: usize) -> Vec<Line<'static>> {
    let l = view.display.language;
    let watch = view.status == Status::Watch;
    let role = if watch {
        l.text("watch", "旁观")
    } else {
        l.text("controller", "控制端")
    };
    let mode = if watch || view.status.reviewing() {
        "read-only"
    } else {
        view.mode
    };
    let state = if watch {
        String::new()
    } else {
        format!(" · {}", view.status.label(l))
    };
    let full = format!("{role}{state} · {mode}");
    let right = if full.width() + 13 <= width {
        full
    } else {
        format!("{role} {mode}")
    };
    // U+2723 has a text presentation. U+2733 can become a two-cell emoji in Windows Terminal.
    let brand = if view.display.theme == Theme::Mono || width < 40 {
        "iEvolve"
    } else {
        "✣  iEvolve"
    };
    let mut first = Line::from(brand.fg(AQUA).bold());
    let full_path = safe(view.project);
    let name = if full_path.width() + safe(view.model).width() + first.width() + right.width() + 10
        <= width
    {
        full_path.into_owned()
    } else {
        project_name(view.project)
    };
    if first.width() + right.width() + name.width() + 5 <= width {
        first.push_span(format!("  {name}").fg(MUTED));
    }
    let model = safe(view.model);
    let inline = first.width() + right.width() + model.width() + 5 <= width;
    if inline {
        let gap = width.saturating_sub(first.width() + right.width() + model.width() + 3);
        first.push_span(format!("{}{model}", " ".repeat(gap)).fg(MUTED));
    }
    first.push_span(" ".repeat(width.saturating_sub(first.width() + right.width()).max(1)));
    first.push_span(right.fg(if watch || view.status.prompt(l).is_some() {
        AMBER
    } else {
        AQUA
    }));
    let mut rows = vec![first];
    if !inline {
        rows.push(Line::from(clipped(&model, width)).fg(MUTED));
    }
    if let Some(id) = view.session {
        let id = safe(id);
        let key = l.text("session  ", "会话  ");
        let label = if width >= id.width() + key.width() {
            key
        } else {
            ""
        };
        let value = format!("{label}{id}");
        rows.extend(
            wrap(&value, width)
                .into_iter()
                .map(|s| Line::from(s.to_owned()).fg(MUTED)),
        );
    } else {
        rows.push(Line::from(clipped(&safe(view.project), width)).fg(MUTED));
    }
    for (index, job) in view.jobs.iter().enumerate() {
        let key = if index == 0 {
            format!("{} {}  ", l.text("jobs", "任务"), view.jobs.len())
        } else {
            "        ".into()
        };
        rows.push(Line::from(vec![
            key.fg(AQUA).bold(),
            safe(job).into_owned().into(),
        ]));
    }
    rows
}

pub(crate) fn activity(view: &View<'_>) -> Line<'static> {
    use ievolve_runtime::Phase;
    let l = view.display.language;
    let label = if view.status == Status::Stopping {
        l.text("Stopping", "正在停止").to_string()
    } else if !view.motion.hide_tool
        && let Some(tool) = view.lines.iter().rev().find_map(|e| match e {
            Entry::Tool(t) if t.active_since().is_some() => Some(t),
            _ => None,
        })
    {
        format!("{} {}", l.text("Running", "正在执行"), safe(&tool.name))
    } else if view.streaming {
        l.text("Responding", "正在回复").into()
    } else {
        match view.phase {
            Phase::Working => l.text("Working", "处理中"),
            Phase::WaitingForModel => l.text("Waiting for model", "等待模型响应"),
            Phase::Repairing => l.text("Repairing", "正在修复"),
            Phase::Verifying => l.text("Verifying", "正在验证"),
        }
        .into()
    };
    let mark = view.motion.spinner.unwrap_or("●");
    let elapsed = view
        .motion
        .elapsed
        .map(|s| {
            let total = l.text("total", "总计");
            match view.motion.stage_seconds {
                Some(active) => format!(
                    "  ·  {} {active}s  ·  {total} {s}s",
                    l.text("stage", "阶段")
                ),
                None => format!("  ·  {total} {s}s"),
            }
        })
        .unwrap_or_default();
    Line::from(vec![
        format!("{mark} ").fg(AMBER),
        label.bold(),
        elapsed.fg(MUTED),
    ])
}
