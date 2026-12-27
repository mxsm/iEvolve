//! Read skill files with the project scanner's link, ignore and secret checks.
use crate::{Project, files::Directory, scan};
use std::{io, path::Path, sync::Arc};

pub struct SkillFile {
    root: Arc<Directory>,
    path: String,
    name: String,
    header: String,
}

fn prefix(root: &Directory, user: bool) -> io::Result<&'static str> {
    if user {
        return Ok("skills");
    }
    match root.child(".agents").and_then(|d| d.is_dir("skills")) {
        Ok(true) => Ok(".agents/skills"),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(".claude/skills"),
        _ => Err(crate::files::denied()),
    }
}

// The two manifests identify a pack even in builds without learning support.
// Treat unreadable entries as present so a link cannot hide a manifest.
fn ordinary(dir: &Directory) -> bool {
    ["policy.toml", "checks.toml"].iter().any(
        |name| matches!(dir.is_dir(name), Err(error) if error.kind() == io::ErrorKind::NotFound),
    )
}

impl SkillFile {
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn path(&self) -> &str {
        &self.path
    }
    pub fn header(&self) -> &str {
        &self.header
    }
    pub fn project(project: &Path) -> Vec<Self> {
        let Ok(project) = Project::open(project) else {
            return vec![];
        };
        Self::discover(project.0, false).unwrap_or_default()
    }

    pub fn user(config: &Path) -> Vec<Self> {
        let Ok(dir) = Directory::project(config) else {
            return vec![];
        };
        Self::discover(dir, true).unwrap_or_default()
    }

    fn discover(root: Directory, user: bool) -> io::Result<Vec<Self>> {
        let root = Arc::new(root);
        let mut dir = root.pin_project()?;
        let prefix = prefix(&dir, user)?;
        // Retain parent handles during enumeration on Windows.
        let mut parents = vec![];
        for part in prefix.split('/') {
            let sub = dir.child(part)?;
            parents.push(dir);
            dir = sub;
        }
        let mut names = dir.names()?.take(1025).collect::<io::Result<Vec<_>>>()?;
        if names.len() > 1024 {
            return Err(crate::files::denied());
        }
        names.sort();
        Ok(names
            .into_iter()
            .filter_map(|name| {
                if !scan::allowed_name(&name)
                    || name.chars().count() > 64
                    || !dir.is_dir(&name).ok()?
                {
                    return None;
                }
                if !ordinary(&dir.child(&name).ok()?) {
                    return None;
                }
                let path = format!("{prefix}/{name}/SKILL.md");
                let header = scan::header(&root, &path).ok()?;
                Some(Self {
                    root: root.clone(),
                    name,
                    path,
                    header,
                })
            })
            .collect())
    }

    fn still_ordinary(&self) -> Option<()> {
        let mut dir = self.root.pin_project().ok()?;
        let mut parents = vec![];
        for part in self.path.strip_suffix("/SKILL.md")?.split('/') {
            let child = dir.child(part).ok()?;
            parents.push(dir);
            dir = child;
        }
        ordinary(&dir).then_some(())
    }

    pub fn script(&self, file: &str) -> Option<String> {
        if !self.path.starts_with("skills/")
            || file.contains('\\')
            || file
                .split('/')
                .any(|part| part.starts_with('.') || crate::staging::excluded(part))
        {
            return None;
        }
        let path = scan::relative(format!("skills/{}/scripts/{file}", self.name)).ok()?;
        if scan::header(&self.root, &self.path).ok()? != self.header {
            return None;
        }
        let bytes = scan::current(&self.root, &path).ok()??;
        self.still_ordinary()?;
        String::from_utf8(bytes).ok()
    }

    pub fn read(&self) -> Option<String> {
        let path = scan::relative(self.path.clone()).ok()?;
        let bytes = scan::current(&self.root, &path).ok()??;
        self.still_ordinary()?;
        let text = String::from_utf8(bytes).ok()?;
        text.starts_with(&self.header).then_some(text)
    }
}
