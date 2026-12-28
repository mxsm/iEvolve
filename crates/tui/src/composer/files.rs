//! Completes paths of project files after an `@`.
use super::Editor;
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

const LISTED: usize = 50;

#[derive(Default)]
pub(crate) struct Files {
    known: Vec<String>,
    loading: Option<Receiver<Vec<String>>>,
}

impl Files {
    /// Read the project beside the interface. Until then, the previous list
    /// stays.
    pub fn load(&mut self, project: PathBuf) {
        if self.loading.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(ievolve_runtime::project_files(&project));
        });
        self.loading = Some(rx);
    }

    pub fn loading(&self) -> bool {
        self.loading.is_some()
    }

    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.loading else {
            return false;
        };
        match rx.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {}
            Ok(files) => self.known = files,
        }
        self.loading = None;
        true
    }

    /// Prefer matches in the name of a file, then shorter paths.
    pub fn matching(&self, query: &str) -> Vec<&str> {
        let query = query.replace('\\', "/").to_lowercase();
        let mut found: Vec<_> = self
            .known
            .iter()
            .filter_map(|path| {
                let rank = rank(&path.to_lowercase(), &query)?;
                let depth = path.matches('/').count();
                let size = if query.is_empty() { depth } else { path.len() };
                Some((rank, size, path.as_str()))
            })
            .collect();
        found.sort_unstable();
        found.truncate(LISTED);
        found.into_iter().map(|(_, _, path)| path).collect()
    }

    #[cfg(test)]
    pub fn sample(known: &[&str]) -> Self {
        Self {
            known: known.iter().map(|path| (*path).to_owned()).collect(),
            loading: None,
        }
    }
}

fn rank(path: &str, query: &str) -> Option<u8> {
    let name = path.rsplit('/').next().unwrap_or(path);
    if name.starts_with(query) {
        return Some(0);
    }
    if name.contains(query) {
        return Some(1);
    }
    if path.contains(query) {
        return Some(2);
    }
    // The letters appear in order, as in "srcmain" for "src/app/main.rs".
    let mut letters = path.chars();
    query
        .chars()
        .all(|wanted| letters.any(|c| c == wanted))
        .then_some(3)
}

impl Editor {
    /// The start of the reference at the cursor and the text after its `@`.
    /// Addresses such as `me@example.com` are not references.
    pub fn reference(&self) -> Option<(usize, &str)> {
        let before = &self.text[..self.cursor];
        let at = before.rfind('@')?;
        let query = &before[at + 1..];
        let attached = before[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+'));
        (!attached && !query.contains(char::is_whitespace)).then_some((at, query))
    }

    /// Complete the reference. `@` can also attach an image, and only finds a
    /// path without spaces.
    pub fn complete_file(&mut self, path: &str) {
        self.files = None;
        let Some((at, _)) = self.reference() else {
            return;
        };
        let separate = |c: Option<char>| c.is_none_or(char::is_whitespace);
        let mut text = if path.contains(char::is_whitespace) {
            format!("\"{path}\"")
        } else {
            format!("@{path}")
        };
        if !separate(self.text[..at].chars().next_back()) {
            text.insert(0, ' ');
        }
        let after = self.text[self.cursor..].chars().next();
        if after.is_none() || !separate(after) {
            text.push(' ');
        }
        self.text.replace_range(at..self.cursor, &text);
        self.cursor = at + text.len();
    }
}
