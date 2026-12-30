//! Reviewers get only current matching rules.
use crate::{
    CloudAccess,
    memory::{check, store_error},
};
use ievolve_core::RunError;
use ievolve_store::memory::{Audience, Entry, Kind, Recall};
use serde_json::json;
use std::path::Path;

impl CloudAccess {
    pub(super) fn review_memory(
        &self,
        project: &Path,
        query: &str,
        audience: Audience,
    ) -> Result<Vec<Entry>, RunError> {
        let store = self.project_store(project)?;
        let matches = store
            .recall(query, audience, Recall::Match, &[])
            .map_err(store_error)?;
        let mut rules = Vec::new();
        for matched in matches {
            let Some(entry) = store
                .usable_memory(matched.id, audience)
                .map_err(store_error)?
            else {
                continue;
            };
            if entry.details.kind == Some(Kind::Todo) {
                continue;
            }
            // Check file and symbol evidence without updating the entry or
            // running commands. A review never decides what the user remembers.
            if let Some(proof) = &entry.details.check
                && check::present(&ievolve_tools::Project::open(project)?, proof) == Some(false)
            {
                continue;
            }
            rules.push(entry);
        }
        Ok(rules)
    }
}

pub(super) fn data(entry: &Entry) -> String {
    json!({"confirmed_project_rule": {
        "text": entry.draft.text,
        "scope": entry.draft.scope,
        "kind": entry.details.kind,
        "exceptions": entry.details.exceptions
    }})
    .to_string()
}

#[test]
fn review_loads_only_current_confirmed_matches_in_this_project()
-> Result<(), Box<dyn std::error::Error>> {
    use ievolve_store::{consent::ConsentStore, memory::Draft};
    use std::{fs, sync::Arc};

    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("repo");
    let other = tmp.path().join("other");
    fs::create_dir(&project)?;
    fs::create_dir(&other)?;
    fs::write(project.join("proof"), "exists")?;
    let access = CloudAccess {
        bundled_skills: &[],
        selection: None,
        folder: None,
        lease: None,
        consent: Arc::new(ConsentStore::new(tmp.path().join("state"))),
        credentials: crate::access::test_credentials(),
        web_download: |_, _| (403, vec![]),
        endpoint: String::new(),
        toolset: Default::default(),
    };
    access.set(&project, true)?;
    for command in [
        "/remember Compatibility | parser | readV1 | Preserve the old format.",
        "/memory set 1 except Experimental clients",
        "/remember Billing | prices | totalCents | unrelated",
        "/memory pin 2",
        "/remember Private | parser | readV1 | private note",
        "/memory local 3",
        "/remember Tasks | parser | readV1 | outstanding task",
        "/memory set 4 kind todo",
        "/remember Previous | parser | readV1 | stale",
        "/memory set 5 check file proof",
    ] {
        access.memory_command(&project, command)?;
    }
    fs::remove_file(project.join("proof"))?;
    {
        let store = access.project_store(&project)?;
        let author = store.create_session()?;
        store.note(
            Draft {
                topic: "Unconfirmed".into(),
                scope: "parser".into(),
                cues: vec!["readV1".into()],
                text: "model suggestion".into(),
            },
            &author,
            &"".into(),
        )?;
    };

    let query = "src/reader.rs\n+fn readV1() {}";
    let rules = access.review_memory(&project, query, Audience::Cloud)?;
    assert_eq!(rules.len(), 1);
    let context = rules.iter().map(data).collect::<String>();
    for expected in ["Preserve the old format.", "Experimental clients"] {
        assert!(context.contains(expected), "{expected}");
    }
    for excluded in [
        "unrelated",
        "private note",
        "outstanding task",
        "stale",
        "model suggestion",
        "readV1",
        "proof",
    ] {
        assert!(!context.contains(excluded), "{excluded}");
    }
    let entries = access.project_store(&project)?.entries()?;
    assert!(entries.iter().all(|e| e.state.is_none()));
    access.memory_command(&project, "/memory local 1")?;
    assert!(
        access
            .review_memory(&project, query, Audience::Cloud)?
            .is_empty()
    );
    assert!(
        access
            .review_memory(&other, query, Audience::Local)?
            .is_empty()
    );
    Ok(())
}
