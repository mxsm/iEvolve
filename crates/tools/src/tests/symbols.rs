//! Offline declaration experiment. There is no provider tool or persisted index.
use super::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

mod navigation;

const MAX_DECLARATIONS: usize = 4096;
const MAX_NAME: usize = 128;
const MAX_MATCHES: usize = 16;

#[derive(Clone, Debug, serde::Serialize)]
struct Location {
    path: String,
    symbol: String,
    line: usize,
    revision: String,
}

struct Symbols<'a> {
    project: &'a Project,
    by_name: BTreeMap<String, Vec<Location>>,
}

// Deliberately small grammar. A caller still needs to read the declaration.
fn function(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let rest = line
        .strip_prefix("pub ")
        .unwrap_or(line)
        .strip_prefix("fn ")?;
    let (name, _) = rest.split_once(['(', '<'])?;
    (name.len() <= MAX_NAME
        && name.starts_with(|c: char| c == '_' || c.is_alphabetic())
        && name.chars().all(|c| c == '_' || c.is_alphanumeric()))
    .then_some(name)
}

impl<'a> Symbols<'a> {
    fn build(project: &'a Project) -> Result<Self> {
        let mut by_name = BTreeMap::<String, Vec<Location>>::new();
        let mut count = 0;
        // Rules must participate in the walk, even though they are never indexed.
        let files = project
            .files(|p| p.ends_with(".gitignore") || p.extension().is_some_and(|e| e == "rs"))?;
        for (path, bytes) in files {
            if path.ends_with(".gitignore") || sensitive_snapshot_file(&path, &bytes) {
                continue;
            }
            let path = path.to_str().ok_or("invalid path")?;
            let revision = hex::encode(Sha256::digest(&bytes));
            for (index, line) in std::str::from_utf8(&bytes)?.lines().enumerate() {
                if let Some(name) = function(line) {
                    count += 1;
                    if count > MAX_DECLARATIONS {
                        return Err("declaration budget exhausted".into());
                    }
                    by_name.entry(name.to_owned()).or_default().push(Location {
                        path: path.to_owned(),
                        symbol: name.to_owned(),
                        line: index + 1,
                        revision: revision.clone(),
                    });
                }
            }
        }
        Ok(Self { project, by_name })
    }

    // Never serve a truncated set as unique. A miss, overflow or stale result
    // sends the caller back to ordinary scoped search.
    fn lookup(&self, name: &str) -> Option<&[Location]> {
        let hits = self.by_name.get(name)?;
        if hits.len() > MAX_MATCHES || serde_json::to_vec(hits).ok()?.len() > MAX_OUTPUT {
            return None;
        }
        for hit in hits {
            let bytes = self.project.current(&hit.path).ok()??;
            if hex::encode(Sha256::digest(&bytes)) != hit.revision {
                return None;
            }
        }
        Some(hits)
    }
}

#[test]
fn navigation_uses_the_pinned_project_and_rechecks_visibility() -> Result {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("one");
    let other = tmp.path().join("two");
    fs::create_dir_all(root.join("src"))?;
    fs::create_dir_all(root.join("secrets"))?;
    fs::create_dir_all(other.join("src"))?;
    let source = "fn open() { /* body excluded */ }";
    fs::write(root.join("src/lib.rs"), source)?;
    fs::write(other.join("src/lib.rs"), source)?;
    fs::write(other.join("src/else.rs"), "fn external() {}")?;
    fs::write(root.join("src/.gitignore"), "hidden.rs\n")?;
    for path in [
        "secrets/a.rs",
        ".env.rs",
        "src/hidden.rs",
        "id_rsa.rs",
        "src/a.txt",
    ] {
        fs::write(root.join(path), "fn blocked() {}")?;
    }
    fs::write(
        root.join("sensitive.rs"),
        "fn key() {}\n// PRIVATE KEY-----",
    )?;
    fs::hard_link(other.join("src/else.rs"), root.join("link.rs"))?;
    symlink_file(other.join("src/lib.rs"), root.join("alias.rs"))?;
    symlink_dir(&other, root.join("linked"))?;
    let project = Project::open(&root)?;
    let map = Symbols::build(&project)?;
    assert_eq!(map.by_name.len(), 1);
    let hits = map.lookup("open").ok_or("missing declaration")?;
    assert_eq!(hits.len(), 1);
    assert_eq!((&*hits[0].path, hits[0].line), ("src/lib.rs", 1));
    assert!(!serde_json::to_string(hits)?.contains("body excluded"));
    fs::write(root.join("src/.gitignore"), "*.rs\n")?;
    assert!(map.lookup("open").is_none());
    fs::rename(&root, tmp.path().join("moved"))?;
    fs::rename(&other, &root)?;
    assert!(map.lookup("open").is_none());
    Ok(())
}

#[test]
fn stale_location_cannot_authorize_a_read_or_write() -> Result {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let source = root.join("src.rs");
    fs::write(&source, "fn old() {}")?;
    let project = Project::open(root)?;
    let map = Symbols::build(&project)?;
    let tools = read_tracked(
        root,
        Arc::new(|_| panic!("navigation cannot grant edit coverage")),
    )?;
    let hit = &map.lookup("old").ok_or("missing declaration")?[0];
    fs::write(&source, "fn replacement() {}")?;
    assert!(map.lookup("old").is_none());
    let output = range::page(&tools, &hit.path, hit.line, 1, json!(hit.revision))?;
    assert!(!output.ok && output.output.contains("revision changed"));
    fs::remove_file(source)?;
    assert!(map.lookup("old").is_none());
    Ok(())
}

#[test]
fn overflows_never_return_partial_declarations() -> Result {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let project = Project::open(root)?;
    let file = root.join("navigation_declarations_with_the_same_name.rs");
    let repeated = "fn f() {}\n";
    fs::write(&file, repeated.repeat(MAX_MATCHES + 1))?;
    assert!(Symbols::build(&project)?.lookup("f").is_none());
    let long = "a".repeat(MAX_NAME);
    fs::write(&file, format!("fn {long}() {{}}\n").repeat(MAX_MATCHES))?;
    assert!(Symbols::build(&project)?.lookup(&long).is_none());
    assert!(function(&format!("fn {long}a() {{}}")).is_none());
    fs::write(&file, repeated.repeat(MAX_DECLARATIONS + 1))?;
    assert!(Symbols::build(&project).is_err());
    fs::write(&file, "x".repeat(scan::MAX_FILE + 1))?;
    assert!(Symbols::build(&project).is_err());
    Ok(())
}
