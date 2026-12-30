//! Bound automatic memory guidance independently from explicit tool reads.
use super::{
    CITE, Entry, HEADING, ModelProvider, NewInput, RULES, Result, Value, json, references,
    unavailable,
};
use ievolve_core::{Item, ModelRequest};

#[derive(Clone, Copy)]
pub(super) struct Budget {
    bodies: usize,
    topics: usize,
    entries: usize,
    titles: usize,
}

impl Budget {
    pub(super) fn for_request(request: &ModelRequest) -> Result<Self> {
        // Use the same conservative one-byte-per-token ceiling as the
        // compactor, after reserving output tokens. Allocate at most one
        // sixth for entries and a quarter of that for their directory.
        let window = crate::context::threshold(request)?;
        let bodies = usize::try_from((window / 6).min(8192)).map_err(|_| unavailable())?;
        Ok(Self {
            bodies,
            topics: bodies / 4,
            entries: if window <= 8192 { 4 } else { 20 },
            titles: if window <= 8192 { 8 } else { 60 },
        })
    }

    pub(super) fn select(&self, entries: &mut Vec<Entry>, topics: &mut Vec<(i64, String)>) {
        // Include separators, JSON escaping and both array delimiters. A
        // large entry must not prevent a later, smaller reference from fitting.
        retain(entries, self.entries, self.bodies, |entry| {
            super::super::reference(entry).to_string().len()
        });
        retain(topics, self.titles, self.topics, |(_, topic)| {
            json!(topic).to_string().len()
        });
    }
}

fn retain<T>(values: &mut Vec<T>, count: usize, bytes: usize, size: impl Fn(&T) -> usize) {
    let mut used = 2;
    let mut kept = 0;
    values.retain(|value| {
        if kept == count {
            return false;
        }
        let additional = size(value) + usize::from(kept > 0);
        if used + additional > bytes {
            return false;
        }
        used += additional;
        kept += 1;
        true
    });
}

/// The remaining segment space also covers the enclosing developer message.
/// Drop directory entries first and preserve complete correction notices.
pub(super) fn guidance(
    provider: &dyn ModelProvider,
    room: usize,
    entries: &mut Vec<Entry>,
    topics: &mut Vec<(i64, String)>,
    replaced: &[Value],
) -> Result<Option<Item>> {
    while !entries.is_empty() || !topics.is_empty() || !replaced.is_empty() {
        let titles = topics.iter().map(|(_, topic)| topic).collect::<Vec<_>>();
        let mut data = json!({"topics":titles,"entries":references(entries)});
        let mut change = "";
        if !replaced.is_empty() {
            data["replaced"] = replaced.into();
            change = "Some entries changed or need checking since they were loaded. Stop applying each `id` in `replaced`, even where earlier messages quote it, and apply the entry in `by` if there is one. ";
        }
        let guidance = format!(
            "{HEADING}{change}Apply relevant requirements within their scope.{} {CITE} {RULES} {data}",
            super::super::reading_rules(entries)
        );
        let item = provider
            .encode(NewInput::Guidance(guidance))
            .map_err(|_| unavailable())?;
        if item.raw.get().len() < room {
            return Ok(Some(item));
        }
        if topics.pop().is_none() && entries.pop().is_none() {
            // Never keep quoting a revoked rule without its correction.
            return Err(ievolve_core::RunError {
                code: "context_limit".into(),
            });
        }
    }
    Ok(None)
}
