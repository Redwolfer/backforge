//! What the UI sends ([`Command`], [`SendRequest`]) and receives
//! ([`Event`]).

use std::fmt;
use std::path::PathBuf;

use bf_core::{Container, Environment, Id, Request, Variable};
use bf_http::HttpEvent;
use bf_secrets::VaultHandle;
use bf_store::HttpHistoryRow;

use crate::Error;

/// A request tab. The UI picks the numbers; at most one request runs per
/// tab, and a tab owns the spilled body of its last response.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TabId(pub u64);

/// One background operation. Only [`crate::Backend::send_request`] makes
/// these, so ids never collide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct JobId(pub(crate) u64);

impl JobId {
    pub fn get(self) -> u64 {
        self.0
    }
}

/// The workspace a request belongs to: its id goes into history, its folder
/// is the base for relative body file paths, and it has its own cookies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceRef {
    pub id: Id,
    pub root: PathBuf,
}

/// Everything needed to resolve and send one request, as the UI has it.
/// Values are owned because the request runs on another thread.
#[derive(Clone)]
pub struct SendRequest {
    pub tab: TabId,
    /// `None` for a scratch request outside any workspace.
    pub workspace: Option<WorkspaceRef>,
    pub request: Request,
    /// Enclosing folders, nearest first (auth and variables).
    pub folders: Vec<Container>,
    pub collection: Option<Container>,
    pub environment: Option<Environment>,
    pub globals: Vec<Variable>,
    /// Tab-local overrides (narrowest scope).
    pub local: Vec<Variable>,
}

impl SendRequest {
    /// A request with no workspace, parents, or variables.
    pub fn scratch(tab: TabId, request: Request) -> Self {
        Self {
            tab,
            workspace: None,
            request,
            folders: Vec::new(),
            collection: None,
            environment: None,
            globals: Vec::new(),
            local: Vec::new(),
        }
    }
}

// Typed values (headers, bodies) may hold pasted tokens: shape only.
impl fmt::Debug for SendRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SendRequest")
            .field("tab", &self.tab)
            .field("request", &self.request.id)
            .field("folders", &self.folders.len())
            .field("has_collection", &self.collection.is_some())
            .field("has_environment", &self.environment.is_some())
            .finish_non_exhaustive()
    }
}

/// Commands other than sending (see [`crate::Backend::send_request`]).
#[derive(Debug)]
pub enum Command {
    /// Ends the job. Ignored if it already finished.
    Cancel(JobId),
    /// Cancels the tab's request and deletes its spilled body.
    CloseTab(TabId),
    /// Installs (or removes) the unlocked vault.
    SetVault(Option<VaultHandle>),
    /// Newest first; `before_id` pages backwards.
    LoadHistory {
        limit: usize,
        before_id: Option<i64>,
    },
}

/// What the backend reports. For one job the UI gets `Started`, then `Http`
/// events, and exactly one of `Http(Done)`, `Http(Failed)`, `Cancelled`, or
/// (before anything is sent) `RequestFailed`. Nothing else arrives for a job
/// after that, except `HistoryAdded`.
#[derive(Debug)]
pub enum Event {
    /// Secrets fetched and variables resolved; the request goes out now.
    Started {
        tab: TabId,
        job: JobId,
        /// Variable names that had no value (left as `{{name}}`).
        unresolved: Vec<String>,
    },
    Http {
        tab: TabId,
        job: JobId,
        event: HttpEvent,
    },
    /// Failed before sending: vault locked or missing secret, variable
    /// cycle. Nothing was sent and nothing is recorded.
    RequestFailed {
        tab: TabId,
        job: JobId,
        error: Error,
    },
    Cancelled {
        tab: TabId,
        job: JobId,
    },
    /// The finished exchange was written to history (redacted).
    HistoryAdded {
        tab: TabId,
        job: JobId,
        id: i64,
    },
    History {
        rows: Vec<HttpHistoryRow>,
    },
    /// A background step failed that belongs to no job (history I/O).
    BackgroundError {
        message: String,
    },
}
