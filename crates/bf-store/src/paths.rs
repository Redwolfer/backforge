//! Per-machine app data locations (`docs/architecture/DATABASE_SCHEMA.md`
//! section 2). Never inside a workspace folder.

use std::path::{Path, PathBuf};

use crate::Error;

/// Files and folders in the app data directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppPaths {
    pub root: PathBuf,
}

impl AppPaths {
    /// The OS default: on Windows `%LOCALAPPDATA%\Backforge\data`.
    pub fn os_default() -> Result<Self, Error> {
        let dirs = directories::ProjectDirs::from("", "", "Backforge").ok_or(Error::NoAppDir)?;
        Ok(Self::at(dirs.data_local_dir()))
    }

    /// A custom root (tests, portable mode).
    pub fn at(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
        }
    }

    pub fn vault(&self) -> PathBuf {
        self.root.join("vault.bfv")
    }

    pub fn local_db(&self) -> PathBuf {
        self.root.join("local.sqlite")
    }

    pub fn settings(&self) -> PathBuf {
        self.root.join("settings.json")
    }

    /// Response bodies spilled past the preview cap.
    pub fn tmp(&self) -> PathBuf {
        self.root.join("tmp")
    }

    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }
}
