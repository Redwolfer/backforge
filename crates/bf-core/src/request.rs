//! The request file model (`*.request.json`), see
//! `docs/architecture/DATABASE_SCHEMA.md`.

use serde::{Deserialize, Serialize};

use crate::FORMAT_VERSION;
use crate::id::{Id, SecretId};

fn yes() -> bool {
    true
}

fn format_v1() -> u32 {
    FORMAT_VERSION
}

/// A row that can be switched off without being deleted (query, header,
/// path variable, urlencoded field).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyValue {
    pub key: String,
    #[serde(default)]
    pub value: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

impl KeyValue {
    pub fn new(key: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            value: value.into(),
            enabled: true,
            description: String::new(),
        }
    }

    pub fn disabled(mut self) -> Self {
        self.enabled = false;
        self
    }
}

/// A field that holds either text (which may contain `{{variables}}`) or a
/// reference to a vault secret. Serialized as a string or `{"secret": "<id>"}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SecretValue {
    Ref { secret: SecretId },
    Plain(String),
}

impl Default for SecretValue {
    fn default() -> Self {
        Self::Plain(String::new())
    }
}

/// Where an API key is sent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ApiKeyLocation {
    #[default]
    Header,
    Query,
}

/// Request, folder, or collection auth. `Inherit` defers to the nearest
/// parent; `None` stops inheritance.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Auth {
    #[default]
    Inherit,
    None,
    Basic {
        username: String,
        password: SecretValue,
    },
    Bearer {
        token: SecretValue,
    },
    ApiKey {
        key: String,
        value: SecretValue,
        #[serde(rename = "in", default)]
        location: ApiKeyLocation,
    },
}

/// Language of a raw body; decides the default `Content-Type`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RawLanguage {
    Json,
    Xml,
    #[default]
    Text,
    Html,
    Javascript,
}

impl RawLanguage {
    pub fn content_type(self) -> &'static str {
        match self {
            Self::Json => "application/json",
            Self::Xml => "application/xml",
            Self::Text => "text/plain",
            Self::Html => "text/html",
            Self::Javascript => "application/javascript",
        }
    }
}

/// One part of a multipart form body.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FormPart {
    Text {
        #[serde(default)]
        value: String,
    },
    /// Path to a file, absolute or relative to the workspace folder.
    File {
        #[serde(default)]
        file: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormRow {
    pub key: String,
    #[serde(flatten)]
    pub part: FormPart,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
}

/// Request body, tagged by `mode`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "mode",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Body {
    #[default]
    None,
    Raw {
        #[serde(default)]
        language: RawLanguage,
        #[serde(default)]
        raw: String,
    },
    Urlencoded {
        #[serde(default)]
        rows: Vec<KeyValue>,
    },
    FormData {
        #[serde(default)]
        rows: Vec<FormRow>,
    },
    /// Whole body from one file.
    Binary {
        #[serde(default)]
        file: Option<String>,
    },
}

/// Per-request send options.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub follow_redirects: bool,
    pub verify_tls: bool,
    pub timeout_ms: u64,
    /// Add automatic headers (`accept`, `accept-encoding`, `content-type`).
    pub auto_headers: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            follow_redirects: true,
            verify_tls: true,
            timeout_ms: 30_000,
            auto_headers: true,
        }
    }
}

/// A saved request. `url` holds scheme, host, and path (with `:pathVars` and
/// `{{variables}}`); query parameters live in `query`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    #[serde(default = "format_v1")]
    pub format_version: u32,
    pub id: Id,
    pub name: String,
    #[serde(default = "default_method")]
    pub method: String,
    #[serde(default)]
    pub url: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path_variables: Vec<KeyValue>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub query: Vec<KeyValue>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<KeyValue>,
    #[serde(default)]
    pub body: Body,
    #[serde(default)]
    pub auth: Auth,
    #[serde(default)]
    pub settings: Settings,
    /// DB checks (Phase 3, `docs/research/bridge-design.md`). Kept verbatim.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<serde_json::Value>,
    /// Assertions (Phase 3). Kept verbatim.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assertions: Vec<serde_json::Value>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Unknown fields from imports, written back on export.
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub extensions: serde_json::Map<String, serde_json::Value>,
}

fn default_method() -> String {
    "GET".to_owned()
}

impl Request {
    /// A new empty GET request.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            format_version: FORMAT_VERSION,
            id: Id::new(),
            name: name.into(),
            method: default_method(),
            url: String::new(),
            path_variables: Vec::new(),
            query: Vec::new(),
            headers: Vec::new(),
            body: Body::None,
            auth: Auth::Inherit,
            settings: Settings::default(),
            checks: Vec::new(),
            assertions: Vec::new(),
            description: String::new(),
            extensions: serde_json::Map::new(),
        }
    }
}
