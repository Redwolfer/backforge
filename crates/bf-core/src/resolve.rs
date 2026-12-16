//! Turns a saved [`Request`] into a [`ResolvedRequest`]: variables replaced,
//! secrets inserted, auth inheritance applied, disabled rows dropped.
//!
//! URL encoding and header construction happen later in `bf-http`.

use std::fmt;

use zeroize::{Zeroize, Zeroizing};

use crate::request::{ApiKeyLocation, Auth, Body, FormPart, Request, SecretValue, Settings};
use crate::vars::{ResolveError, SecretSource, VariableSet, resolve};

static NO_AUTH: Auth = Auth::None;

/// The auth that applies: the request's own unless it is `Inherit`, then
/// each parent from the nearest folder up to the collection. If everything
/// inherits, no auth.
pub fn effective_auth<'a>(request: &'a Auth, parents_nearest_first: &[&'a Auth]) -> &'a Auth {
    std::iter::once(request)
        .chain(parents_nearest_first.iter().copied())
        .find(|a| !matches!(a, Auth::Inherit))
        .unwrap_or(&NO_AUTH)
}

/// Auth with every value resolved. Secret fields are wiped from memory when
/// dropped.
#[derive(Clone, PartialEq, Eq)]
pub enum ResolvedAuth {
    None,
    Basic {
        username: String,
        password: Zeroizing<String>,
    },
    Bearer {
        token: Zeroizing<String>,
    },
    ApiKey {
        key: String,
        value: Zeroizing<String>,
        location: ApiKeyLocation,
    },
}

#[derive(Clone, PartialEq, Eq)]
pub enum ResolvedFormPart {
    Text(String),
    File(Option<String>),
}

#[derive(Clone, PartialEq, Eq)]
pub struct ResolvedFormRow {
    pub key: String,
    pub part: ResolvedFormPart,
    pub content_type: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub enum ResolvedBody {
    None,
    Raw {
        content_type: &'static str,
        text: String,
    },
    Urlencoded(Vec<(String, String)>),
    FormData(Vec<ResolvedFormRow>),
    Binary(Option<String>),
}

/// A request ready to send. `Debug` prints no values, because any of them
/// may contain a secret. Auth secrets are `Zeroizing`; the other values are
/// plain `String`s that `bf-http` wipes right after building the wire
/// request (see [`ResolvedRequest`]'s `Zeroize` impl).
#[derive(Clone, PartialEq, Eq)]
pub struct ResolvedRequest {
    pub method: String,
    /// Scheme, host, and path with path variables substituted; no query.
    pub url: String,
    pub query: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    pub body: ResolvedBody,
    pub auth: ResolvedAuth,
    pub settings: Settings,
    /// Variable names that had no value, in order of first use.
    pub unresolved: Vec<String>,
    /// True if any secret was inserted anywhere.
    pub has_secrets: bool,
}

/// Wipes every value in place (URL, rows, body text, auth). `bf-http` calls
/// this once the values are copied into the outgoing request, so plain
/// copies of secrets do not linger until the struct is dropped.
impl Zeroize for ResolvedRequest {
    fn zeroize(&mut self) {
        self.url.zeroize();
        wipe_rows(&mut self.query);
        wipe_rows(&mut self.headers);
        self.body.zeroize();
        self.auth.zeroize();
    }
}

fn wipe_rows(rows: &mut Vec<(String, String)>) {
    for (k, v) in rows.iter_mut() {
        k.zeroize();
        v.zeroize();
    }
    rows.clear();
}

impl Zeroize for ResolvedBody {
    fn zeroize(&mut self) {
        match self {
            Self::None => {}
            Self::Raw { text, .. } => text.zeroize(),
            Self::Urlencoded(rows) => wipe_rows(rows),
            Self::FormData(rows) => {
                for row in rows.iter_mut() {
                    row.key.zeroize();
                    if let ResolvedFormPart::Text(t) | ResolvedFormPart::File(Some(t)) =
                        &mut row.part
                    {
                        t.zeroize();
                    }
                }
                rows.clear();
            }
            Self::Binary(path) => {
                if let Some(p) = path {
                    p.zeroize();
                }
            }
        }
        *self = Self::None;
    }
}

impl Zeroize for ResolvedAuth {
    fn zeroize(&mut self) {
        // Dropping the old value wipes its `Zeroizing` fields.
        if let Self::Basic { username, .. } | Self::ApiKey { key: username, .. } = self {
            username.zeroize();
        }
        *self = Self::None;
    }
}

impl fmt::Debug for ResolvedRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolvedRequest")
            .field("method", &self.method)
            .field("query_rows", &self.query.len())
            .field("header_rows", &self.headers.len())
            .field("unresolved", &self.unresolved)
            .field("has_secrets", &self.has_secrets)
            .finish_non_exhaustive()
    }
}

// Resolved values may contain secrets: Debug shows shape only.
impl fmt::Debug for ResolvedFormPart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(t) => write!(f, "Text({} bytes)", t.len()),
            Self::File(p) => write!(f, "File(set: {})", p.is_some()),
        }
    }
}

impl fmt::Debug for ResolvedFormRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FormRow({:?})", self.part)
    }
}

impl fmt::Debug for ResolvedBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => f.write_str("None"),
            Self::Raw { content_type, text } => {
                write!(f, "Raw({content_type}, {} bytes)", text.len())
            }
            Self::Urlencoded(rows) => write!(f, "Urlencoded({} rows)", rows.len()),
            Self::FormData(rows) => write!(f, "FormData({rows:?})"),
            Self::Binary(p) => write!(f, "Binary(set: {})", p.is_some()),
        }
    }
}

impl fmt::Debug for ResolvedAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self {
            Self::None => "None",
            Self::Basic { .. } => "Basic(***)",
            Self::Bearer { .. } => "Bearer(***)",
            Self::ApiKey { .. } => "ApiKey(***)",
        };
        f.write_str(kind)
    }
}

/// Collects resolution side results across all fields.
struct Resolver<'v, 's> {
    vars: &'v VariableSet<'v>,
    secrets: &'s dyn SecretSource,
    unresolved: Vec<String>,
    has_secrets: bool,
}

impl Resolver<'_, '_> {
    fn text(&mut self, input: &str) -> Result<String, ResolveError> {
        let r = resolve(input, self.vars, self.secrets)?;
        for name in r.unresolved {
            if !self.unresolved.contains(&name) {
                self.unresolved.push(name);
            }
        }
        self.has_secrets |= r.used_secret;
        Ok(r.text)
    }

    fn secret_value(
        &mut self,
        field: &str,
        v: &SecretValue,
    ) -> Result<Zeroizing<String>, ResolveError> {
        match v {
            SecretValue::Plain(s) => self.text(s).map(Zeroizing::new),
            SecretValue::Ref { secret } => {
                let value = self
                    .secrets
                    .secret(secret)
                    .ok_or_else(|| ResolveError::MissingSecret(field.to_owned()))?;
                self.has_secrets = true;
                Ok(Zeroizing::new(value.to_owned()))
            }
        }
    }

    fn rows(
        &mut self,
        rows: &[crate::request::KeyValue],
    ) -> Result<Vec<(String, String)>, ResolveError> {
        rows.iter()
            .filter(|r| r.enabled)
            .map(|r| Ok((self.text(&r.key)?, self.text(&r.value)?)))
            .collect()
    }
}

/// Resolves `request` for sending. `parent_auths` goes from the nearest
/// folder up to the collection.
pub fn resolve_request(
    request: &Request,
    parent_auths: &[&Auth],
    vars: &VariableSet<'_>,
    secrets: &dyn SecretSource,
) -> Result<ResolvedRequest, ResolveError> {
    let mut r = Resolver {
        vars,
        secrets,
        unresolved: Vec::new(),
        has_secrets: false,
    };

    let mut url = r.text(&request.url)?;
    let path_vars = r.rows(&request.path_variables)?;
    url = substitute_path_variables(&url, &path_vars);

    let query = r.rows(&request.query)?;
    let headers = r.rows(&request.headers)?;

    let body = match &request.body {
        Body::None => ResolvedBody::None,
        Body::Raw { language, raw } => ResolvedBody::Raw {
            content_type: language.content_type(),
            text: r.text(raw)?,
        },
        Body::Urlencoded { rows } => ResolvedBody::Urlencoded(r.rows(rows)?),
        Body::FormData { rows } => ResolvedBody::FormData(
            rows.iter()
                .filter(|row| row.enabled)
                .map(|row| {
                    let part = match &row.part {
                        FormPart::Text { value } => ResolvedFormPart::Text(r.text(value)?),
                        FormPart::File { file } => {
                            ResolvedFormPart::File(file.as_deref().map(|f| r.text(f)).transpose()?)
                        }
                    };
                    Ok(ResolvedFormRow {
                        key: r.text(&row.key)?,
                        part,
                        content_type: row.content_type.clone(),
                    })
                })
                .collect::<Result<_, ResolveError>>()?,
        ),
        Body::Binary { file } => {
            ResolvedBody::Binary(file.as_deref().map(|f| r.text(f)).transpose()?)
        }
    };

    let auth = match effective_auth(&request.auth, parent_auths) {
        Auth::Inherit | Auth::None => ResolvedAuth::None,
        Auth::Basic { username, password } => ResolvedAuth::Basic {
            username: r.text(username)?,
            password: r.secret_value("basic auth password", password)?,
        },
        Auth::Bearer { token } => ResolvedAuth::Bearer {
            token: r.secret_value("bearer token", token)?,
        },
        Auth::ApiKey {
            key,
            value,
            location,
        } => ResolvedAuth::ApiKey {
            key: r.text(key)?,
            value: r.secret_value("API key", value)?,
            location: *location,
        },
    };

    Ok(ResolvedRequest {
        method: request.method.trim().to_ascii_uppercase(),
        url,
        query,
        headers,
        body,
        auth,
        settings: request.settings.clone(),
        unresolved: r.unresolved,
        has_secrets: r.has_secrets,
    })
}

/// Replaces whole path segments `:name` with the matching value. Segments
/// in the authority (`host:8080`) and the scheme are never touched, because
/// they do not start with `:`.
fn substitute_path_variables(url: &str, vars: &[(String, String)]) -> String {
    if vars.is_empty() {
        return url.to_owned();
    }
    let (prefix, path) = match url.find("://") {
        Some(i) => match url[i + 3..].find('/') {
            Some(j) => url.split_at(i + 3 + j),
            None => return url.to_owned(),
        },
        None => ("", url),
    };
    let path = path
        .split('/')
        .map(|seg| {
            seg.strip_prefix(':')
                .and_then(|name| vars.iter().find(|(k, _)| k == name))
                .map_or(seg, |(_, v)| v.as_str())
        })
        .collect::<Vec<_>>()
        .join("/");
    format!("{prefix}{path}")
}
