//! One project-memory selection shared by all memory-enabled comparison runs.
use crate::{CloudAccess, Selection, memory, pack::inputs};
use ievolve_store::{
    credentials::CredentialError,
    eval::MemoryReader,
    memory::{Audience, Entry, Kind},
    redact::redact,
};
use ievolve_tools::Project;
use std::path::Path;

const UNAVAILABLE: &str = "Cannot verify project memory for this evaluation.";
const MAX_BYTES: usize = 8 * 1024;
const MAX_ENTRIES: usize = 20;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Frozen {
    catalog: String,
    local: bool,
    entries: Vec<(i64, String)>,
}

fn reader(owner: &CloudAccess, project: &Path) -> Result<MemoryReader, String> {
    let root = owner
        .consent
        .state_root(project, false)
        .map_err(|_| UNAVAILABLE)?;
    MemoryReader::open(&root, &*owner.credentials).map_err(|_| UNAVAILABLE.into())
}

fn audience(owner: &CloudAccess, project: &Path, local: bool) -> Result<Option<Audience>, String> {
    if local {
        return Ok(Some(Audience::Local));
    }
    // Read the current grant as well as the per-entry permission in the
    // catalog. An earlier provider grant might never have covered memory.
    Ok(owner
        .consent
        .memory_allowed(project)
        .map_err(|_| UNAVAILABLE)?
        .then_some(Audience::Cloud))
}

fn reference(project: &Project, entry: &Entry) -> Option<String> {
    // Check file and symbol evidence without changing its stored verdict.
    // An evaluation has no authority to act on another task's reminders.
    if entry.details.kind == Some(Kind::Todo)
        || entry
            .details
            .check
            .as_ref()
            .is_some_and(|proof| memory::check::present(project, proof) == Some(false))
    {
        return None;
    }
    let data = memory::reference(entry);
    // The comparison runs in a separate tree. Keep absolute host paths out
    // of both the model context and the serialized snapshot.
    for field in data.as_object()?.values().filter_map(|v| v.as_str()) {
        if field
            .split(|c: char| c.is_whitespace() || "=\"'`([{<,:;".contains(c))
            .any(|word| word.starts_with(['/', '\\']))
        {
            return None;
        }
    }
    let text = data.to_string();
    inputs::safe(&text).then_some(text)
}

pub(super) fn capture(
    owner: &CloudAccess,
    project: &Path,
    selection: &Selection,
    goal: &str,
) -> Result<Frozen, String> {
    let reader = reader(owner, project)?;
    let mut frozen = Frozen {
        catalog: reader.identity().to_owned(),
        local: selection.local(),
        entries: vec![],
    };
    let Some(audience) = audience(owner, project, frozen.local)? else {
        return Ok(frozen);
    };
    let recalled = reader.recall(goal, audience).map_err(|_| UNAVAILABLE)?;
    if recalled.is_empty() {
        return Ok(frozen);
    }
    let project = Project::open(project).map_err(|_| UNAVAILABLE)?;
    let key = match owner.redaction(selection).redaction_key() {
        Ok(key) => key,
        Err(CredentialError::Missing) => "".into(),
        Err(_) => return Err(UNAVAILABLE.into()),
    };
    // Budget the newline between references, keeping each JSON object whole.
    let mut remaining = MAX_BYTES;
    for entry in recalled.into_iter().take(MAX_ENTRIES) {
        if let Some(text) = reference(&project, &entry)
            && let Some(left) =
                remaining.checked_sub(text.len() + usize::from(!frozen.entries.is_empty()))
            && redact(&text, &key) == text
        {
            remaining = left;
            frozen.entries.push((entry.id, text));
        }
    }
    Ok(frozen)
}

impl Frozen {
    pub(super) fn context(&self) -> Result<Vec<String>, String> {
        let bytes = self
            .entries
            .iter()
            .map(|(_, text)| text.len())
            .sum::<usize>()
            + self.entries.len().saturating_sub(1);
        if self.entries.len() > MAX_ENTRIES || bytes > MAX_BYTES {
            return Err(UNAVAILABLE.into());
        }
        Ok(self.entries.iter().map(|(_, text)| text.clone()).collect())
    }

    /// Recheck exactly the selected IDs. New entries and ranking changes
    /// cannot replace or reorder a reference halfway through a comparison.
    pub(super) fn current(
        &self,
        owner: &CloudAccess,
        project: &Path,
        selection: &Selection,
    ) -> Result<bool, String> {
        let reader = reader(owner, project)?;
        if self.local != selection.local() || self.catalog != reader.identity() {
            return Ok(false);
        }
        if self.entries.is_empty() {
            return Ok(true);
        }
        let Some(audience) = audience(owner, project, self.local)? else {
            return Ok(false);
        };
        let project = Project::open(project).map_err(|_| UNAVAILABLE)?;
        for (id, saved) in &self.entries {
            let current = reader.usable(*id, audience).map_err(|_| UNAVAILABLE)?;
            if current
                .as_ref()
                .and_then(|e| reference(&project, e))
                .as_ref()
                != Some(saved)
            {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ievolve_store::{
        consent::ConsentStore,
        memory::{Details, Proof},
    };
    use std::{fs, path::PathBuf, sync::Arc};

    type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn setup(root: &Path) -> Test<(CloudAccess, PathBuf, Selection)> {
        let project = root.join("project");
        fs::create_dir(&project)?;
        let access = CloudAccess {
            bundled_skills: &[],
            selection: None,
            folder: None,
            lease: None,
            consent: Arc::new(ConsentStore::new(root.join("state"))),
            credentials: crate::access::test_credentials(),
            web_download: |_, _| panic!("offline memory selection"),
            endpoint: String::new(),
            toolset: Default::default(),
        };
        Ok((access, project, crate::select(crate::LOCAL_MODEL, None)?))
    }

    #[test]
    fn a_frozen_selection_survives_round_trip_and_ranking_changes_but_not_content_edits() -> Test {
        let root = tempfile::tempdir()?;
        let (owner, project, local) = setup(root.path())?;
        owner.memory_command(
            &project,
            "/remember Formats | parser | readV1 | Keep the old format.",
        )?;
        let frozen = capture(&owner, &project, &local, "Fix readV1")?;
        let context = frozen.context()?;
        assert!(context.join("").contains("Keep the old format."));
        let saved = serde_json::to_vec(&frozen)?;
        let restored: Frozen = serde_json::from_slice(&saved)?;
        owner.memory_command(
            &project,
            "/remember Pricing | money | charge | Charge in cents.",
        )?;
        owner.memory_command(&project, "/memory pin 2")?;
        assert_eq!(restored.context()?, context);
        assert!(restored.current(&owner, &project, &local)?);
        owner.memory_command(&project, "/memory set 1 except Legacy clients")?;
        assert!(!restored.current(&owner, &project, &local)?);
        assert_eq!(restored.context()?, context);
        Ok(())
    }

    #[test]
    fn sharing_and_current_project_grants_are_required_on_every_cloud_dispatch() -> Test {
        let root = tempfile::tempdir()?;
        let (owner, project, local) = setup(root.path())?;
        let cloud = Selection::default();
        owner.memory_command(
            &project,
            "/remember Pending | parser | pending | Pending marker",
        )?;
        owner.set(&project, true)?;
        owner.memory_command(
            &project,
            "/remember Public | parser | public | Shared marker",
        )?;
        owner.memory_command(
            &project,
            "/remember Private | parser | private | Local marker",
        )?;
        owner.memory_command(&project, "/memory local 3")?;
        let frozen = capture(&owner, &project, &cloud, "parser")?;
        let text = frozen.context()?.join("");
        assert!(text.contains("Shared marker"));
        assert!(!text.contains("Pending marker") && !text.contains("Local marker"));
        let private = capture(&owner, &project, &local, "parser")?;
        assert!(private.context()?.join("").contains("Local marker"));
        assert!(!private.current(&owner, &project, &cloud)?);
        owner.set(&project, false)?;
        assert!(!frozen.current(&owner, &project, &cloud)?);
        assert!(
            capture(&owner, &project, &cloud, "parser")?
                .context()?
                .is_empty()
        );
        owner.set(&project, true)?;
        owner.memory_command(&project, "/memory local 2")?;
        assert!(!frozen.current(&owner, &project, &cloud)?);
        owner.memory_command(&project, "/memory off")?;
        assert!(!private.current(&owner, &project, &local)?);
        assert!(
            capture(&owner, &project, &local, "parser")?
                .context()?
                .is_empty()
        );
        Ok(())
    }

    #[test]
    fn references_exclude_host_paths_and_secrets_and_stop_at_complete_entries() -> Test {
        let root = tempfile::tempdir()?;
        let (owner, project, _) = setup(root.path())?;
        let cloud = Selection::default();
        owner.set(&project, true)?;
        for (topic, text) in [
            ("Unix", "Review `/private/project/release`."),
            ("Windows", r"Review `D:\private\release`."),
            ("Token", "Keep synthetic-only-credential local."),
            ("Visible", "Keep src/parser.rs compatible."),
        ] {
            owner.memory_command(
                &project,
                &format!("/remember {topic} | parser | readV1 | {text}"),
            )?;
        }
        owner
            .credentials
            .save(crate::access::NAME, &"synthetic-only-credential".into())?;
        let context = capture(&owner, &project, &cloud, "parser")?.context()?;
        assert_eq!(context.len(), 1);
        assert!(context[0].contains("src/parser.rs"));

        for index in 1..=12 {
            let text = "界".repeat(400);
            owner.memory_command(
                &project,
                &format!("/remember Rule{index} | parser | readV1 | {text}{index}"),
            )?;
        }
        let context = capture(&owner, &project, &cloud, "parser")?.context()?;
        assert!((2..12).contains(&context.len()));
        assert!(context.join("\n").len() <= MAX_BYTES);
        for line in context {
            assert!(serde_json::from_str::<serde_json::Value>(&line)?.is_object());
        }
        Ok(())
    }

    #[test]
    fn eligibility_checks_are_read_only_and_the_snapshot_stays_in_its_project() -> Test {
        let root = tempfile::tempdir()?;
        let (owner, project, local) = setup(root.path())?;
        let other = root.path().join("other");
        fs::create_dir(&other)?;
        for path in [&project, &other] {
            owner.memory_command(
                path,
                "/remember Code | parser | readV1 | Must stay compatible.",
            )?;
            owner.memory_command(path, "/remember Reminders | parser | readV1 | Other task.")?;
            let store = owner.project_store(path)?;
            store.set_details(
                1,
                Details {
                    check: Some(Proof::File("proof".into())),
                    ..Details::default()
                },
                &"".into(),
            )?;
            store.set_details(
                2,
                Details {
                    kind: Some(Kind::Todo),
                    ..Details::default()
                },
                &"".into(),
            )?;
            fs::write(path.join("proof"), "ok")?;
        }
        let frozen = capture(&owner, &project, &local, "readV1")?;
        let text = frozen.context()?.join("");
        assert!(text.contains("Must stay compatible."));
        assert!(!text.contains("Other task.") && !text.contains("proof"));
        assert!(!frozen.current(&owner, &other, &local)?);
        fs::remove_file(project.join("proof"))?;
        assert!(!frozen.current(&owner, &project, &local)?);
        assert!(
            capture(&owner, &project, &local, "readV1")?
                .context()?
                .is_empty()
        );
        let store = owner.project_store(&project)?;
        assert!(store.entries()?[0].state.is_none());
        assert!(store.catalog().session_ids()?.is_empty());
        Ok(())
    }
}
