//! Read Markdown definitions through the same path rules as project tools.
use crate::{
    Project,
    files::{Directory, denied},
    scan, staging,
};
use std::{io, path::Path};

pub type AgentFiles = Vec<(String, String)>;

/// Incomplete enumeration could hide a restriction in the other directory.
/// Preserve unreadable names with empty contents so parsing refuses that name.
pub fn agent_files(config: &Path, project: &Path) -> (AgentFiles, AgentFiles) {
    let user = match Directory::project(config) {
        Ok(root) => discover(root, "agents"),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e),
    };
    let repo = Project::open(project)
        .map_err(|_| denied())
        .and_then(|p| discover(p.0, ".agents/agents"));
    match (user, repo) {
        (Ok(user), Ok(repo)) => (user, repo),
        _ => Default::default(),
    }
}

fn discover(root: Directory, prefix: &str) -> io::Result<AgentFiles> {
    // Retain parent handles while enumerating below them on Windows.
    let mut dir = root.pin_project()?;
    let mut parents = Vec::new();
    for part in prefix.split('/') {
        match dir.is_dir(part) {
            Ok(true) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
            _ => return Err(denied()),
        }
        let child = dir.child(part)?;
        parents.push(dir);
        dir = child;
    }
    let mut files = Vec::new();
    for (index, entry) in dir.names()?.enumerate() {
        if index >= 256 {
            return Err(denied());
        }
        let file = entry?;
        let Some((name, extension)) = file.rsplit_once('.') else {
            continue;
        };
        if !extension.eq_ignore_ascii_case("md")
            || !scan::allowed_name(&file)
            || name.chars().count() > 64
        {
            continue;
        }
        if files.len() >= 32 {
            return Err(denied());
        }
        let path = format!("{prefix}/{file}");
        let text = if staging::excluded(&file) || staging::sensitive(&file) {
            None
        } else {
            scan::current(&root, &path)
                .ok()
                .flatten()
                .filter(|bytes| bytes.len() <= 16 * 1024)
                .and_then(|bytes| String::from_utf8(bytes).ok())
        };
        files.push((name.to_owned(), text.unwrap_or_default()));
    }
    files.sort_unstable();
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io};

    #[test]
    fn only_safe_markdown_reaches_the_catalog() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let home = temp.path().join(".ievolve");
        let project = temp.path().join("project");
        let dir = project.join(".agents/agents");
        fs::create_dir_all(home.join("agents"))?;
        fs::create_dir_all(&dir)?;
        fs::write(home.join("agents/audit.md"), "user")?;
        fs::write(project.join(".gitignore"), "ignored.md\n")?;
        fs::write(dir.join("safe.md"), "project")?;
        fs::write(dir.join("ignored.md"), "ignore this")?;
        fs::write(dir.join("secret.md"), "sk-synthetic-test-placeholder-only")?;
        fs::write(dir.join("notes.txt"), "other")?;
        fs::write(dir.join("oversized.md"), vec![b'x'; 16_385])?;
        fs::write(project.join("outside"), "outside")?;
        fs::hard_link(project.join("outside"), dir.join("linked.md"))?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(project.join("outside"), dir.join("symlink.md"))?;
        let (user, files) = agent_files(&home, &project);
        assert_eq!(user, [("audit".into(), "user".into())]);
        assert!(files.contains(&("safe".into(), "project".into())));
        for name in ["ignored", "secret", "oversized", "linked"] {
            assert!(files.contains(&(name.into(), String::new())), "{name}");
        }
        assert!(
            files
                .iter()
                .all(|(name, text)| name == "safe" || text.is_empty())
        );
        Ok(())
    }

    #[test]
    fn partial_discovery_cannot_relax_a_project_restriction() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let project = temp.path().join("project");
        let config = temp.path().join("config");
        fs::create_dir_all(config.join("agents"))?;
        fs::write(config.join("agents/audit.md"), "user")?;
        fs::create_dir_all(&project)?;
        assert_eq!(agent_files(&config, &project).0.len(), 1);
        fs::write(project.join(".agents"), "not a directory")?;
        assert_eq!(agent_files(&config, &project), Default::default());
        Ok(())
    }

    #[test]
    fn empty_user_root_and_too_many_project_files() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let config = temp.path().join("unused");
        let project = temp.path().join("project");
        let dir = project.join(".agents/agents");
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("audit.md"), "read only")?;
        assert_eq!(
            agent_files(&config, &project).1,
            [("audit".into(), "read only".into())]
        );
        fs::create_dir_all(config.join("agents"))?;
        fs::write(config.join("agents/audit.md"), "write")?;
        for index in 0..32 {
            fs::write(dir.join(format!("other-{index}.md")), "search")?;
        }
        assert_eq!(agent_files(&config, &project), Default::default());
        Ok(())
    }
}
