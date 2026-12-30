//! Keep the file version used by exact edits separate from what the model saw.
use super::{BTreeMap, Change, Digest, Sha256};
use ievolve_core::{Item, ItemKind, ModelError};
use ievolve_tools::Observation;

type Hash = [u8; 32];

pub(super) struct Version {
    digest: Hash,
    complete: bool,
    pending: BTreeMap<String, Hash>,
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
            complete: false,
            pending: BTreeMap::new(),
        });
        if let Some(output) = read.complete_output {
            version
                .pending
                .insert(read.call_id.into(), Sha256::digest(output).into());
        }
    }

    /// Compare against the final sanitized request. Compaction, masking or a
    /// hook may have removed or changed the result after the file was read.
    pub(super) fn delivered(&mut self, items: &[Item]) -> Result<(), ModelError> {
        let mut pending = BTreeMap::new();
        for (path, entry) in &mut self.0 {
            let Some(version) = entry else { continue };
            for (id, hash) in std::mem::take(&mut version.pending) {
                pending.insert(id, (path.clone(), hash));
            }
        }
        if pending.is_empty() {
            return Ok(());
        }
        for item in items.iter().rev() {
            if let ItemKind::ToolResult { call_id } = item.kind()?
                && let Some((path, hash)) = pending.remove(&call_id)
            {
                let result: serde_json::Value =
                    serde_json::from_str(item.raw.get()).map_err(|_| ModelError::InvalidItem)?;
                if let Some(output) = result["output"].as_str()
                    && Hash::from(Sha256::digest(output)) == hash
                    && let Some(Some(version)) = self.0.get_mut(&path)
                {
                    version.complete = true;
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
        if bytes.is_some()
            && matches!(action, Change::Write { .. })
            && !self
                .0
                .get(&comparison_key(name))
                .and_then(Option::as_ref)
                .is_some_and(|v| v.complete)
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
        complete_output: None,
    });
    assert!(!seen.matches("file", None, true));
    assert!(!seen.matches("file", None, true));
    assert!(!seen.matches("file", None, false));
    assert!(!seen.matches("file", Some(b"first"), true));
    seen.observe(Observation {
        path: "file",
        bytes: b"first",
        call_id: "a",
        complete_output: None,
    });
    assert!(seen.matches("file", Some(b"first"), true));
    assert!(seen.matches("new", None, true));
}
