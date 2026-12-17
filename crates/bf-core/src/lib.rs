//! Domain types shared by every Backforge crate: workspace, collections,
//! requests, environments, variable resolution.
//!
//! No I/O and no async here. See `docs/architecture/ARCHITECTURE.md` and
//! `docs/architecture/DATABASE_SCHEMA.md`.

pub mod curl;
pub mod id;
pub mod request;
pub mod resolve;
pub mod vars;
pub mod workspace;

#[cfg(test)]
mod tests;

/// Current version of every workspace file format.
pub const FORMAT_VERSION: u32 = 1;

pub use curl::{CurlError, CurlImport, parse_curl};
pub use id::{Id, SecretId};
pub use request::{
    ApiKeyLocation, Auth, Body, FormPart, FormRow, KeyValue, RawLanguage, Request, SecretValue,
    Settings,
};
pub use resolve::{
    ResolvedAuth, ResolvedBody, ResolvedFormPart, ResolvedFormRow, ResolvedRequest, effective_auth,
    resolve_request,
};
pub use vars::{
    NoSecrets, Resolution, ResolveError, Scope, SecretSource, VarValue, Variable, VariableSet,
    resolve,
};
pub use workspace::{
    Container, Environment, FormatTooNew, Globals, WorkspaceFile, check_format_version,
};
