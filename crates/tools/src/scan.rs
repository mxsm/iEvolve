use super::{
    MAX_OUTPUT, Observer, Request,
    files::{Directory, denied},
};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub(super) const MAX_PATH: usize = 1024;
pub(super) const MAX_DEPTH: usize = 32;
pub(super) const MAX_FILE: usize = 1024 * 1024;
const MAX_RULES: usize = 64 * 1024;
const MAX_RULE_LINES: usize = 2048;
const MAX_BYTES: usize = 32 * MAX_FILE;
const MAX_ENTRIES: usize = 20_000;
const MAX_TIME: Duration = Duration::from_secs(3);

/// Aggregate diagnostics for the permitted text walk. No names or contents.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct ScanStats {
    pub entries: usize,
    pub bytes: usize,
    pub largest_file_bytes: u64,
    pub longest_path_bytes: usize,
    pub depth: usize,
    pub elapsed_ms: u128,
    pub filtered: usize,
    pub build_entries: usize,
    pub blocked_by: Option<&'static str>,
}

impl ScanStats {
    pub fn limits() -> serde_json::Value {
        serde_json::json!({
            "entries": MAX_ENTRIES,
            "bytes_exclusive": MAX_BYTES,
            "file_bytes": MAX_FILE,
            "rules_bytes": MAX_RULES,
            "rules_lines": MAX_RULE_LINES,
            "path_bytes": MAX_PATH,
            "depth": MAX_DEPTH,
            "time_ms_exclusive": MAX_TIME.as_millis(),
        })
    }
}

fn invalid_character(c: char) -> bool {
    c.is_control()
        || r#"\/:*?"<>|"#.contains(c)
        || matches!(c,
            '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{206f}' | '\u{feff}')
}

pub(super) fn relative(path: String) -> Result<String, ievolve_core::RunError> {
    #[cfg(windows)]
    let path = path.replace('\\', "/");
    if path.len() > MAX_PATH
        || path.split('/').count() > MAX_DEPTH
        || !path.split('/').all(allowed_name)
    {
        return Err(super::invalid());
    }
    Ok(path)
}

/// Apply one portable policy to both discovered names and supplied paths.
pub(super) fn allowed_name(name: &str) -> bool {
    if name.is_empty() || name.ends_with([' ', '.']) || name.chars().any(invalid_character) {
        return false;
    }
    let upper = name.to_uppercase();
    if matches!(upper.as_str(), ".GIT" | ".ENV") || upper.starts_with(".ENV.") {
        return false;
    }
    let stem = upper
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ');
    !matches!(stem, "CON" | "PRN" | "NUL" | "AUX" | "CONIN$" | "CONOUT$")
        && !stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|n| {
                matches!(
                    n,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        && !stem
            .rsplit_once('~')
            .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

enum Mode<'a> {
    Read(Option<(&'a Observer, &'a str)>),
    Source(&'a mut Option<String>),
    Header(&'a mut String),
    Image(&'a mut Vec<u8>),
    Current(&'a mut Option<Vec<u8>>),
    Search(&'a str),
    Scoped(super::scoped::Page<'a>),
    List(&'a mut Vec<String>),
    Stage {
        include: &'a dyn Fn(&Path) -> bool,
        files: &'a mut Vec<(PathBuf, Vec<u8>)>,
    },
}

struct Scan<'a> {
    mode: Mode<'a>,
    rules: Vec<Gitignore>,
    start: Instant,
    stats: ScanStats,
    entries: usize,
    bytes: usize,
    output: String,
    truncated: bool,
}

pub(super) fn run(
    root: &Directory,
    request: &Request,
    observe: Option<(&Observer, &str)>,
) -> Result<String, &'static str> {
    const UNAVAILABLE: &str = "Project text unavailable or access denied.";
    let root = &root.pin_project().map_err(|_| UNAVAILABLE)?;
    let (path, mode) = match request {
        Request::Scoped(query) => {
            let page = super::scoped::Page::new(query);
            let directory = query.directory.as_ref().map(|name| format!("{name}/"));
            let mut scan = Scan::new(Mode::Scoped(page));
            scan.visit(root, "", directory.as_deref(), 0)
                .map_err(|_| UNAVAILABLE)?;
            scan.full();
            let Mode::Scoped(page) = scan.mode else {
                return Err(UNAVAILABLE);
            };
            return page.finish();
        }
        Request::Range(page) => {
            let mut text = None;
            let mut scan = Scan::new(Mode::Source(&mut text));
            scan.visit(root, "", Some(&page.path), 0)
                .map_err(|_| UNAVAILABLE)?;
            if scan.full() {
                return Err(UNAVAILABLE);
            }
            return page.render(&text.ok_or(UNAVAILABLE)?, observe);
        }
        Request::Read(path) => (Some(path.as_str()), Mode::Read(observe)),
        Request::Search(query) => (None, Mode::Search(query)),
    };
    let mut scan = Scan::new(mode);
    scan.visit(root, "", path, 0).map_err(|_| UNAVAILABLE)?;
    if scan.truncated {
        const NOTE: &str = "\n[truncated]\n";
        scan.output
            .truncate(scan.output.floor_char_boundary(MAX_OUTPUT - NOTE.len()));
        scan.output.push_str(NOTE);
    }
    Ok(scan.output)
}

/// The files that the read tool could open, in order. Stop early in a very
/// large project.
pub(super) fn list(project: &Directory) -> io::Result<Vec<String>> {
    let root = project.pin_project()?;
    let mut files = vec![];
    Scan::new(Mode::List(&mut files)).visit(&root, "", None, 0)?;
    Ok(files)
}

pub(super) fn image(project: &Directory, path: &str) -> io::Result<Vec<u8>> {
    let root = project.pin_project()?;
    let mut bytes = vec![];
    let mut scan = Scan::new(Mode::Image(&mut bytes));
    scan.visit(&root, "", Some(path), 0)?;
    if scan.full() {
        return Err(denied());
    }
    Ok(bytes)
}

pub(super) fn header(project: &Directory, path: &str) -> io::Result<String> {
    let root = project.pin_project()?;
    let mut data = String::new();
    let mut scan = Scan::new(Mode::Header(&mut data));
    scan.visit(&root, "", Some(path), 0)?;
    if scan.full() {
        return Err(denied());
    }
    Ok(data)
}

pub(super) fn current(project: &Directory, path: &str) -> io::Result<Option<Vec<u8>>> {
    let root = project.pin_project()?;
    let mut bytes = None;
    let mut scan = Scan::new(Mode::Current(&mut bytes));
    scan.visit(&root, "", Some(path), 0)?;
    if scan.full() {
        return Err(denied());
    }
    Ok(bytes)
}

pub(super) fn stage(
    project: &Directory,
    include: &dyn Fn(&Path) -> bool,
    stats: &mut ScanStats,
) -> io::Result<Vec<(PathBuf, Vec<u8>)>> {
    *stats = ScanStats {
        blocked_by: Some("project_unavailable"),
        ..Default::default()
    };
    let root = project.pin_project()?;
    let mut files = Vec::new();
    let mut scan = Scan::new(Mode::Stage {
        include,
        files: &mut files,
    });
    let result = scan.visit(&root, "", None, 0);
    let full = scan.full();
    *stats = scan.stats;
    stats.entries = scan.entries;
    stats.bytes = scan.bytes;
    stats.elapsed_ms = scan.start.elapsed().as_millis();
    if full || result.is_err() {
        stats.blocked_by.get_or_insert("rules_or_access");
        return Err(denied());
    }
    files.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    Ok(files)
}

impl<'a> Scan<'a> {
    fn new(mode: Mode<'a>) -> Self {
        Self {
            mode,
            rules: vec![],
            start: Instant::now(),
            stats: ScanStats::default(),
            entries: 0,
            bytes: 0,
            output: String::new(),
            truncated: false,
        }
    }

    fn full(&mut self) -> bool {
        let limit = if self.entries > MAX_ENTRIES {
            Some("entry_count")
        } else if self.bytes >= MAX_BYTES {
            Some("total_bytes")
        } else if self.start.elapsed() >= MAX_TIME {
            Some("time")
        } else {
            None
        };
        if let Mode::Scoped(page) = &mut self.mode {
            if page.more {
                return true;
            }
            if let Some(reason) = limit {
                page.incomplete = Some(reason);
                return true;
            }
        }
        if let Some(reason) = limit {
            self.stop_stage(reason);
        }
        self.truncated |= self.output.len() > MAX_OUTPUT || limit.is_some();
        self.truncated
    }

    fn stop_stage(&mut self, reason: &'static str) {
        if matches!(self.mode, Mode::Stage { .. }) {
            self.stats.blocked_by.get_or_insert(reason);
            self.truncated = true;
        }
    }

    fn text(&mut self, file: File, limit: usize) -> io::Result<String> {
        let size = file.metadata()?.len();
        self.stats.largest_file_bytes = self.stats.largest_file_bytes.max(size);
        if size > limit as u64 {
            if let Mode::Scoped(page) = &mut self.mode {
                page.incomplete = Some("file_bytes");
            }
            self.stop_stage(if limit == MAX_RULES {
                "rules_bytes"
            } else {
                "file_bytes"
            });
            return Err(denied());
        }
        let limit = limit.min(MAX_BYTES - self.bytes);
        if size > limit as u64 {
            if let Mode::Scoped(page) = &mut self.mode {
                page.incomplete = Some("total_bytes");
                self.truncated = true;
            }
            self.stop_stage("total_bytes");
            return Err(denied());
        }
        let mut bytes = Vec::new();
        file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
        self.bytes += bytes.len();
        if bytes.len() > limit {
            self.stop_stage("input_changed");
            return Err(denied());
        }
        if bytes.contains(&0) {
            return Err(denied());
        }
        String::from_utf8(bytes).map_err(|_| denied())
    }

    fn ignored(&self, path: &str, directory: bool) -> bool {
        self.rules
            .iter()
            .rev()
            .map(|rules| rules.matched(path, directory))
            .find(|m| !m.is_none())
            .is_some_and(|m| m.is_ignore())
    }

    fn load_rules(&mut self, dir: &Directory, prefix: &str) -> io::Result<()> {
        const NAME: &str = ".gitignore";
        let path = format!("{prefix}{NAME}");
        match dir.is_dir(NAME) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Ok(false) if !self.ignored(&path, false) => {}
            _ => return Err(denied()),
        }
        if let Mode::Stage { include, .. } = &self.mode
            && (path.len() > MAX_PATH || !include(Path::new(&path)))
        {
            return Err(denied());
        }
        // Never let the matcher resolve a path or query global Git settings.
        let text = self.text(dir.file(NAME)?, MAX_RULES)?;
        let mut builder = GitignoreBuilder::new(prefix.trim_end_matches('/'));
        builder
            .case_insensitive(cfg!(windows))
            .map_err(io::Error::other)?;
        for (i, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            if i >= MAX_RULE_LINES || line.len() > MAX_PATH {
                self.stop_stage(if i >= MAX_RULE_LINES {
                    "rules_lines"
                } else {
                    "rule_length"
                });
                return Err(denied());
            }
            builder.add_line(None, line).map_err(io::Error::other)?;
        }
        self.rules.push(builder.build().map_err(io::Error::other)?);
        Ok(())
    }

    fn visit(
        &mut self,
        dir: &Directory,
        prefix: &str,
        path: Option<&str>,
        depth: usize,
    ) -> io::Result<()> {
        let previous = self.rules.len();
        self.load_rules(dir, prefix)?;
        // A scoped directory finishes with a slash. Resolve each ancestor
        // normally so all ignore rules and pinned directory checks apply.
        if let Some(path) = path.filter(|path| !path.is_empty()) {
            let (name, tail) = path
                .split_once('/')
                .map_or((path, None), |(a, b)| (a, Some(b)));
            self.entry(dir, prefix, name, tail, depth)?;
        } else {
            let mut names = vec![];
            for name in dir.names()? {
                self.entries += 1;
                if self.entries > MAX_ENTRIES || self.full() {
                    self.truncated = true;
                    break;
                }
                let name = name?;
                if allowed_name(&name)
                    && !(matches!(self.mode, Mode::Stage { .. }) && super::staging::excluded(&name))
                {
                    names.push(name);
                } else if matches!(self.mode, Mode::Stage { .. }) {
                    self.stats.filtered += 1;
                    self.stats.build_entries += usize::from(super::staging::build_name(&name));
                }
            }
            names.sort_unstable();
            for name in names {
                if self.full() {
                    break;
                }
                self.entry(dir, prefix, &name, None, depth)?;
            }
        }
        self.rules.truncate(previous);
        Ok(())
    }

    fn entry(
        &mut self,
        dir: &Directory,
        prefix: &str,
        name: &str,
        tail: Option<&str>,
        depth: usize,
    ) -> io::Result<()> {
        let path = format!("{prefix}{name}");
        let browse = matches!(
            self.mode,
            Mode::Search(_) | Mode::Stage { .. } | Mode::List(_)
        ) || (matches!(self.mode, Mode::Scoped(_)) && tail.is_none());
        let directory = match dir.is_dir(name) {
            Ok(value) if !self.ignored(&path, value) => value,
            // Only a missing final component may be created. Never translate
            // an ignored or inaccessible existing file into an absent one.
            Err(e)
                if e.kind() == io::ErrorKind::NotFound
                    && matches!(self.mode, Mode::Current(_))
                    && tail.is_none()
                    && !self.ignored(&path, false) =>
            {
                return Ok(());
            }
            _ if browse => {
                self.stats.filtered += 1;
                return Ok(());
            }
            _ => return Err(denied()),
        };
        if !browse && directory != tail.is_some() {
            return Err(denied());
        }
        self.stats.longest_path_bytes = self.stats.longest_path_bytes.max(path.len());
        self.stats.depth = self.stats.depth.max(depth + 1);
        if path.len() > MAX_PATH || (directory && depth + 1 >= MAX_DEPTH) {
            self.stop_stage(if path.len() > MAX_PATH {
                "path_bytes"
            } else {
                "depth"
            });
            if let Mode::Scoped(page) = &mut self.mode {
                page.incomplete = Some("path_or_depth");
            }
            self.truncated = true;
            return Ok(());
        }
        if self.full() {
            self.truncated = true;
            return Ok(());
        }
        if directory {
            let prefix = format!("{path}/");
            let rules = self.rules.len();
            let result = dir
                .child(name)
                .and_then(|dir| self.visit(&dir, &prefix, tail, depth + 1));
            // One folder that cannot be read must not hide the others.
            if matches!(self.mode, Mode::List(_)) {
                self.rules.truncate(rules);
                return Ok(());
            }
            return result;
        }
        if let Mode::List(files) = &mut self.mode {
            files.push(path);
            return Ok(());
        }
        if let Mode::Stage { include, .. } = &self.mode
            && !include(Path::new(&path))
        {
            self.stats.filtered += 1;
            return Ok(());
        }
        if let Mode::Image(bytes) = &mut self.mode {
            const LIMIT: u64 = 4 * 1024 * 1024;
            let file = dir.file(name)?;
            if file.metadata()?.len() > LIMIT {
                return Err(denied());
            }
            file.take(LIMIT + 1).read_to_end(bytes)?;
            if bytes.len() as u64 > LIMIT {
                return Err(denied());
            }
            return Ok(());
        }
        if let Mode::Header(out) = &mut self.mode {
            use std::io::{BufRead, BufReader};
            let file = dir.file(name)?;
            if file.metadata()?.len() > MAX_FILE as u64 {
                return Err(denied());
            }
            let mut reader = BufReader::new(file.take(16 * 1024));
            let mut line = String::new();
            while reader.read_line(&mut line)? > 0 {
                let marker = line.trim_end() == "---";
                if out.is_empty() && !marker {
                    return Err(denied());
                }
                let done = !out.is_empty() && marker;
                out.push_str(&line);
                if done && !super::staging::sensitive(out) {
                    return Ok(());
                }
                line.clear();
            }
            return Err(denied());
        }
        if let Mode::Scoped(page) = &self.mode
            && !page.query.accepts(&path)
        {
            return Ok(());
        }
        let text = match dir.file(name).and_then(|file| self.text(file, MAX_FILE)) {
            Ok(text) => text,
            Err(_) if browse => {
                self.stats.filtered += 1;
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        match &mut self.mode {
            Mode::Stage { files, .. } => {
                if !super::staging::sensitive(&text) {
                    files.push((path.into(), text.into_bytes()));
                } else {
                    self.stats.filtered += 1;
                }
                return Ok(());
            }
            Mode::Scoped(page) => {
                page.collect(&path, &text);
                return Ok(());
            }
            Mode::Source(source) => {
                **source = Some(text);
                return Ok(());
            }
            Mode::Current(bytes) => {
                if super::staging::sensitive(&text) {
                    return Err(denied());
                }
                **bytes = Some(text.into_bytes());
                return Ok(());
            }
            _ => {}
        }
        for (index, line) in text.lines().enumerate() {
            if let Mode::Search(query) = self.mode {
                if !line.contains(query) {
                    continue;
                }
                self.output.push_str(&path);
                self.output.push(':');
            }
            self.output.push_str(&format!("{}: {line}\n", index + 1));
            if self.full() {
                break;
            }
        }
        if let Mode::Read(Some((observe, call_id))) = self.mode {
            observe(super::Observation {
                path: &path,
                bytes: text.as_bytes(),
                call_id,
                rendered: (!self.truncated).then_some((&self.output, 0..text.len())),
            });
        }
        Ok(())
    }
}

#[test]
fn scoped_scan_reports_why_a_partial_traversal_stopped() -> Result<(), Box<dyn std::error::Error>> {
    let query = super::scoped::Query::parse(r#"{"query":"none","context":0}"#)?;
    for reason in ["time", "entry_count", "total_bytes"] {
        let mut scan = Scan::new(Mode::Scoped(super::scoped::Page::new(&query)));
        match reason {
            "time" => scan.start -= MAX_TIME,
            "entry_count" => scan.entries = MAX_ENTRIES + 1,
            _ => scan.bytes = MAX_BYTES,
        }
        assert!(scan.full());
        let Mode::Scoped(page) = scan.mode else {
            return Err("mode".into());
        };
        let output = page.finish()?;
        let header: serde_json::Value = serde_json::from_str(&output)?;
        assert_eq!(header["status"], "incomplete");
        assert_eq!(header["scan_limit"], reason);
        assert!(header["next_cursor"].is_null());
    }
    Ok(())
}

#[test]
fn preflight_reports_the_first_exhausted_scan_budget() {
    for reason in ["time", "entry_count", "total_bytes"] {
        let mut files = Vec::new();
        let mut scan = Scan::new(Mode::Stage {
            include: &|_| true,
            files: &mut files,
        });
        match reason {
            "time" => scan.start -= MAX_TIME,
            "entry_count" => scan.entries = MAX_ENTRIES + 1,
            _ => scan.bytes = MAX_BYTES,
        }
        assert!(scan.full());
        assert_eq!(scan.stats.blocked_by, Some(reason));
    }
}
