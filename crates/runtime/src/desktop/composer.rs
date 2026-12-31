//! Local, main-window completion data. A path or branch label conveys no authority.
use super::{
    Desktop, Sequence, Snapshot,
    client::{reason, refused},
};
use crate::Refusal;
use ievolve_store::redact::redact;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct ComposerArgs {
    pub project: String,
    pub files: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ComposerInfo {
    pub branch: Option<String>,
    pub files: Vec<String>,
    pub limited: bool,
}

impl Desktop {
    pub fn composer(&self, args: ComposerArgs) -> Result<Snapshot<ComposerInfo>, Refusal> {
        let root = self.access.recent_project(&args.project).map_err(reason)?;
        let key = self.knowledge_key()?;
        let branch =
            ievolve_workspace::review::head_label(&root).filter(|name| redact(name, &key) == *name);
        let mut files = Vec::new();
        let mut limited = false;
        if args.files {
            // The project scan enforces link, path, ignore, entry, byte and time limits.
            // Bound the IPC reply independently. Only return names that can be displayed verbatim.
            let paths =
                ievolve_tools::project_files(&root).map_err(|_| refused("project_unavailable"))?;
            let mut bytes = 0;
            for path in paths {
                if path
                    .split_whitespace()
                    .skip(1)
                    .any(|part| part.starts_with('@'))
                    || redact(&path, &key) != path
                {
                    continue;
                }
                bytes += path.len();
                if bytes > 1024 * 1024 || files.len() == 5_000 {
                    limited = true;
                    break;
                }
                files.push(path);
            }
        }
        Ok(Snapshot {
            seq: Sequence::try_from(0).map_err(refused)?,
            data: ComposerInfo {
                branch,
                files,
                limited,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::test_client;
    use std::fs;

    #[test]
    fn composer_returns_names_on_demand_for_one_registered_project()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("one");
        let other = dir.path().join("two");
        fs::create_dir_all(root.join(".git"))?;
        fs::create_dir_all(root.join("src"))?;
        fs::create_dir_all(&other)?;
        fs::write(
            root.join(".git/HEAD"),
            "ref: refs/heads/fix/session-switch\n",
        )?;
        fs::write(root.join(".git/config"), "not a Git configuration")?;
        fs::write(root.join(".gitignore"), "ignored.txt\n")?;
        for name in [
            "src/View.tsx",
            "src/Other view.tsx",
            "ignored.txt",
            ".env",
            ".env.local",
            "synthetic-credential-only.txt",
            "bad @image.png extra.txt",
        ] {
            fs::write(root.join(name), "FILE_BODY_STAYS_LOCAL")?;
        }
        fs::write(other.join("separate.rs"), "second")?;
        let access = test_client(dir.path());
        let id = access.remember_project(&root)?;
        let second = access.remember_project(&other)?;
        access
            .credentials
            .save(crate::access::NAME, &"synthetic-credential-only".into())?;
        let desktop = Desktop::new(access);
        let read = |project: &str, files| {
            desktop.composer(ComposerArgs {
                project: project.into(),
                files,
            })
        };
        let summary = read(&id, false)?.data;
        assert_eq!(summary.branch.as_deref(), Some("fix/session-switch"));
        assert!(summary.files.is_empty());
        let data = read(&id, true)?.data;
        assert!(data.files.contains(&"src/View.tsx".into()));
        assert!(data.files.contains(&"src/Other view.tsx".into()));
        let json = serde_json::to_string(&data)?;
        for hidden in [
            ".env",
            "ignored.txt",
            ".git/HEAD",
            "separate.rs",
            "synthetic-credential-only",
            "FILE_BODY_STAYS_LOCAL",
            "@image.png",
        ] {
            assert!(!json.contains(hidden), "{hidden}");
        }
        let separate = read(&second, true)?.data;
        assert_eq!(separate.files, ["separate.rs"]);
        assert!(separate.branch.is_none());
        assert!(read("../two", true).is_err());
        desktop.access.forget_project(&id)?;
        assert!(read(&id, true).is_err());
        Ok(())
    }
}
