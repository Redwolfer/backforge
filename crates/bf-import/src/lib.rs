//! Importers into the Backforge model. No I/O: callers pass file contents
//! and write the result through `bf-store`.
//!
//! Postman (`docs/research/postman-formats.md`,
//! `docs/research/postman-request-model.md`): collections v2.0 and v2.1,
//! environment and globals exports. Credentials stay plain text in the
//! result; the caller moves them into the vault before anything is saved
//! ([`ImportedCollection::auth_secrets_mut`],
//! [`ImportedEnvironment::secret_rows`]).

mod postman;

#[cfg(test)]
mod tests;

pub use postman::{
    ImportedCollection, ImportedEnvironment, ImportedFolder, ImportedNode, PostmanFile,
    parse_postman,
};

/// Messages never contain values from the file (they may be secrets).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ImportError {
    #[error("the file is not valid JSON: {0}")]
    Json(String),
    #[error("not a Postman collection, environment, or globals export")]
    NotPostman,
    #[error("Postman collection format {0} is not supported (export as v2.1)")]
    UnsupportedVersion(String),
}
