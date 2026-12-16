//! Workspace persistence (one JSON file per item, no secrets) and the local
//! SQLite database for history and UI state. Formats:
//! `docs/architecture/DATABASE_SCHEMA.md`.
//!
//! This crate never sees secret values except to mask them in history
//! ([`LocalDb::insert_http`]).

mod files;
mod local_db;
mod paths;
mod redact;
mod workspace;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

pub use files::{read_json, slug, write_atomic, write_json};
pub use local_db::{HttpExchange, HttpHistoryRow, LocalDb, PREVIEW_LIMIT};
pub use paths::AppPaths;
pub use redact::{MASK, Redactor};
pub use workspace::*;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{path}: {message}")]
    Json { path: PathBuf, message: String },
    #[error("{0} already exists")]
    AlreadyExists(PathBuf),
    #[error("{0} is not a Backforge collection or folder")]
    NotAContainer(PathBuf),
    #[error("local database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("local database schema version {0} is newer than this app supports")]
    SchemaTooNew(usize),
    #[error("cannot determine the app data directory")]
    NoAppDir,
}

impl Error {
    pub(crate) fn io(path: &Path, source: std::io::Error) -> Self {
        Self::Io {
            path: path.to_owned(),
            source,
        }
    }
}
