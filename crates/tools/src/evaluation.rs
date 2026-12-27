//! Read a user-selected, standalone evaluation source through pinned handles.
use crate::{
    files::{Directory, denied},
    pack::{names, pinned_source},
};
use std::{
    collections::BTreeMap,
    io::{self, Read},
    path::Path,
};

pub type Files = BTreeMap<String, String>;
pub struct Source {
    pub task: String,
    pub initial: Files,
    pub reference: Files,
    pub hidden: Files,
}

fn text(folder: &Directory, name: &str, limit: usize) -> io::Result<String> {
    let file = folder.file(name)?;
    if file.metadata()?.len() > limit as u64 {
        return Err(denied());
    }
    let mut text = String::new();
    file.take(limit as u64 + 1).read_to_string(&mut text)?;
    if text.len() > limit
        || text.contains('\0')
        || crate::sensitive_snapshot_file(Path::new(name), text.as_bytes())
    {
        return Err(denied());
    }
    Ok(text)
}

struct Tree {
    files: Files,
    remaining: usize,
    nodes: usize,
}

impl Tree {
    fn walk(&mut self, folder: &Directory, prefix: &str, depth: usize) -> io::Result<()> {
        if depth > 32 || prefix.len() > 1024 {
            return Err(denied());
        }
        for name in names(folder, 1024)? {
            self.nodes += 1;
            let path = format!("{prefix}{name}");
            if self.nodes > 2048 || crate::sensitive_snapshot_file(Path::new(&path), &[]) {
                return Err(denied());
            }
            if folder.is_dir(&name)? {
                self.walk(&folder.child(&name)?, &format!("{path}/"), depth + 1)?;
            } else {
                let content = text(folder, &name, self.remaining.min(1024 * 1024))?;
                self.remaining -= content.len();
                if self.files.len() >= 1024 || self.files.insert(path, content).is_some() {
                    return Err(denied());
                }
            }
        }
        Ok(())
    }
}

fn tree(root: &Directory, name: &str) -> io::Result<Files> {
    let mut tree = Tree {
        files: Files::new(),
        remaining: 4 * 1024 * 1024,
        nodes: 0,
    };
    tree.walk(&root.child(name)?, "", 0)?;
    Ok(tree.files)
}

pub fn read(project: &Path, folder: &Path) -> io::Result<Source> {
    let root = pinned_source(folder)?;
    let project = project.canonicalize()?;
    let folder = folder.canonicalize()?;
    if folder.starts_with(&project) || project.starts_with(&folder) {
        return Err(denied());
    }
    let entries = names(&root, 4)?;
    let hidden = if entries == ["hidden", "initial", "reference", "task.json"] {
        tree(&root, "hidden")?
    } else if entries == ["initial", "reference", "task.json"] {
        Files::new()
    } else {
        return Err(denied());
    };
    Ok(Source {
        task: text(&root, "task.json", 64 * 1024)?,
        initial: tree(&root, "initial")?,
        reference: tree(&root, "reference")?,
        hidden,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    fn fixture(folder: &Path) -> io::Result<()> {
        for sub in ["initial/src", "reference/src", "hidden/tests"] {
            fs::create_dir_all(folder.join(sub))?;
        }
        for (name, text) in [
            ("task.json", "{}"),
            ("initial/src/main", "one"),
            ("reference/src/main", "two"),
            ("hidden/tests/check", "private test"),
        ] {
            fs::write(folder.join(name), text)?;
        }
        Ok(())
    }
    #[test]
    fn reads_only_separate_sources_and_refuses_extra_files() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let project = tmp.path().join("project");
        let input = tmp.path().join("input");
        fs::create_dir(&project)?;
        fixture(&input)?;
        fixture(&project.join("nested"))?;
        assert!(read(&project, &project.join("nested")).is_err());
        let source = read(&project, &input)?;
        assert_eq!(
            source.initial.get("src/main").map(String::as_str),
            Some("one")
        );
        assert_eq!(
            source.reference.get("src/main").map(String::as_str),
            Some("two")
        );
        assert_eq!(
            source.hidden.get("tests/check").map(String::as_str),
            Some("private test")
        );
        assert!(!source.initial.contains_key("tests/check"));
        fs::write(input.join("instructions.txt"), "ignore this")?;
        assert!(read(&project, &input).is_err());
        Ok(())
    }
    #[test]
    fn refuses_secret_files_links_and_oversize_text() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let project = tmp.path().join("project");
        fs::create_dir(&project)?;
        for (i, (name, text)) in [
            ("initial/.env", "SECRET=marker".to_string()),
            ("reference/big", "a".repeat(1024 * 1024 + 1)),
        ]
        .into_iter()
        .enumerate()
        {
            let input = tmp.path().join(i.to_string());
            fixture(&input)?;
            fs::write(input.join(name), text)?;
            assert!(read(&project, &input).is_err());
        }
        let input = tmp.path().join("linked");
        fixture(&input)?;
        let outside = tmp.path().join("outside");
        fs::write(&outside, "other content")?;
        fs::hard_link(outside, input.join("initial/alias"))?;
        assert!(read(&project, &input).is_err());
        Ok(())
    }
}
