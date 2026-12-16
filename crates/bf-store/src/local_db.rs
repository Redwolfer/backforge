//! Per-machine SQLite database (`local.sqlite`): history, recent
//! workspaces, UI state. Schema: `docs/architecture/DATABASE_SCHEMA.md`
//! section 4.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::Error;
use crate::redact::Redactor;

/// Stored request bodies and response previews are cut to this size.
pub const PREVIEW_LIMIT: usize = 64 * 1024;

/// Migrations in order; index + 1 is the schema version they produce.
const MIGRATIONS: [&str; 1] = [r#"
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE recent_workspace (path TEXT PRIMARY KEY, name TEXT, opened_at INTEGER NOT NULL);
CREATE TABLE http_history (
  id INTEGER PRIMARY KEY,
  workspace_id TEXT, request_id TEXT,
  started_at INTEGER NOT NULL,
  method TEXT NOT NULL, url TEXT NOT NULL,
  request_json TEXT NOT NULL,
  status INTEGER, duration_ms INTEGER, ttfb_ms INTEGER, response_bytes INTEGER,
  response_head_json TEXT,
  response_preview BLOB,
  error TEXT
);
CREATE INDEX http_history_started ON http_history(started_at DESC);
CREATE TABLE query_history (
  id INTEGER PRIMARY KEY,
  workspace_id TEXT, connection_id TEXT NOT NULL,
  started_at INTEGER NOT NULL, duration_ms INTEGER,
  sql TEXT NOT NULL, rows_affected INTEGER, rows_returned INTEGER,
  status TEXT NOT NULL,
  error TEXT
);
CREATE INDEX query_history_started ON query_history(started_at DESC);
CREATE TABLE ui_state (key TEXT PRIMARY KEY, value TEXT NOT NULL);
"#];

/// One finished (or failed) HTTP exchange, before redaction.
pub struct HttpExchange<'a> {
    pub workspace_id: Option<&'a str>,
    pub request_id: Option<&'a str>,
    pub started_at_ms: i64,
    pub method: &'a str,
    /// Final URL including the query string.
    pub url: &'a str,
    pub request_headers: &'a [(String, String)],
    /// Text body, if any (binary and file bodies are not stored).
    pub request_body: Option<&'a str>,
    pub status: Option<u16>,
    pub duration_ms: Option<i64>,
    pub ttfb_ms: Option<i64>,
    pub response_bytes: Option<i64>,
    pub response_headers: &'a [(String, String)],
    pub response_preview: Option<&'a [u8]>,
    pub error: Option<&'a str>,
}

/// A history row as stored (already redacted).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpHistoryRow {
    pub id: i64,
    pub workspace_id: Option<String>,
    pub request_id: Option<String>,
    pub started_at_ms: i64,
    pub method: String,
    pub url: String,
    pub request_json: String,
    pub status: Option<u16>,
    pub duration_ms: Option<i64>,
    pub ttfb_ms: Option<i64>,
    pub response_bytes: Option<i64>,
    pub response_head_json: Option<String>,
    pub response_preview: Option<Vec<u8>>,
    pub error: Option<String>,
}

#[derive(Serialize)]
struct RequestSnapshot<'a> {
    method: &'a str,
    url: &'a str,
    headers: Vec<(String, String)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<String>,
}

fn cut(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

pub struct LocalDb {
    conn: Connection,
}

impl std::fmt::Debug for LocalDb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LocalDb")
    }
}

impl LocalDb {
    pub fn open(path: &Path) -> Result<Self, Error> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
        }
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self, Error> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self, Error> {
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")?;
        let has_meta: bool = conn
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'meta'",
                [],
                |_| Ok(true),
            )
            .optional()?
            .unwrap_or(false);
        let current: usize = if has_meta {
            conn.query_row(
                "SELECT value FROM meta WHERE key = 'schema_version'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
        } else {
            0
        };
        if current > MIGRATIONS.len() {
            return Err(Error::SchemaTooNew(current));
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(current) {
            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.execute(
                "INSERT INTO meta (key, value) VALUES ('schema_version', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![(i + 1).to_string()],
            )?;
            tx.commit()?;
        }
        Ok(Self { conn })
    }

    pub fn schema_version(&self) -> Result<usize, Error> {
        let v: String = self.conn.query_row(
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |r| r.get(0),
        )?;
        Ok(v.parse().unwrap_or(0))
    }

    /// Redacts and stores one exchange. `secrets` are the resolved secret
    /// values the request used (from the vault); they are masked wherever
    /// they appear. Returns the row id.
    pub fn insert_http(&self, x: &HttpExchange<'_>, secrets: &[&str]) -> Result<i64, Error> {
        let r = Redactor::new(secrets);
        let url = r.text(x.url);
        let snapshot = RequestSnapshot {
            method: x.method,
            url: &url,
            headers: r.headers(x.request_headers),
            body: x.request_body.map(|b| r.text(cut(b, PREVIEW_LIMIT))),
        };
        let request_json = serde_json::to_string(&snapshot).map_err(|e| Error::Json {
            path: "http_history".into(),
            message: e.to_string(),
        })?;
        let head_json =
            serde_json::to_string(&r.headers(x.response_headers)).map_err(|e| Error::Json {
                path: "http_history".into(),
                message: e.to_string(),
            })?;
        let preview = x
            .response_preview
            .map(|p| &p[..p.len().min(PREVIEW_LIMIT)])
            .and_then(|p| r.preview(p));
        let error = x.error.map(|e| r.text(e));
        self.conn.execute(
            "INSERT INTO http_history (workspace_id, request_id, started_at, method, url, request_json,
               status, duration_ms, ttfb_ms, response_bytes, response_head_json, response_preview, error)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                x.workspace_id,
                x.request_id,
                x.started_at_ms,
                x.method,
                url,
                request_json,
                x.status,
                x.duration_ms,
                x.ttfb_ms,
                x.response_bytes,
                head_json,
                preview,
                error,
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Newest first. `before_id` pages backwards (pass the last id seen).
    pub fn list_http(
        &self,
        limit: usize,
        before_id: Option<i64>,
    ) -> Result<Vec<HttpHistoryRow>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT id, workspace_id, request_id, started_at, method, url, request_json, status,
                    duration_ms, ttfb_ms, response_bytes, response_head_json, response_preview, error
             FROM http_history WHERE id < ?1 ORDER BY id DESC LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![before_id.unwrap_or(i64::MAX), limit as i64], |r| {
                Ok(HttpHistoryRow {
                    id: r.get(0)?,
                    workspace_id: r.get(1)?,
                    request_id: r.get(2)?,
                    started_at_ms: r.get(3)?,
                    method: r.get(4)?,
                    url: r.get(5)?,
                    request_json: r.get(6)?,
                    status: r.get(7)?,
                    duration_ms: r.get(8)?,
                    ttfb_ms: r.get(9)?,
                    response_bytes: r.get(10)?,
                    response_head_json: r.get(11)?,
                    response_preview: r.get(12)?,
                    error: r.get(13)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Keeps at most `max_entries` rows and drops rows older than
    /// `max_age_ms` (relative to `now_ms`). Returns the number removed.
    pub fn prune_http(
        &self,
        max_entries: usize,
        max_age_ms: i64,
        now_ms: i64,
    ) -> Result<usize, Error> {
        let by_age = self.conn.execute(
            "DELETE FROM http_history WHERE started_at < ?1",
            params![now_ms - max_age_ms],
        )?;
        let by_count = self.conn.execute(
            "DELETE FROM http_history WHERE id NOT IN
               (SELECT id FROM http_history ORDER BY id DESC LIMIT ?1)",
            params![max_entries as i64],
        )?;
        Ok(by_age + by_count)
    }

    pub fn clear_http(&self) -> Result<usize, Error> {
        Ok(self.conn.execute("DELETE FROM http_history", [])?)
    }

    pub fn touch_recent_workspace(&self, path: &str, name: &str, now_ms: i64) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO recent_workspace (path, name, opened_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(path) DO UPDATE SET name = excluded.name, opened_at = excluded.opened_at",
            params![path, name, now_ms],
        )?;
        Ok(())
    }

    /// `(path, name)`, most recently opened first.
    pub fn recent_workspaces(&self, limit: usize) -> Result<Vec<(String, String)>, Error> {
        let mut stmt = self
            .conn
            .prepare("SELECT path, COALESCE(name, '') FROM recent_workspace ORDER BY opened_at DESC LIMIT ?1")?;
        let rows = stmt
            .query_map(params![limit as i64], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn set_ui_state(&self, key: &str, value: &str) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO ui_state (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn ui_state(&self, key: &str) -> Result<Option<String>, Error> {
        Ok(self
            .conn
            .query_row(
                "SELECT value FROM ui_state WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?)
    }
}
