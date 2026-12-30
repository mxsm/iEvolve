//! Keep the file version used by exact edits separate from what the model saw.
use super::{BTreeMap, Change, Digest, Sha256};
use ievolve_core::{Item, ItemKind, ModelError};
use ievolve_tools::Observation;
use std::ops::Range;

type Hash = [u8; 32];

pub(super) struct Version {
    digest: Hash,
    delivered: Vec<Range<usize>>,
    pending: BTreeMap<String, (Hash, Range<usize>)>,
}

impl Version {
    fn include(&mut self, mut range: Range<usize>) {
        // Keep sorted disjoint intervals. A gap of even one newline matters.
        let first = self.delivered.partition_point(|r| r.end < range.start);
        let end = self.delivered.partition_point(|r| r.start <= range.end);
        for other in &self.delivered[first..end] {
            range.start = range.start.min(other.start);
            range.end = range.end.max(other.end);
        }
        self.delivered.splice(first..end, [range]);
    }
}

#[derive(Default)]
pub(super) struct Reads(pub(super) BTreeMap<String, Option<Version>>);

pub(super) fn comparison_key(path: &str) -> String {
    if cfg!(windows) {
        path.replace('\\', "/").to_uppercase()
    } else {
        path.into()
    }
}

impl Reads {
    pub(super) fn observe(&mut self, read: Observation<'_>) {
        let digest: Hash = Sha256::digest(read.bytes).into();
        let entry = self.0.entry(comparison_key(read.path)).or_default();
        if entry.as_ref().is_some_and(|v| v.digest != digest) {
            *entry = None;
        }
        let version = entry.get_or_insert_with(|| Version {
            digest,
            delivered: Vec::new(),
            pending: BTreeMap::new(),
        });
        if let Some((output, range)) = read.rendered {
            version
                .pending
                .insert(read.call_id.into(), (Sha256::digest(output).into(), range));
        }
    }

    /// Compare against the final sanitized request. Compaction, masking or a
    /// hook may have removed or changed the result after the file was read.
    pub(super) fn delivered(&mut self, items: &[Item]) -> Result<(), ModelError> {
        let mut pending = BTreeMap::new();
        for (path, entry) in &mut self.0 {
            let Some(version) = entry else { continue };
            for (id, (hash, range)) in std::mem::take(&mut version.pending) {
                pending.insert(id, (path.clone(), hash, range));
            }
        }
        if pending.is_empty() {
            return Ok(());
        }
        for item in items.iter().rev() {
            if let ItemKind::ToolResult { call_id } = item.kind()?
                && let Some((path, hash, range)) = pending.remove(&call_id)
            {
                let result: serde_json::Value =
                    serde_json::from_str(item.raw.get()).map_err(|_| ModelError::InvalidItem)?;
                if let Some(output) = result["output"].as_str()
                    && Hash::from(Sha256::digest(output)) == hash
                    && let Some(Some(version)) = self.0.get_mut(&path)
                {
                    version.include(range);
                }
                if pending.is_empty() {
                    break;
                }
            }
        }
        Ok(())
    }

    pub(super) fn authorize(
        &mut self,
        name: &str,
        bytes: Option<&[u8]>,
        action: &Change,
    ) -> Result<(), &'static str> {
        if !self.matches(name, bytes, true) {
            return Err("File changed or has not been read. Read the file again.");
        }
        if let Some(bytes) = bytes
            && matches!(action, Change::Write { .. })
            && !self
                .0
                .get(&comparison_key(name))
                .and_then(Option::as_ref)
                .is_some_and(|v| v.delivered.first() == Some(&(0..bytes.len())))
        {
            return Err(
                "Whole-file replacement requires a complete read in a previous request. Use an exact, unique edit for a local change.",
            );
        }
        Ok(())
    }

    pub(super) fn matches(&mut self, name: &str, bytes: Option<&[u8]>, needs_read: bool) -> bool {
        let key = comparison_key(name);
        let Some(previous) = self.0.get_mut(&key) else {
            return !needs_read || bytes.is_none();
        };
        let same = previous
            .as_ref()
            .is_some_and(|v| Some(v.digest) == bytes.map(|b| Sha256::digest(b).into()));
        if !same {
            *previous = None;
        }
        same
    }
}

#[test]
fn an_external_deletion_never_turns_a_stale_write_into_a_create() {
    let mut seen = Reads::default();
    seen.observe(Observation {
        path: "file",
        bytes: b"first",
        call_id: "a",
        rendered: None,
    });
    assert!(!seen.matches("file", None, true));
    assert!(!seen.matches("file", None, true));
    assert!(!seen.matches("file", None, false));
    assert!(!seen.matches("file", Some(b"first"), true));
    seen.observe(Observation {
        path: "file",
        bytes: b"first",
        call_id: "a",
        rendered: None,
    });
    assert!(seen.matches("file", Some(b"first"), true));
    assert!(seen.matches("new", None, true));
}

#[test]
fn coverage_is_revision_specific_and_never_bridges_an_unseen_gap()
-> Result<(), Box<dyn std::error::Error>> {
    let mut seen = Reads::default();
    let action = Change::Write {
        path: "x".into(),
        content: "replace".into(),
    };
    let mut send = |bytes: &[u8],
                    range: Range<usize>|
     -> Result<bool, Box<dyn std::error::Error>> {
        let call_id = format!("{}-{}", range.start, range.end);
        seen.observe(Observation {
            path: "x",
            bytes,
            call_id: &call_id,
            rendered: Some(("page", range)),
        });
        let item = Item {
            raw: serde_json::value::to_raw_value(
                &serde_json::json!({"type":"function_call_output","call_id":call_id,"output":"page"}),
            )?,
        };
        seen.delivered(&[item]).map_err(|_| "bad request")?;
        Ok(seen.authorize("x", Some(bytes), &action).is_ok())
    };
    assert!(!send(b"abcdef", 4..6)?);
    assert!(!send(b"abcdef", 0..3)?);
    assert!(!send(b"abcdef", 1..3)?);
    assert!(send(b"abcdef", 2..5)?);
    assert!(!send(b"abcdeg", 0..3)?);
    assert!(send(b"abcdeg", 3..6)?);
    assert!(send(b"", 0..0)?);
    Ok(())
}
