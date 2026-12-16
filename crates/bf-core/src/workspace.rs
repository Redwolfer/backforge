//! Workspace, collection, folder, environment, and globals files, see
//! `docs/architecture/DATABASE_SCHEMA.md`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::FORMAT_VERSION;
use crate::id::Id;
use crate::request::Auth;
use crate::vars::Variable;

fn format_v1() -> u32 {
    FORMAT_VERSION
}

/// A file was written by a newer Backforge than this one.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("file format version {found} is newer than supported version {supported}")]
pub struct FormatTooNew {
    pub found: u32,
    pub supported: u32,
}

/// Rejects files from a newer format version.
pub fn check_format_version(found: u32) -> Result<(), FormatTooNew> {
    if found > FORMAT_VERSION {
        Err(FormatTooNew {
            found,
            supported: FORMAT_VERSION,
        })
    } else {
        Ok(())
    }
}

/// `backforge.workspace.json` at the root of a workspace folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFile {
    #[serde(default = "format_v1")]
    pub format_version: u32,
    pub id: Id,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_environment: Option<Id>,
}

impl WorkspaceFile {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            format_version: FORMAT_VERSION,
            id: Id::new(),
            name: name.into(),
            default_environment: None,
        }
    }
}

/// `_collection.json` (collection root) and `_folder.json` (folder) share
/// one shape. `order` lists child ids (requests and folders) for display.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Container {
    #[serde(default = "format_v1")]
    pub format_version: u32,
    pub id: Id,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default)]
    pub auth: Auth,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<Variable>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<Id>,
}

impl Container {
    /// A new container. A collection root gets `Auth::None` (nothing to
    /// inherit from); a folder gets `Auth::Inherit`.
    pub fn new(name: impl Into<String>, is_collection: bool) -> Self {
        Self {
            format_version: FORMAT_VERSION,
            id: Id::new(),
            name: name.into(),
            description: String::new(),
            auth: if is_collection {
                Auth::None
            } else {
                Auth::Inherit
            },
            variables: Vec::new(),
            order: Vec::new(),
        }
    }
}

/// `environments/<name>.environment.json`. Holds HTTP variables and DB
/// connection aliases (bridge design, Phase 3).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Environment {
    #[serde(default = "format_v1")]
    pub format_version: u32,
    pub id: Id,
    pub name: String,
    #[serde(default)]
    pub production: bool,
    #[serde(default)]
    pub variables: Vec<Variable>,
    /// Connection alias (for example `main`) to connection id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub connections: BTreeMap<String, Id>,
}

impl Environment {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            format_version: FORMAT_VERSION,
            id: Id::new(),
            name: name.into(),
            production: false,
            variables: Vec::new(),
            connections: BTreeMap::new(),
        }
    }
}

/// `globals.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Globals {
    #[serde(default = "format_v1")]
    pub format_version: u32,
    #[serde(default)]
    pub variables: Vec<Variable>,
}
