//! Sends resolved requests with `reqwest` and streams response events.
//!
//! Rules (ADR-005): read bodies with `chunk()` only, cap the in-memory
//! preview and spill the body to a temp file past the cap, cancel by
//! dropping or aborting the request task. `reqwest` types stay private so
//! the crate can move to plain hyper behind the same interface.
//!
//! Flow: [`HttpClient::run`] (or [`HttpClient::spawn`]) takes a
//! [`bf_core::ResolvedRequest`] and emits [`HttpEvent`]s:
//! `Sent`, then `Head`, any number of `Progress`, and finally `Done`, or
//! `Failed` at any point. Build errors (bad URL, missing file) produce only
//! `Failed`.

mod body;
mod client;
mod prepare;

use std::path::PathBuf;
use std::time::Duration;

pub use client::{ClientConfig, HttpClient, RunningRequest};

/// Default in-memory body preview cap (ARCHITECTURE.md, memory rules).
pub const DEFAULT_PREVIEW_LIMIT: usize = 10 * 1024 * 1024;

/// Request body text kept in [`RequestInfo::body_text`] for history.
pub const REQUEST_BODY_TEXT_LIMIT: usize = 64 * 1024;

/// Spill files are named `response-<uuid>.body`.
const SPILL_PREFIX: &str = "response-";
const SPILL_SUFFIX: &str = ".body";

/// True for a file name this crate uses for spilled bodies. Lets the app
/// delete stale ones at startup without touching anything else.
pub fn is_spill_file(path: &std::path::Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with(SPILL_PREFIX) && n.ends_with(SPILL_SUFFIX))
}

/// Replaces auth values in everything this crate reports.
pub const MASK: &str = "***";

/// Per-send options that do not belong to the saved request.
#[derive(Clone, Debug)]
pub struct SendOptions {
    /// Bytes of the body kept in memory. Past it, the whole body goes to a
    /// temp file in `spill_dir`.
    pub preview_limit: usize,
    /// Where spilled bodies go: `bf_store::AppPaths::tmp()` in the app.
    pub spill_dir: PathBuf,
    /// Base for relative file paths in form-data and binary bodies (the
    /// workspace folder). Relative paths fail without it.
    pub base_dir: Option<PathBuf>,
    /// Minimum time between two `Progress` events.
    pub progress_interval: Duration,
}

impl SendOptions {
    pub fn new(spill_dir: impl Into<PathBuf>) -> Self {
        Self {
            preview_limit: DEFAULT_PREVIEW_LIMIT,
            spill_dir: spill_dir.into(),
            base_dir: None,
            progress_interval: Duration::from_millis(100),
        }
    }
}

/// What went on the wire for the first hop. Auth values are [`MASK`]ed, an
/// API key sent in the query is masked in `url`. Other values are as sent;
/// `bf_store::Redactor` masks known secrets before anything is written.
#[derive(Clone, PartialEq, Eq)]
pub struct RequestInfo {
    pub method: String,
    /// Full URL including the query string.
    pub url: String,
    /// Headers as sent, including the automatic ones (`host`, `accept`,
    /// `accept-encoding`, `content-type`, `content-length`, `cookie`).
    /// Names are lowercase, as on the wire.
    pub headers: Vec<(String, String)>,
    /// Raw or urlencoded body text, capped at [`REQUEST_BODY_TEXT_LIMIT`].
    /// `None` for file and multipart bodies.
    pub body_text: Option<String>,
}

impl std::fmt::Debug for RequestInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RequestInfo")
            .field("method", &self.method)
            .field("header_rows", &self.headers.len())
            .finish_non_exhaustive()
    }
}

/// Status line and headers of the final response.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResponseHead {
    pub status: u16,
    /// Canonical reason phrase for the status, if any.
    pub reason: Option<&'static str>,
    /// `HTTP/1.1`, `HTTP/2`, ...
    pub version: &'static str,
    /// Response headers in wire order. Values that are not UTF-8 are
    /// converted lossily. When the body was decompressed, `content-encoding`
    /// and `content-length` are removed by the client.
    pub headers: Vec<(String, String)>,
    /// URL after redirects (API key in the query masked).
    pub final_url: String,
    /// Time from start until the response headers arrived.
    pub ttfb: Duration,
}

/// The finished body.
#[derive(Clone, PartialEq, Eq)]
pub struct ResponseBody {
    /// First bytes of the (decompressed) body, at most `preview_limit`.
    pub preview: Vec<u8>,
    /// The whole body, written when it was larger than the preview. The
    /// caller owns the file and deletes it when the tab closes.
    pub spill_file: Option<PathBuf>,
    /// Decompressed body size.
    pub body_bytes: u64,
    /// Approximate size of the response headers on the wire.
    pub header_bytes: u64,
    /// Time from start until the last body byte.
    pub total: Duration,
}

impl ResponseBody {
    /// True if the body did not fit the preview.
    pub fn is_truncated(&self) -> bool {
        self.spill_file.is_some()
    }
}

impl std::fmt::Debug for ResponseBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResponseBody")
            .field("preview_bytes", &self.preview.len())
            .field("spill_file", &self.spill_file)
            .field("body_bytes", &self.body_bytes)
            .field("total", &self.total)
            .finish_non_exhaustive()
    }
}

/// One step of an exchange. Exactly one `Done` or `Failed` ends it.
#[derive(Debug)]
pub enum HttpEvent {
    Sent(RequestInfo),
    Head(ResponseHead),
    /// Body bytes received so far (throttled by `progress_interval`).
    Progress {
        bytes: u64,
    },
    Done(ResponseBody),
    Failed {
        error: Error,
        /// Time from start until the failure.
        elapsed: Duration,
    },
}

/// Errors never contain the URL, header values, or body text, since any of
/// them may hold a secret.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid URL: {0}")]
    InvalidUrl(String),
    #[error("unsupported URL scheme `{0}` (use http or https)")]
    UnsupportedScheme(String),
    #[error("invalid HTTP method")]
    InvalidMethod,
    #[error("invalid header name `{0}`")]
    InvalidHeaderName(String),
    #[error("invalid value for header `{0}`")]
    InvalidHeaderValue(String),
    #[error("invalid content type for form field `{0}`")]
    InvalidContentType(String),
    #[error("relative file path `{0}` needs a workspace folder")]
    RelativePath(PathBuf),
    #[error("cannot read {path}: {source}")]
    File {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("cannot set up the HTTP client: {0}")]
    Client(String),
    #[error("request timed out")]
    Timeout,
    #[error("connection failed: {0}")]
    Connect(String),
    #[error("redirect failed: {0}")]
    Redirect(String),
    #[error("reading the response body failed: {0}")]
    Body(String),
    #[error("request failed: {0}")]
    Request(String),
    #[error("cannot write the response body to {path}: {source}")]
    Spill {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

impl Error {
    /// Maps a reqwest error without its URL (which may hold an API key).
    pub(crate) fn from_reqwest(e: reqwest::Error) -> Self {
        let e = e.without_url();
        if e.is_timeout() {
            return Self::Timeout;
        }
        let msg = chain(&e);
        if e.is_connect() {
            Self::Connect(msg)
        } else if e.is_redirect() {
            Self::Redirect(msg)
        } else if e.is_body() || e.is_decode() {
            Self::Body(msg)
        } else {
            Self::Request(msg)
        }
    }
}

/// The innermost causes, joined: reqwest's own top message is generic.
fn chain(e: &(dyn std::error::Error + 'static)) -> String {
    let mut parts = Vec::new();
    let mut cur = e.source();
    while let Some(s) = cur {
        let text = s.to_string();
        if !parts.contains(&text) {
            parts.push(text);
        }
        cur = s.source();
    }
    if parts.is_empty() {
        e.to_string()
    } else {
        parts.join(": ")
    }
}
