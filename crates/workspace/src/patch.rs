use crate::{Error, Result, Snapshot, Workspace};
use std::path::Path;

const MAX_BYTES: usize = 1024 * 1024;
const MAX_LINES: usize = 16_384;
const MAX_LINE_BYTES: usize = 16 * 1024;
const MAX_PATH_BYTES: usize = 4096;

/// Counts cover the complete patch. The page includes context but no headers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchPage {
    pub added: usize,
    pub removed: usize,
    pub total: usize,
    pub rows: Vec<PatchRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchRow {
    /// Old line number for deletions, new line number otherwise.
    pub n: Option<u32>,
    pub sign: char,
    pub text: String,
}

impl Workspace {
    fn checked_versions(
        &self,
        before: Snapshot,
        after: Snapshot,
        relative: &Path,
        permitted: impl Fn(&Path, &[u8]) -> bool,
    ) -> Result<[Option<git2::Blob<'_>>; 2]> {
        if relative.as_os_str().len() > MAX_PATH_BYTES {
            return Err(Error::Invalid);
        }
        let versions = self.patch_blobs(before, after, relative, MAX_BYTES)?;
        if versions.iter().all(Option::is_none) {
            return Err(Error::Missing);
        }
        for blob in versions.iter().flatten() {
            let bytes = blob.content();
            let text = std::str::from_utf8(bytes).map_err(|_| Error::Rejected)?;
            if bytes.contains(&0)
                || text
                    .lines()
                    .enumerate()
                    .any(|(i, line)| i >= MAX_LINES || line.len() > MAX_LINE_BYTES)
                || !permitted(relative, bytes)
            {
                return Err(Error::Rejected);
            }
        }
        Ok(versions)
    }

    /// Return the line count and a slice of one saved file. Both versions
    /// must pass the same checks as the patch, even if this side is absent.
    pub fn source_page(
        &self,
        version: Snapshot,
        other: Snapshot,
        relative: &Path,
        offset: usize,
        limit: usize,
        permitted: impl Fn(&Path, &[u8]) -> bool,
    ) -> Result<(usize, Vec<String>)> {
        let [selected, _] = self.checked_versions(version, other, relative, permitted)?;
        let Some(blob) = selected else {
            return Ok((0, Vec::new()));
        };
        let text = std::str::from_utf8(blob.content()).map_err(|_| Error::Rejected)?;
        let lines = text.lines();
        let total = lines.clone().count();
        let rows = lines.skip(offset).take(limit).map(str::to_owned).collect();
        Ok((total, rows))
    }

    /// Compare two saved versions with three lines of context. Check the entire
    /// content of each present file before returning even a counts-only page
    /// (limit zero). An offset past the end returns an empty page.
    pub fn patch_page(
        &self,
        before: Snapshot,
        after: Snapshot,
        relative: &Path,
        offset: usize,
        limit: usize,
        permitted: impl Fn(&Path, &[u8]) -> bool,
    ) -> Result<PatchPage> {
        let versions = self.checked_versions(before, after, relative, permitted)?;
        let [old, new] = versions
            .each_ref()
            .map(|v| v.as_ref().map_or(&[][..], git2::Blob::content));
        let patch = git2::Patch::from_buffers(old, None, new, None, None)?;
        let mut page = PatchPage {
            added: 0,
            removed: 0,
            total: 0,
            rows: Vec::new(),
        };
        for hunk in 0..patch.num_hunks() {
            for i in 0..patch.num_lines_in_hunk(hunk)? {
                let line = patch.line_in_hunk(hunk, i)?;
                let sign = line.origin();
                match sign {
                    '+' => page.added += 1,
                    '-' => page.removed += 1,
                    ' ' => {}
                    // Git's no-newline-at-EOF markers are not source lines.
                    _ => continue,
                }
                if page.total >= offset && page.rows.len() < limit {
                    let text = std::str::from_utf8(line.content()).map_err(|_| Error::Rejected)?;
                    let text = text
                        .strip_suffix("\r\n")
                        .or_else(|| text.strip_suffix('\n'))
                        .unwrap_or(text);
                    page.rows.push(PatchRow {
                        n: line.new_lineno().or_else(|| line.old_lineno()),
                        sign,
                        text: text.to_owned(),
                    });
                }
                page.total += 1;
            }
        }
        Ok(page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::BTreeMap, fs, path::PathBuf};

    fn allow(_: &Path, _: &[u8]) -> bool {
        true
    }

    fn files(root: &Path) -> Result<BTreeMap<PathBuf, Vec<u8>>> {
        let mut files = BTreeMap::new();
        let mut dirs = vec![root.to_owned()];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(dir)? {
                let path = entry?.path();
                if path.is_dir() {
                    dirs.push(path);
                } else {
                    files.insert(path.clone(), fs::read(path)?);
                }
            }
        }
        Ok(files)
    }

    #[test]
    fn opens_only_an_existing_matching_shadow_without_writing() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let project = dir.path().join("project");
        let other = dir.path().join("other");
        let shadow = dir.path().join("shadow");
        fs::create_dir(&project)?;
        fs::create_dir(&other)?;
        assert!(matches!(
            Workspace::open_existing(&project, &shadow),
            Err(Error::Missing)
        ));
        assert!(!shadow.exists());
        assert!(Workspace::open_existing(&project, &project.join("inside")).is_err());
        assert!(!project.join("inside").exists());

        let mut ws = Workspace::open(&project, &shadow)?;
        let empty = ws.snapshot()?;
        fs::write(project.join("file"), "saved")?;
        let saved = ws.snapshot()?;
        drop(ws);
        fs::write(project.join("file"), "uncommitted")?;
        fs::write(project.join(".gitignore"), [0xff])?;
        let original = files(dir.path())?;
        assert!(matches!(
            Workspace::open_existing(&other, &shadow),
            Err(Error::Invalid)
        ));
        let reader = Workspace::open_existing(&project, &shadow)?;
        let page = reader.patch_page(empty, saved, Path::new("file"), 0, 1, allow)?;
        assert_eq!(page.rows, [row(1, '+', "saved")]);
        drop(reader);
        assert_eq!(original, files(dir.path())?);
        Ok(())
    }

    fn row(n: u32, sign: char, text: &str) -> PatchRow {
        PatchRow {
            n: Some(n),
            sign,
            text: text.to_owned(),
        }
    }

    #[test]
    fn pages_large_additions_replacements_and_deletions_without_raising_run_limits() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let project = dir.path().join("project");
        fs::create_dir(&project)?;
        let mut ws = Workspace::open(&project, &dir.path().join("shadow"))?;
        let file = Path::new("code");
        let empty = ws.snapshot()?;
        fs::write(project.join(file), "old\n".repeat(5000))?;
        let a = ws.snapshot()?;
        fs::write(project.join(file), "new\n".repeat(5000))?;
        let b = ws.snapshot()?;
        assert_eq!(ws.line_stats(a, b, file)?, None);
        let add = ws.patch_page(empty, a, file, 4999, 5, allow)?;
        assert_eq!((add.added, add.removed, add.total), (5000, 0, 5000));
        assert_eq!(add.rows, [row(5000, '+', "old")]);
        let metadata = ws.patch_page(a, b, file, 0, 0, allow)?;
        assert_eq!(
            (metadata.added, metadata.removed, metadata.total),
            (5000, 5000, 10000)
        );
        assert!(metadata.rows.is_empty());
        let middle = ws.patch_page(a, b, file, 4999, 2, allow)?;
        assert_eq!(middle.rows, [row(5000, '-', "old"), row(1, '+', "new")]);
        let end = ws.patch_page(a, b, file, 9999, usize::MAX, allow)?;
        assert_eq!(end.rows, [row(5000, '+', "new")]);
        assert!(
            ws.patch_page(a, b, file, usize::MAX, 1, allow)?
                .rows
                .is_empty()
        );
        let delete = ws.patch_page(a, empty, file, 4999, 2, allow)?;
        assert_eq!(
            (delete.added, delete.removed, delete.total),
            (0, 5000, 5000)
        );
        assert_eq!(delete.rows, [row(5000, '-', "old")]);
        Ok(())
    }

    #[test]
    fn retains_context_and_source_numbers_across_hunks_without_eof_markers() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let project = dir.path().join("project");
        fs::create_dir_all(project.join("src"))?;
        let mut ws = Workspace::open(&project, &dir.path().join("shadow"))?;
        let file = Path::new("src/text");
        let common = "文\r\n\r\n3\n4\n5\n6\n7\n8\n9\n10\n";
        fs::write(project.join(file), format!("old\r\n{common}tail"))?;
        let a = ws.snapshot()?;
        fs::write(project.join(file), format!("new\nextra\n{common}end"))?;
        let b = ws.snapshot()?;
        let page = ws.patch_page(a, b, file, 0, 50, allow)?;
        assert_eq!((page.added, page.removed, page.total), (3, 2, 11));
        assert_eq!(
            page.rows,
            [
                row(1, '-', "old"),
                row(1, '+', "new"),
                row(2, '+', "extra"),
                row(3, ' ', "文"),
                row(4, ' ', ""),
                row(5, ' ', "3"),
                row(10, ' ', "8"),
                row(11, ' ', "9"),
                row(12, ' ', "10"),
                row(12, '-', "tail"),
                row(13, '+', "end"),
            ]
        );
        let partial = ws.patch_page(a, b, file, 5, 2, allow)?;
        assert_eq!(partial.rows, page.rows[5..7]);
        assert_eq!(ws.patch_page(a, a, file, 0, 5, allow)?.total, 0);
        Ok(())
    }

    #[test]
    fn source_pages_use_saved_lines_and_check_the_opposite_side() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let project = dir.path().join("project");
        fs::create_dir(&project)?;
        let mut ws = Workspace::open(&project, &dir.path().join("shadow"))?;
        let file = Path::new("code");
        let empty = ws.snapshot()?;
        fs::write(project.join(file), "first\r\n\r\nlast")?;
        let a = ws.snapshot()?;
        fs::write(project.join(file), "changed\n")?;
        let b = ws.snapshot()?;
        assert_eq!(ws.source_page(empty, a, file, 0, 1, allow)?, (0, vec![]));
        assert_eq!(
            ws.source_page(a, b, file, 1, 3, allow)?,
            (3, vec![String::new(), "last".into()])
        );
        assert_eq!(
            ws.source_page(b, a, file, usize::MAX, 1, allow)?,
            (1, vec![])
        );
        for version in [a, empty] {
            assert!(matches!(
                ws.source_page(version, b, file, 0, 1, |_, bytes| bytes != b"changed\n"),
                Err(Error::Rejected)
            ));
        }
        Ok(())
    }

    #[test]
    fn both_complete_blobs_must_pass_policy_even_for_metadata() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let project = dir.path().join("project");
        fs::create_dir(&project)?;
        let mut ws = Workspace::open(&project, &dir.path().join("shadow"))?;
        let file = Path::new("code");
        fs::write(project.join(file), "first\nold\n")?;
        let a = ws.snapshot()?;
        fs::write(project.join(file), "first\nnew\n")?;
        let b = ws.snapshot()?;
        for limit in [0, 1] {
            for blocked in ["first\nold\n", "first\nnew\n"] {
                assert!(matches!(
                    ws.patch_page(a, b, file, 0, limit, |path, bytes| {
                        assert_eq!(path, file);
                        bytes != blocked.as_bytes()
                    }),
                    Err(Error::Rejected)
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn a_missing_subtree_object_cannot_turn_an_edit_into_an_addition() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let project = dir.path().join("project");
        let shadow = dir.path().join("shadow");
        fs::create_dir_all(project.join("src"))?;
        let mut ws = Workspace::open(&project, &shadow)?;
        let file = Path::new("src/code");
        fs::write(project.join(file), "old\n")?;
        let a = ws.snapshot()?;
        fs::write(project.join(file), "new\n")?;
        let b = ws.snapshot()?;
        let subtree = ws
            .repo
            .find_commit(a.0)?
            .tree()?
            .get_path(Path::new("src"))?
            .id()
            .to_string();
        drop(ws);
        fs::remove_file(
            shadow
                .join("objects")
                .join(&subtree[..2])
                .join(&subtree[2..]),
        )?;
        let reader = Workspace::open_existing(&project, &shadow)?;
        assert!(matches!(
            reader.patch_page(a, b, file, 0, 1, allow),
            Err(Error::Git(_))
        ));
        assert!(matches!(reader.line_stats(a, b, file), Err(Error::Git(_))));
        Ok(())
    }

    #[test]
    fn distinguishes_absent_unsafe_and_unsupported_from_a_missing_object() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let project = dir.path().join("project");
        fs::create_dir(&project)?;
        let mut ws = Workspace::open(&project, &dir.path().join("shadow"))?;
        let a = ws.snapshot()?;
        fs::write(project.join("binary"), [b'a', 0])?;
        fs::write(project.join("invalid"), [0xff])?;
        fs::write(project.join("many"), "\n".repeat(16_385))?;
        fs::write(project.join("wide"), "a".repeat(16_385))?;
        fs::write(
            project.join("large"),
            format!("{}\n", "a".repeat(1024)).repeat(1024),
        )?;
        fs::create_dir(project.join("dir"))?;
        fs::write(project.join("dir/file"), "")?;
        let b = ws.snapshot()?;
        for file in ["binary", "invalid", "many", "wide", "large", "dir"] {
            assert!(matches!(
                ws.patch_page(a, b, Path::new(file), 0, 0, allow),
                Err(Error::Rejected)
            ));
        }
        for file in ["../binary", ".env", "dir/.git/config", "/absolute"] {
            assert!(matches!(
                ws.patch_page(a, b, Path::new(file), 0, 1, allow),
                Err(Error::Invalid)
            ));
        }
        let file = Path::new("dir/file");
        assert_eq!(ws.patch_page(a, b, file, 0, 1, allow)?.total, 0);
        assert!(matches!(
            ws.patch_page(a, a, file, 0, 1, allow),
            Err(Error::Missing)
        ));
        assert!(matches!(
            ws.patch_page("0".repeat(40).parse()?, b, file, 0, 1, allow),
            Err(Error::Git(_))
        ));
        Ok(())
    }
}
