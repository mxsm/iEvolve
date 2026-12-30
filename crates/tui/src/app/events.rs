//! The loop that draws the screen and reads the keyboard.
use super::{
    App,
    choices::{Picker, Prompt},
    editing::Again,
};
#[cfg(feature = "learning")]
use crate::packs;
use crate::{
    Motion, Status,
    app::Page,
    command::Intent,
    external,
    gate::Gate,
    history,
    keyboard::Keyboard,
    keymap::{self, Action},
    motion,
    terminal::Surface,
    view,
};
use crossterm::event::{self, Event};
use std::{
    io,
    time::{Duration, Instant},
};

/// Dragging the edge of a window reports many sizes in a row.
const SETTLE: Duration = Duration::from_millis(60);

impl App {
    pub(crate) fn screen(&mut self, surface: &mut Surface) -> io::Result<()> {
        let mut dirty = true;
        let mut prior = None;
        let mut handoff = motion::Handoff::default();
        let mut last_caption = None;
        let mut displayed_language = self.options.display.language;
        let mut last_jobs = Vec::new();
        let mut keyboard = Keyboard::default();
        let mut size = surface.size()?;
        let mut resized_at: Option<Instant> = None;
        #[cfg(feature = "learning")]
        packs::notices::startup(&mut self.chat, self.watch, || {
            self.client.pack_notices(&self.options.project)
        });
        #[cfg(feature = "learning")]
        let idle = if self.watch {
            None
        } else {
            self.client.idle_worker(&self.options.project).ok()
        };
        loop {
            if let Some(request) = self.request.take() {
                if self.perform(request, surface, &mut keyboard)? {
                    return Ok(());
                }
                size = surface.size()?;
                dirty = true;
            }
            dirty |= self.drain(size.width);
            dirty |= self.sandbox_checked() | self.key_checked();
            if let Some(Page::Changes(changes)) = &mut self.page {
                dirty |= changes.poll();
            }
            let now = Instant::now();
            dirty |= self.recall.poll() | self.files.poll() | self.expire(now);
            let status = self.status();
            #[cfg(feature = "learning")]
            if let Some(worker) = &idle {
                worker.update(&self.options.project, status == Status::Ready);
            }
            let running = status == Status::Running && self.scroll == 0;
            let animate = self.options.display.motion == Motion::Full;
            let tool = if status == Status::Running {
                self.chat.lines.iter().rev().find_map(|row| match row {
                    history::Entry::Tool(t) => t.active_since(),
                    _ => None,
                })
            } else {
                None
            };
            if matches!(status, Status::Ready | Status::Editing | Status::Stopping) {
                handoff = motion::Handoff::default();
            }
            let caption = if matches!(status, Status::Approval | Status::Question) {
                handoff.pause();
                (self.phase, false)
            } else {
                handoff.sample(now, self.phase, tool)
            };
            dirty |= last_caption != Some(caption);
            last_caption = Some(caption);
            let focus = tool
                .or_else(|| self.last_delta.map(motion::reply_focus))
                .or(self.focus);
            // Terminal setup can take longer than the welcome animation.
            if prior.is_none() && self.options.id.is_none() && !self.watch && animate {
                self.clock = motion::Clock::open(now);
            }
            let mut motion = self.clock.frame(now, animate, focus, running);
            motion.hide_tool = !caption.1;
            let stage = (status == Status::Running).then(|| {
                if let Some(id) = tool.filter(|_| caption.1) {
                    motion::Stage::Tool(id)
                } else if self.last_delta.is_some() {
                    motion::Stage::Reply
                } else {
                    motion::Stage::Phase(caption.0)
                }
            });
            let seconds = self.clock.stage_seconds(now, stage);
            if running {
                motion.stage_seconds = seconds;
            }
            let deadline = self.clock.deadline(now, animate, focus, running);
            let jobs = self
                .worker
                .as_ref()
                .map(|w| w.control.jobs())
                .unwrap_or_default();
            // Wait until a window stops changing its size. Then the pane moved once.
            let settled = resized_at.is_none_or(|at| now.duration_since(at) >= SETTLE);
            if settled && (dirty || prior != Some(motion) || last_jobs != jobs) {
                resized_at = None;
                dirty = false;
                prior = Some(motion);
                last_jobs = jobs;
                let mode = self.mode_label();
                let path = self.options.project.to_string_lossy();
                let project = path.strip_prefix(r"\\?\").unwrap_or(&path);
                let model = self
                    .options
                    .selection
                    .as_ref()
                    .map(|s| {
                        let target = if s.local() {
                            "local"
                        } else if s.deepseek() {
                            "DeepSeek"
                        } else {
                            "OpenAI"
                        };
                        format!("{} · {} · {target}", s.model, s.effort)
                    })
                    .unwrap_or_default();
                surface.cover(self.page.is_some())?;
                let inline = surface.inline();
                let (finished, live) = if inline {
                    let width = surface.columns()?;
                    let display = self.options.display;
                    let finished = self.chat.settle(width, display, self.worker.is_some());
                    (finished, self.chat.unsettled(width, display))
                } else {
                    Default::default()
                };
                let masked = match &self.picker {
                    Some(Picker::Key(key)) => Some(key.masked()),
                    _ => None,
                };
                surface.draw(
                    displayed_language,
                    view::View {
                        project,
                        model: &model,
                        session: self.options.id.as_deref(),
                        mode: &mode,
                        status: self.status(),
                        undo: self.chat.undo_message(),
                        decision: self.prompt.as_ref().and_then(Prompt::decision),
                        ready: self.gate().is_none_or(Gate::is_open),
                        phase: caption.0,
                        streaming: self.last_delta.is_some(),
                        list: self.list().as_ref(),
                        hint: self.hint(),
                        columns: Some(&self.input.columns),
                        lines: &self.chat.lines,
                        input: masked.as_ref().unwrap_or(&self.input.text),
                        cursor: masked.as_ref().map_or(self.input.cursor, String::len),
                        jobs: &last_jobs,
                        motion,
                        queued: self.queue.len(),
                        display: self.options.display,
                        images: self
                            .options
                            .selection
                            .as_ref()
                            .and_then(|s| ievolve_runtime::profile(&s.model).ok())
                            .is_some_and(|p| p.images),
                        attached: self.pictures.len(),
                        scroll: self.scroll,
                        audit: self.detailed(),
                        changes: match &self.page {
                            Some(Page::Changes(changes)) => Some(changes),
                            _ => None,
                        },
                        inline,
                    },
                    finished,
                    &live,
                )?;
                displayed_language = self.options.display.language;
                if let Some(gate) = self.gate() {
                    let decision = self.prompt.as_ref().and_then(Prompt::decision);
                    if decision.is_none_or(|d| d.readable.get()) {
                        gate.drawn(Instant::now());
                    } else {
                        gate.close();
                    }
                }
            }
            let delay = if self.worker.is_some()
                || self.sandbox.pending()
                || matches!(self.picker, Some(Picker::Checking(_)))
                || matches!(&self.page, Some(Page::Changes(c)) if c.loading())
                || self.files.loading()
                || (self.recall.loading() && self.recall.searching().is_some())
            {
                Duration::from_millis(25)
            } else {
                Duration::from_secs(30)
            };
            let delay = deadline.map_or(delay, |time| {
                delay.min(time.saturating_duration_since(Instant::now()))
            });
            let delay = if settled { delay } else { delay.min(SETTLE) };
            let delay = if self.again.is_some() {
                delay.min(Duration::from_millis(200))
            } else {
                delay
            };
            let delay = if self.gate().is_some_and(|gate| !gate.is_open()) {
                delay.min(Duration::from_millis(50))
            } else {
                delay
            };
            if !keyboard.poll(delay)? {
                dirty |= self.gate().is_some_and(|gate| gate.rest(Instant::now()));
                continue;
            }
            let event = keyboard.read(self.waiting())?;
            // Windows can report buffer dimensions rather than the viewport.
            let resized = matches!(event, Event::Resize(..));
            let actual = if resized { surface.size()? } else { size };
            if interrupts_intro(&event, actual != size) {
                self.clock.skip_intro();
                dirty = true;
            }
            if resized {
                resized_at = surface.inline().then(Instant::now);
                size = actual;
                dirty = true;
            }
            match event {
                Event::Key(key) if self.language_shortcut(key) => continue,
                Event::Key(key) if self.pause_shortcut(key) => {
                    dirty = true;
                    continue;
                }
                Event::Key(key) if self.discards(key, Instant::now()) => {}
                Event::Key(key) if self.accepts_key(key) => {
                    match self.prompt_key(key) {
                        Ok(false) => {}
                        Ok(true) => {
                            self.again = None;
                            continue;
                        }
                        Err(code) => {
                            self.show_error(&code);
                            continue;
                        }
                    }
                    let covered = matches!(self.page, Some(Page::Changes(_)));
                    if !covered && self.list_key(key) {
                        self.again = None;
                        continue;
                    }
                    match self.restored_queue_key(key) {
                        Ok(true) => continue,
                        Err(code) => {
                            self.show_error(&code);
                            continue;
                        }
                        Ok(false) => {}
                    }
                    if keymap::action(key) == Some(Action::Details)
                        && key.kind == event::KeyEventKind::Press
                        && self.prompt.is_none()
                        && !self.reviewing()
                        && (self.page.is_some() || !self.chat.lines.is_empty())
                    {
                        self.page = match self.page {
                            None => Some(Page::Transcript),
                            Some(_) => None,
                        };
                        self.scroll = 0;
                        dirty = true;
                        continue;
                    }
                    if self.prompt.is_none() && self.page_key(key) {
                        dirty = true;
                        continue;
                    }
                    // A review accepts only scrolling, quit and cancellation.
                    let read_only = self.watch
                        || (self.reviewing() && keymap::action(key) != Some(Action::Escape));
                    let sends = matches!(keymap::action(key), Some(Action::Enter | Action::Tab));
                    let draft = sends.then(|| (self.input.text.clone(), self.input.pasted));
                    let intent = self.input.key_with_skills(
                        key,
                        self.worker.is_some(),
                        read_only,
                        !self.pictures.is_empty(),
                        |name| self.client.is_skill(&self.options.project, name),
                    );
                    if let Some((text, pasted)) = draft
                        && self.input.text.is_empty()
                        && !text.trim().is_empty()
                    {
                        self.remember(text, pasted);
                    }
                    // A new reference reads the files again.
                    if self.input.files.is_some()
                        && self.input.reference().is_some_and(|(_, q)| q.is_empty())
                    {
                        self.files.load(self.options.project.clone());
                    }
                    let waiting =
                        matches!(intent, Intent::Interrupt | Intent::Leave | Intent::GoBack);
                    if !waiting && key.kind != event::KeyEventKind::Release {
                        self.again = None;
                    }
                    let now = Instant::now();
                    let intent = match intent {
                        Intent::Interrupt if self.interrupt(now) => return Ok(()),
                        Intent::Leave if self.repeated(Again::Leave, now) => return Ok(()),
                        Intent::Interrupt | Intent::Leave => Intent::None,
                        Intent::OpenEditor => {
                            match surface.suspend(|| external::edit(&self.input.text))? {
                                Ok(text) => self.input.set(text, self.input.pasted),
                                Err(code) => self.show_error(&code),
                            }
                            size = surface.size()?;
                            continue;
                        }
                        // The terminal scrolls its own history.
                        Intent::Scroll(_) if surface.inline() => Intent::None,
                        Intent::Scroll(delta) if size.height < 18 => Intent::Scroll(delta.signum()),
                        other => other,
                    };
                    if let Err(code) = self.handle(intent) {
                        self.show_error(&code);
                    }
                }
                // Pasted text can never submit, approve or dismiss a prompt.
                Event::Paste(s)
                    if self.prompt.is_none()
                        && !self.watch
                        && !self.reviewing()
                        && !matches!(self.page, Some(Page::Changes(_))) =>
                {
                    self.again = None;
                    self.paste(&s);
                }
                // The rest of a paste can arrive later. Wait for it.
                Event::Paste(text) => {
                    self.paste_words(&text);
                    if let Some(gate) = self.gate() {
                        gate.close();
                        dirty = true;
                    }
                }
                _ => {}
            }
        }
    }

    /// Handle a key that belongs to an open page. The list of changes takes
    /// every key. The transcript only takes Esc.
    pub(super) fn page_key(&mut self, key: event::KeyEvent) -> bool {
        let action = keymap::action(key);
        if key.kind == event::KeyEventKind::Release {
            return false;
        }
        let close = match &self.page {
            None => return false,
            Some(Page::Transcript) if action != Some(Action::Escape) => return false,
            Some(Page::Transcript) => true,
            Some(Page::Changes(changes)) => {
                match action {
                    Some(Action::Up) => changes.scroll(-1),
                    Some(Action::Down) => changes.scroll(1),
                    Some(Action::PageUp) => changes.scroll(-10),
                    Some(Action::PageDown) => changes.scroll(10),
                    Some(Action::Home) => changes.top.set(0),
                    Some(Action::End) => changes.top.set(usize::MAX),
                    _ => {}
                }
                matches!(
                    action,
                    Some(Action::Escape | Action::Interrupt | Action::Leave | Action::Type('q'))
                )
            }
        };
        if close {
            self.page = None;
            self.scroll = 0;
        }
        true
    }
}

pub(super) fn interrupts_intro(event: &Event, changed_size: bool) -> bool {
    match event {
        Event::Key(key) => key.kind != event::KeyEventKind::Release,
        Event::Paste(_) => true,
        Event::Resize(..) => changed_size,
        _ => false,
    }
}
