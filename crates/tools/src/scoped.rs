//! Literal search over a stable traversal. Cursors carry a match position,
//! never a path to open or a new permission.
use super::{MAX_OUTPUT, invalid, scan};
use ievolve_core::RunError;
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;

const BODY: usize = MAX_OUTPUT - 256;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Query {
    query: String,
    pub directory: Option<String>,
    extension: Option<String>,
    context: usize,
    cursor: Option<String>,
    #[serde(skip)]
    skip: usize,
}

impl Query {
    pub fn parse(raw: &str) -> Result<Self, RunError> {
        let mut query: Query = serde_json::from_str(raw).map_err(|_| invalid())?;
        query.directory = query.directory.map(scan::relative).transpose()?;
        if query.query.is_empty()
            || query.query.len() > 512
            || query.query.contains(['\n', '\r', '\0'])
            || query.context > 3
            || query.extension.as_ref().is_some_and(|ext| {
                !(1..=32).contains(&ext.len())
                    || !ext
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            })
        {
            return Err(invalid());
        }
        if let Some(cursor) = &query.cursor {
            let (offset, _) = cursor.split_once('-').ok_or_else(invalid)?;
            query.skip = offset.parse().map_err(|_| invalid())?;
            if query.skip == 0 || cursor != &query.cursor_at(query.skip) {
                return Err(invalid());
            }
        }
        Ok(query)
    }

    fn cursor_at(&self, offset: usize) -> String {
        let key = json!([
            self.query,
            self.directory,
            self.extension,
            self.context,
            offset
        ]);
        format!("{offset}-{}", hex::encode(Sha256::digest(key.to_string())))
    }

    pub fn accepts(&self, path: &str) -> bool {
        self.extension.as_ref().is_none_or(|ext| {
            std::path::Path::new(path)
                .extension()
                .is_some_and(|s| s == ext.as_str())
        })
    }
}

pub(super) struct Page<'a> {
    pub query: &'a Query,
    consumed: usize,
    body: String,
    pub more: bool,
    pub incomplete: Option<&'static str>,
}

impl<'a> Page<'a> {
    pub fn new(query: &'a Query) -> Self {
        Self {
            query,
            consumed: 0,
            body: String::new(),
            more: false,
            incomplete: None,
        }
    }

    pub fn collect(&mut self, path: &str, text: &str) {
        let context = self.query.context;
        let mut preceding = VecDeque::with_capacity(context);
        let mut lines = text.lines().enumerate();
        while let Some((index, line)) = lines.next() {
            if line.contains(&self.query.query) {
                if self.consumed >= self.query.skip {
                    let mut block = String::new();
                    for (i, before) in &preceding {
                        block.push_str(&format!("{path}:{}- {before}\n", i + 1));
                    }
                    block.push_str(&format!("{path}:{}: {line}\n", index + 1));
                    for (i, after) in lines.clone().take(context) {
                        block.push_str(&format!("{path}:{}- {after}\n", i + 1));
                    }
                    if block.len() > BODY {
                        block = format!("{path}:{}: {line}\n[context omitted]\n", index + 1);
                        if block.len() > BODY {
                            block = format!("{path}:{}: [matching line too long]\n", index + 1);
                        }
                    }
                    if self.body.len() + block.len() > BODY {
                        self.more = true;
                        return;
                    }
                    self.body.push_str(&block);
                }
                self.consumed += 1;
            }
            if context > 0 {
                if preceding.len() == context {
                    preceding.pop_front();
                }
                preceding.push_back((index, line));
            }
        }
    }

    pub fn finish(self) -> Result<String, &'static str> {
        let hits = self.consumed.saturating_sub(self.query.skip);
        if self.query.skip > 0 && hits == 0 && self.incomplete.is_none() {
            return Err("Cursor no longer matches the tree. Start a new search.");
        }
        let status = if self.more {
            "page_limit"
        } else if self.incomplete.is_some() {
            "incomplete"
        } else if hits == 0 {
            "no_matches"
        } else {
            "complete"
        };
        let next = self.more.then(|| self.query.cursor_at(self.consumed));
        let header = json!({"status":status, "matches":hits, "next_cursor":next, "scan_limit":self.incomplete});
        Ok(format!("{header}\n{}", self.body))
    }
}
