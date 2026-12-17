//! Postman collection (v2.0/v2.1) and environment/globals import.
//!
//! The JSON is read leniently through `serde_json::Value`: Postman files
//! in the wild mix strings, numbers, objects, and nulls in the same
//! fields. Anything not mapped is kept in `Request::extensions` (scripts,
//! saved examples, profile switches) or reported in `notes`.

use std::fmt;

use bf_core::{
    ApiKeyLocation, Auth, Body, Container, FormPart, FormRow, Id, KeyValue, RawLanguage, Request,
    SecretValue, Variable,
};
use serde_json::{Map, Value};

use crate::ImportError;

/// What a Postman export turned out to be.
pub enum PostmanFile {
    Collection(ImportedCollection),
    Environment(ImportedEnvironment),
    Globals(ImportedEnvironment),
}

pub struct ImportedCollection {
    pub root: ImportedFolder,
    pub request_count: usize,
    /// Things that were dropped or changed, for the user.
    pub notes: Vec<String>,
}

pub struct ImportedFolder {
    /// `order` already lists the children's ids.
    pub meta: Container,
    pub children: Vec<ImportedNode>,
}

pub enum ImportedNode {
    Folder(ImportedFolder),
    Request(Request),
}

pub struct ImportedEnvironment {
    pub name: String,
    /// Plain values; rows in `secret_rows` must go to the vault.
    pub variables: Vec<Variable>,
    /// Indexes of variables Postman marked `secret`.
    pub secret_rows: Vec<usize>,
}

// Values may be secrets: shapes only.
impl fmt::Debug for ImportedCollection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportedCollection")
            .field("name", &self.root.meta.name)
            .field("requests", &self.request_count)
            .field("notes", &self.notes.len())
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for ImportedEnvironment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportedEnvironment")
            .field("name", &self.name)
            .field("variables", &self.variables.len())
            .field("secret_rows", &self.secret_rows.len())
            .finish()
    }
}

impl fmt::Debug for PostmanFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Collection(c) => c.fmt(f),
            Self::Environment(e) => write!(f, "Environment({e:?})"),
            Self::Globals(e) => write!(f, "Globals({e:?})"),
        }
    }
}

impl ImportedCollection {
    /// Every auth secret field (basic password, bearer token, API key
    /// value) that holds a literal value, with a label for the vault.
    /// Values made only of `{{variables}}` are not secrets and are skipped.
    pub fn auth_secrets_mut(&mut self) -> Vec<(String, &mut SecretValue)> {
        fn field(auth: &mut Auth) -> Option<&mut SecretValue> {
            match auth {
                Auth::Basic { password, .. } => Some(password),
                Auth::Bearer { token } => Some(token),
                Auth::ApiKey { value, .. } => Some(value),
                Auth::Inherit | Auth::None => None,
            }
        }
        fn literal(v: &SecretValue) -> bool {
            matches!(v, SecretValue::Plain(s) if !s.is_empty() && !only_variables(s))
        }
        fn walk<'a>(
            folder: &'a mut ImportedFolder,
            path: &str,
            out: &mut Vec<(String, &'a mut SecretValue)>,
        ) {
            let here = if path.is_empty() {
                folder.meta.name.clone()
            } else {
                format!("{path} / {}", folder.meta.name)
            };
            if let Some(v) = field(&mut folder.meta.auth).filter(|v| literal(v)) {
                out.push((format!("{here} auth"), v));
            }
            for child in &mut folder.children {
                match child {
                    ImportedNode::Folder(f) => walk(f, &here, out),
                    ImportedNode::Request(r) => {
                        let label = format!("{here} / {} auth", r.name);
                        if let Some(v) = field(&mut r.auth).filter(|v| literal(v)) {
                            out.push((label, v));
                        }
                    }
                }
            }
        }
        let mut out = Vec::new();
        walk(&mut self.root, "", &mut out);
        out
    }
}

fn only_variables(v: &str) -> bool {
    let mut rest = v.trim();
    while let Some(start) = rest.strip_prefix("{{") {
        match start.find("}}") {
            Some(end) => rest = start[end + 2..].trim_start(),
            None => return false,
        }
    }
    rest.is_empty()
}

/// Detects the kind of export and converts it.
pub fn parse_postman(json: &str) -> Result<PostmanFile, ImportError> {
    let v: Value = serde_json::from_str(json).map_err(|e| ImportError::Json(e.to_string()))?;
    let obj = v.as_object().ok_or(ImportError::NotPostman)?;

    if let Some(info) = obj.get("info").and_then(Value::as_object) {
        let schema = info.get("schema").and_then(Value::as_str).unwrap_or("");
        if schema.contains("/v1.") {
            return Err(ImportError::UnsupportedVersion("v1".into()));
        }
        if obj.get("item").is_some_and(Value::is_array) {
            return Ok(PostmanFile::Collection(collection(obj, info)));
        }
    }
    if let Some(values) = obj.get("values").and_then(Value::as_array) {
        let env = environment(obj, values);
        let scope = obj
            .get("_postman_variable_scope")
            .and_then(Value::as_str)
            .unwrap_or("environment");
        return Ok(if scope == "globals" {
            PostmanFile::Globals(env)
        } else {
            PostmanFile::Environment(env)
        });
    }
    Err(ImportError::NotPostman)
}

/// Text of a value that should be a string: numbers and booleans are
/// written as-is, null and objects as empty.
fn text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn description(v: Option<&Value>) -> String {
    match v {
        Some(Value::Object(o)) => text(o.get("content")),
        other => text(other),
    }
}

fn disabled(o: &Map<String, Value>) -> bool {
    o.get("disabled").and_then(Value::as_bool).unwrap_or(false)
}

fn environment(obj: &Map<String, Value>, values: &[Value]) -> ImportedEnvironment {
    let mut variables = Vec::new();
    let mut secret_rows = Vec::new();
    for row in values.iter().filter_map(Value::as_object) {
        let key = text(row.get("key"));
        if key.is_empty() {
            continue;
        }
        let mut var = Variable::plain(key, text(row.get("value")));
        // Environment exports use `enabled`; collections use `disabled`.
        var.enabled = row.get("enabled").and_then(Value::as_bool).unwrap_or(true) && !disabled(row);
        if row.get("type").and_then(Value::as_str) == Some("secret") {
            secret_rows.push(variables.len());
        }
        variables.push(var);
    }
    ImportedEnvironment {
        name: text(obj.get("name")),
        variables,
        secret_rows,
    }
}

struct Ctx {
    notes: Vec<String>,
    requests: usize,
}

impl Ctx {
    fn note(&mut self, n: String) {
        if !self.notes.contains(&n) {
            self.notes.push(n);
        }
    }
}

fn collection(obj: &Map<String, Value>, info: &Map<String, Value>) -> ImportedCollection {
    let mut ctx = Ctx {
        notes: Vec::new(),
        requests: 0,
    };
    let name = match text(info.get("name")) {
        n if n.trim().is_empty() => "Imported collection".to_owned(),
        n => n,
    };
    let mut meta = Container::new(name, true);
    meta.description = description(info.get("description"));
    meta.auth = match obj.get("auth") {
        Some(a) => auth(a, &mut ctx),
        None => Auth::None,
    };
    // A collection has nothing to inherit from.
    if meta.auth == Auth::Inherit {
        meta.auth = Auth::None;
    }
    meta.variables = variables(obj.get("variable"));
    if obj
        .get("event")
        .is_some_and(|e| e.as_array().is_some_and(|a| !a.is_empty()))
    {
        ctx.note("collection scripts are not imported".into());
    }
    let children = items(obj.get("item"), &mut ctx);
    meta.order = children.iter().map(node_id).collect();
    ImportedCollection {
        root: ImportedFolder { meta, children },
        request_count: ctx.requests,
        notes: ctx.notes,
    }
}

fn node_id(n: &ImportedNode) -> Id {
    match n {
        ImportedNode::Folder(f) => f.meta.id,
        ImportedNode::Request(r) => r.id,
    }
}

fn variables(v: Option<&Value>) -> Vec<Variable> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .filter_map(|row| {
            let key = match text(row.get("key")) {
                k if k.is_empty() => text(row.get("id")),
                k => k,
            };
            if key.is_empty() {
                return None;
            }
            let mut var = Variable::plain(key, text(row.get("value")));
            var.enabled = !disabled(row);
            var.description = description(row.get("description"));
            Some(var)
        })
        .collect()
}

fn items(v: Option<&Value>, ctx: &mut Ctx) -> Vec<ImportedNode> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .map(|o| {
            if o.get("item").is_some_and(Value::is_array) {
                ImportedNode::Folder(folder(o, ctx))
            } else {
                ImportedNode::Request(request(o, ctx))
            }
        })
        .collect()
}

fn folder(o: &Map<String, Value>, ctx: &mut Ctx) -> ImportedFolder {
    let mut meta = Container::new(text(o.get("name")), false);
    meta.description = description(o.get("description"));
    if let Some(a) = o.get("auth") {
        meta.auth = auth(a, ctx);
    }
    meta.variables = variables(o.get("variable"));
    if o.get("event")
        .is_some_and(|e| e.as_array().is_some_and(|a| !a.is_empty()))
    {
        ctx.note("folder scripts are not imported".into());
    }
    let children = items(o.get("item"), ctx);
    meta.order = children.iter().map(node_id).collect();
    ImportedFolder { meta, children }
}

fn request(item: &Map<String, Value>, ctx: &mut Ctx) -> Request {
    ctx.requests += 1;
    let mut r = Request::new(text(item.get("name")));
    if r.name.trim().is_empty() {
        r.name = "Untitled".into();
    }
    r.description = description(item.get("description"));

    // Kept verbatim so an export can write them back.
    for key in ["event", "response", "protocolProfileBehavior"] {
        if let Some(v) = item.get(key)
            && !(v.is_array() && v.as_array().is_some_and(Vec::is_empty))
        {
            r.extensions.insert(key.into(), v.clone());
        }
    }
    if item.contains_key("event") {
        ctx.note("request scripts are kept in the file but not run".into());
    }
    if let Some(p) = item
        .get("protocolProfileBehavior")
        .and_then(Value::as_object)
    {
        if let Some(b) = p.get("followRedirects").and_then(Value::as_bool) {
            r.settings.follow_redirects = b;
        }
        if let Some(b) = p.get("strictSSL").and_then(Value::as_bool) {
            r.settings.verify_tls = b;
        }
    }

    let req = match item.get("request") {
        // A bare string is a GET to that URL.
        Some(Value::String(url)) => {
            set_url(&mut r, &Value::String(url.clone()));
            return r;
        }
        Some(Value::Object(req)) => req,
        _ => return r,
    };
    r.method = match text(req.get("method")).trim().to_ascii_uppercase() {
        m if m.is_empty() => "GET".into(),
        m => m,
    };
    if let Some(url) = req.get("url") {
        set_url(&mut r, url);
    }
    r.headers = kv_rows(req.get("header"));
    if r.description.is_empty() {
        r.description = description(req.get("description"));
    }
    r.auth = match req.get("auth") {
        Some(a) => auth(a, ctx),
        None => Auth::Inherit,
    };
    if let Some(b) = req.get("body").and_then(Value::as_object) {
        r.body = body(b, ctx);
    }
    r
}

/// Key/value/disabled rows (headers, query, urlencoded, path variables).
fn kv_rows(v: Option<&Value>) -> Vec<KeyValue> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .filter(|o| o.contains_key("key"))
        .map(|o| {
            let mut kv = KeyValue::new(text(o.get("key")), text(o.get("value")));
            kv.enabled = !disabled(o);
            kv.description = description(o.get("description"));
            kv
        })
        .collect()
}

fn set_url(r: &mut Request, url: &Value) {
    let (raw, obj) = match url {
        Value::String(s) => (s.clone(), None),
        Value::Object(o) => (text(o.get("raw")), Some(o)),
        _ => return,
    };
    let raw = if raw.is_empty() {
        obj.map(build_raw).unwrap_or_default()
    } else {
        raw
    };
    let raw = raw.split('#').next().unwrap_or("").to_owned();
    let (base, query_text) = match raw.split_once('?') {
        Some((b, q)) => (b.to_owned(), Some(q.to_owned())),
        None => (raw, None),
    };
    r.url = base;
    let structured = obj.and_then(|o| o.get("query")).filter(|q| q.is_array());
    r.query = match (structured, query_text) {
        (Some(q), _) => kv_rows(Some(q)),
        (None, Some(q)) => q
            .split('&')
            .filter(|p| !p.is_empty())
            .map(|p| {
                let (k, v) = p.split_once('=').unwrap_or((p, ""));
                KeyValue::new(k, v)
            })
            .collect(),
        (None, None) => Vec::new(),
    };
    if let Some(o) = obj {
        r.path_variables = kv_rows(o.get("variable"));
    }
}

/// `protocol://host:port/path` from the split form, for files without `raw`.
fn build_raw(o: &Map<String, Value>) -> String {
    let join = |v: Option<&Value>, sep: &str| match v {
        Some(Value::Array(parts)) => parts
            .iter()
            .map(|p| match p {
                Value::Object(seg) => text(seg.get("value")),
                other => text(Some(other)),
            })
            .collect::<Vec<_>>()
            .join(sep),
        other => text(other),
    };
    let mut out = String::new();
    let protocol = text(o.get("protocol"));
    if !protocol.is_empty() {
        out.push_str(&protocol);
        out.push_str("://");
    }
    out.push_str(&join(o.get("host"), "."));
    let port = text(o.get("port"));
    if !port.is_empty() {
        out.push(':');
        out.push_str(&port);
    }
    let path = join(o.get("path"), "/");
    if !path.is_empty() {
        if !path.starts_with('/') {
            out.push('/');
        }
        out.push_str(&path);
    }
    out
}

/// Auth settings come as `[{key, value}]` (v2.1) or `{key: value}` (v2.0).
fn auth_attrs(v: Option<&Value>) -> Map<String, Value> {
    match v {
        Some(Value::Array(rows)) => rows
            .iter()
            .filter_map(Value::as_object)
            .map(|o| {
                (
                    text(o.get("key")),
                    o.get("value").cloned().unwrap_or(Value::Null),
                )
            })
            .collect(),
        Some(Value::Object(o)) => o.clone(),
        _ => Map::new(),
    }
}

fn auth(v: &Value, ctx: &mut Ctx) -> Auth {
    let Some(o) = v.as_object() else {
        return Auth::Inherit;
    };
    let kind = text(o.get("type"));
    let attrs = auth_attrs(o.get(kind.as_str()));
    let get = |k: &str| text(attrs.get(k));
    match kind.as_str() {
        "noauth" => Auth::None,
        "basic" => Auth::Basic {
            username: get("username"),
            password: SecretValue::Plain(get("password")),
        },
        "bearer" => Auth::Bearer {
            token: SecretValue::Plain(get("token")),
        },
        "apikey" => Auth::ApiKey {
            key: match get("key") {
                k if k.is_empty() => "X-API-Key".into(),
                k => k,
            },
            value: SecretValue::Plain(get("value")),
            location: if get("in") == "query" {
                ApiKeyLocation::Query
            } else {
                ApiKeyLocation::Header
            },
        },
        "" | "inherit" => Auth::Inherit,
        other => {
            ctx.note(format!(
                "auth type `{other}` is not supported yet; those requests have no auth"
            ));
            Auth::None
        }
    }
}

fn body(b: &Map<String, Value>, ctx: &mut Ctx) -> Body {
    if disabled(b) {
        return Body::None;
    }
    match text(b.get("mode")).as_str() {
        "raw" => {
            let lang = b
                .get("options")
                .and_then(|o| o.get("raw"))
                .and_then(|r| r.get("language"))
                .and_then(Value::as_str)
                .unwrap_or("text");
            let language = match lang {
                "json" => RawLanguage::Json,
                "xml" => RawLanguage::Xml,
                "html" => RawLanguage::Html,
                "javascript" => RawLanguage::Javascript,
                _ => RawLanguage::Text,
            };
            Body::Raw {
                language,
                raw: text(b.get("raw")),
            }
        }
        "urlencoded" => Body::Urlencoded {
            rows: kv_rows(b.get("urlencoded")),
        },
        "formdata" => Body::FormData {
            rows: b
                .get("formdata")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_object)
                .map(|o| {
                    let part = if text(o.get("type")) == "file" {
                        let src = match o.get("src") {
                            Some(Value::Array(a)) => {
                                if a.len() > 1 {
                                    ctx.note(
                                        "form fields with several files keep only the first".into(),
                                    );
                                }
                                a.first().map(|s| text(Some(s)))
                            }
                            other => Some(text(other)),
                        };
                        FormPart::File {
                            file: src.filter(|s| !s.is_empty()),
                        }
                    } else {
                        FormPart::Text {
                            value: text(o.get("value")),
                        }
                    };
                    FormRow {
                        key: text(o.get("key")),
                        part,
                        content_type: Some(text(o.get("contentType"))).filter(|s| !s.is_empty()),
                        enabled: !disabled(o),
                    }
                })
                .collect(),
        },
        "file" => Body::Binary {
            file: b
                .get("file")
                .and_then(|f| f.get("src"))
                .map(|s| text(Some(s)))
                .filter(|s| !s.is_empty()),
        },
        "graphql" => {
            ctx.note("GraphQL bodies are imported as raw JSON".into());
            let g = b.get("graphql").and_then(Value::as_object);
            let query = g.map(|g| text(g.get("query"))).unwrap_or_default();
            let variables = g
                .and_then(|g| g.get("variables"))
                .map(|v| match v {
                    Value::String(s) => serde_json::from_str(s).unwrap_or(Value::Null),
                    other => other.clone(),
                })
                .unwrap_or(Value::Null);
            let payload = serde_json::json!({ "query": query, "variables": variables });
            Body::Raw {
                language: RawLanguage::Json,
                raw: serde_json::to_string_pretty(&payload).unwrap_or_default(),
            }
        }
        _ => Body::None,
    }
}
