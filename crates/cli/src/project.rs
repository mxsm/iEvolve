//! Finds the project that a command works on.

use crate::args::usage;
use ievolve_runtime::CloudAccess;
use std::{
    env,
    error::Error,
    path::{Path, PathBuf},
};

pub(super) struct Project {
    pub root: PathBuf,
    folder: PathBuf,
}

impl Project {
    /// Use the current directory, or an ancestor named with `--project`.
    pub(super) fn find(ancestor: Option<&Path>) -> Result<Self, Box<dyn Error>> {
        let current = env::current_dir()?.canonicalize()?;
        let root = match ancestor {
            None => current.clone(),
            Some(path) => path
                .canonicalize()
                .map_err(|error| usage(format!("Cannot open --project {path:?}: {error}")))?,
        };
        let folder = current
            .strip_prefix(&root)
            .map_err(|_| {
                usage("--project must name the current directory or an ancestor (invalid_project_folder)")
            })?
            .to_owned();
        Ok(Self { root, folder })
    }

    /// Open the project from the current folder inside it.
    pub(super) fn client(&self) -> Result<CloudAccess, Box<dyn Error>> {
        Ok(CloudAccess::system()?.in_folder(self.folder.clone()))
    }
}
