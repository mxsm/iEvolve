mod target;

use std::{fs, io::Write, path::Path};

use crate::{ChangeKind, Error, Result, Snapshot, Workspace, scan};
use target::Target;
pub(super) use target::open_root;

impl Workspace {
    /// Read only the two recorded trees. Capture already applied the ignore
    /// rules in force at each checkpoint, so never consult the working tree.
    #[cfg(feature = "learning")]
    pub fn task_files(
        &self,
        before: Snapshot,
        after: Snapshot,
        permitted: impl Fn(&Path, &[u8]) -> bool,
    ) -> Result<crate::review::CommitFiles> {
        let before = self.repo.find_commit(before.0)?.tree()?;
        let after = self.repo.find_commit(after.0)?.tree()?;
        crate::review::evaluation::pair(&self.repo, &before, &after, |path, bytes| {
            Ok(permitted(path, bytes))
        })
    }

    /// The same bytes can occur at multiple points in the shadow history.
    pub fn same_tree(&self, a: Snapshot, b: Snapshot) -> Result<bool> {
        Ok(self.repo.find_commit(a.0)?.tree_id() == self.repo.find_commit(b.0)?.tree_id())
    }

    fn validate_path(&self, relative: &Path) -> Result<()> {
        if !scan::valid_path(relative)
            || relative
                .iter()
                .any(|name| name.eq_ignore_ascii_case(".gitignore"))
        {
            return Err(Error::Invalid);
        }
        if scan::ignored(&self.project, relative)? {
            return Err(Error::Ignored);
        }
        Ok(())
    }

    /// A missing expectation authorizes creation only. Recheck after staging
    /// the replacement, with the directory pinned until publication.
    pub fn replace(&self, relative: &Path, expected: Option<&[u8]>, content: &[u8]) -> Result<()> {
        self.publish(relative, expected, content, None)
    }

    fn publish(
        &self,
        relative: &Path,
        expected: Option<&[u8]>,
        content: &[u8],
        executable: Option<bool>,
    ) -> Result<()> {
        self.check_root()?;
        self.validate_path(relative)?;
        let target = Target::open(self, relative, expected.is_none())?;
        let existing = target.check(expected)?;
        let mut temp = tempfile::NamedTempFile::new_in(target.parent()?)?;
        temp.write_all(content)?;
        #[cfg(unix)]
        if let Some(ref old) = existing {
            use std::os::unix::fs::PermissionsExt;
            let mode = old.metadata()?.permissions().mode() & 0o777;
            temp.as_file()
                .set_permissions(fs::Permissions::from_mode(mode))?;
        }
        if let Some(executable) = executable {
            crate::set_executable(temp.path(), executable)?;
        }
        temp.as_file().sync_all()?;
        self.validate_path(relative)?;
        target.publish(temp, existing, expected)
    }

    fn saved(&self, snapshot: Snapshot, relative: &Path) -> Result<(git2::Blob<'_>, bool)> {
        let entry = self
            .repo
            .find_commit(snapshot.0)?
            .tree()?
            .get_path(relative)?;
        match entry.filemode_raw() {
            mode @ (0o100644 | 0o100755) => {
                Ok((self.repo.find_blob(entry.id())?, mode == 0o100755))
            }
            _ => Err(Error::Invalid),
        }
    }

    /// The content of a file in a snapshot, if the snapshot has it.
    pub fn read(&self, snapshot: Snapshot, relative: &Path) -> Result<Option<Vec<u8>>> {
        match self.saved(snapshot, relative) {
            Ok((blob, _)) => Ok(Some(blob.content().to_vec())),
            Err(Error::Git(e)) if e.code() == git2::ErrorCode::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Whether snapshots leave out this file now.
    pub fn ignores(&self, relative: &Path) -> Result<bool> {
        Ok(!scan::valid_path(relative) || scan::ignored(&self.project, relative)?)
    }

    /// A unified diff for a reader. It does not touch any repository.
    pub fn patch(relative: &Path, before: &str, after: &str) -> Result<String> {
        let mut patch = git2::Patch::from_buffers(
            before.as_bytes(),
            Some(relative),
            after.as_bytes(),
            Some(relative),
            None,
        )?;
        let text = String::from_utf8_lossy(&patch.to_buf()?).into_owned();
        // Leave out the lines with object numbers.
        Ok(match text.find("--- ") {
            Some(start) => text[start..].into(),
            None => String::new(),
        })
    }

    /// Restore only the files changed since the checkpoint. Stop writers
    /// first. Undo refuses a diverged tree and never rewrites shadow history.
    pub fn undo(&mut self, before: Snapshot, expected_current: Snapshot) -> Result<()> {
        let current = self.snapshot()?;
        if !self.same_tree(current, expected_current)? {
            return Err(Error::Changed);
        }
        let changes = self.diff(before, expected_current)?;
        // Check every path and object before applying the first change.
        for change in &changes {
            let relative = &change.path;
            self.validate_path(relative)?;
            if change.kind != ChangeKind::Added {
                self.saved(before, relative)?;
            }
            if change.kind != ChangeKind::Deleted {
                let (old, _) = self.saved(expected_current, relative)?;
                Target::open(self, relative, false)?.check(Some(old.content()))?;
            } else if self.project.join(relative).try_exists()? {
                return Err(Error::Changed);
            }
        }
        let mut archive = None;
        for change in changes {
            let relative = &change.path;
            let old = match change.kind {
                ChangeKind::Deleted => None,
                _ => Some(self.saved(expected_current, relative)?.0),
            };
            if change.kind == ChangeKind::Added {
                if archive.is_none() {
                    archive = Some(target::private_dir(&self.shadow)?.keep());
                }
                let to = archive.as_ref().ok_or(Error::Invalid)?.join(relative);
                fs::create_dir_all(to.parent().ok_or(Error::Invalid)?)?;
                self.validate_path(relative)?;
                Target::open(self, relative, false)?
                    .archive(old.ok_or(Error::Invalid)?.content(), &to)?;
            } else {
                let (original, executable) = self.saved(before, relative)?;
                self.publish(
                    relative,
                    old.as_ref().map(|b| b.content()),
                    original.content(),
                    Some(executable),
                )?;
            }
        }
        let restored = self.snapshot()?;
        if !self.same_tree(restored, before)? {
            return Err(Error::Changed);
        }
        Ok(())
    }
}
