//! Messages that the user sent before, to send or change them again.
use super::Editor;
use ievolve_runtime::{CloudAccess, Submission};
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

const LISTED: usize = 50;

/// The draft that a recalled message replaced.
struct Kept {
    text: String,
    cursor: usize,
    pasted: bool,
}

impl Kept {
    fn from(input: &Editor) -> Self {
        Self {
            text: input.text.clone(),
            cursor: input.cursor,
            pasted: input.pasted,
        }
    }

    fn restore(self, input: &mut Editor) {
        input.set(self.text, self.pasted);
        input.cursor = self.cursor;
    }
}

struct Search {
    kept: Kept,
    selected: usize,
}

#[derive(Default)]
pub(crate) struct Recall {
    /// With the oldest first.
    entries: Vec<Submission>,
    loading: Option<Receiver<Vec<Submission>>>,
    at: Option<usize>,
    kept: Option<Kept>,
    search: Option<Search>,
}

impl Recall {
    /// Read the sessions of the project beside the interface.
    pub fn load(&mut self, client: CloudAccess, project: PathBuf) {
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(client.earlier_messages(&project).unwrap_or_default());
        });
        self.loading = Some(rx);
    }

    /// Return whether a visible list can have new entries.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.loading else {
            return false;
        };
        let mut found = match rx.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => vec![],
            Ok(found) => found,
        };
        self.loading = None;
        for entry in &mut found {
            entry.text = super::layout::clean(&entry.text);
        }
        found.retain(|entry| !entry.text.trim().is_empty() && entry.text != crate::app::START_PLAN);
        found.dedup_by(|a, b| a.text == b.text);
        self.at = self.at.map(|at| at + found.len());
        self.entries.splice(0..0, found);
        self.search.is_some()
    }

    #[cfg(test)]
    pub fn loaded(entries: Vec<Submission>) -> Self {
        let (tx, rx) = mpsc::channel();
        let _ = tx.send(entries);
        Self {
            loading: Some(rx),
            ..Self::default()
        }
    }

    pub fn loading(&self) -> bool {
        self.loading.is_some()
    }

    pub fn add(&mut self, text: String, pasted: bool) {
        if self.entries.last().is_none_or(|last| last.text != text) {
            self.entries.push(Submission { text, pasted });
        }
        self.at = None;
        self.kept = None;
    }

    /// The entry in the draft, unless the user has changed it.
    fn current(&self, input: &Editor) -> Option<usize> {
        self.at
            .filter(|at| self.entries.get(*at).is_some_and(|e| e.text == input.text))
    }

    fn show(&mut self, at: usize, input: &mut Editor) {
        if let Some(entry) = self.entries.get(at) {
            input.set(entry.text.clone(), entry.pasted);
            self.at = Some(at);
        }
    }

    pub fn previous(&mut self, input: &mut Editor) {
        let current = self.current(input);
        let Some(older) = current.unwrap_or(self.entries.len()).checked_sub(1) else {
            return;
        };
        if current.is_none() {
            self.kept = Some(Kept::from(input));
        }
        self.show(older, input);
    }

    pub fn next(&mut self, input: &mut Editor) {
        let Some(at) = self.current(input) else {
            return;
        };
        if at + 1 < self.entries.len() {
            self.show(at + 1, input);
        } else {
            self.at = None;
            if let Some(kept) = self.kept.take() {
                kept.restore(input);
            }
        }
    }

    /// Entries that contain every word, with the newest first.
    pub fn matching(&self, query: &str) -> Vec<&Submission> {
        let words: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
        let mut found: Vec<&Submission> = vec![];
        for entry in self.entries.iter().rev() {
            let text = entry.text.to_lowercase();
            if words.iter().all(|word| text.contains(word))
                && found.iter().all(|seen| seen.text != entry.text)
            {
                found.push(entry);
                if found.len() == LISTED {
                    break;
                }
            }
        }
        found
    }

    /// The selected result while the draft holds a search.
    pub fn searching(&self) -> Option<usize> {
        self.search.as_ref().map(|search| search.selected)
    }

    pub fn select(&mut self, selected: usize) {
        if let Some(search) = &mut self.search {
            search.selected = selected;
        }
    }

    pub fn start_search(&mut self, input: &mut Editor) {
        self.search = Some(Search {
            kept: Kept::from(input),
            selected: 0,
        });
        input.set(String::new(), false);
    }

    /// Give the draft back.
    pub fn cancel_search(&mut self, input: &mut Editor) {
        if let Some(search) = self.search.take() {
            search.kept.restore(input);
        }
    }

    /// Put the selected result in the draft. Nothing is sent.
    pub fn accept(&mut self, input: &mut Editor) {
        let found = self.matching(&input.text);
        let selected = self.searching().and_then(|i| found.get(i));
        let Some(entry) = selected.map(|entry| (*entry).clone()) else {
            return;
        };
        if let Some(search) = self.search.take() {
            self.kept = Some(search.kept);
        }
        self.at = self.entries.iter().rposition(|e| e.text == entry.text);
        input.set(entry.text, entry.pasted);
    }
}
