//! What the UI sends ([`Command`], [`SendRequest`]) and receives
//! ([`Event`]).

use std::fmt;
use std::path::PathBuf;

use bf_core::{Container, Environment, Globals, Id, Request, SecretId, Variable, WorkspaceFile};
use bf_http::HttpEvent;
use bf_secrets::{KeySource, SecretKind, VaultHandle};
use bf_store::{HttpHistoryRow, Workspace};
use zeroize::Zeroizing;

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
pub enum Command {
    /// Ends the job. Ignored if it already finished.
    Cancel(JobId),
    /// Cancels the tab's request and deletes its spilled body.
    CloseTab(TabId),
    /// Installs (or removes) an unlocked vault.
    SetVault(Option<VaultHandle>),
    /// Newest first; `before_id` pages backwards.
    LoadHistory {
        limit: usize,
        before_id: Option<i64>,
    },
    /// Opens a workspace folder; answers `WorkspaceLoaded` or
    /// `WorkspaceError`. It becomes the target of `Save`.
    OpenWorkspace(PathBuf),
    /// Creates a workspace in `root` and opens it.
    CreateWorkspace {
        root: PathBuf,
        name: String,
    },
    LoadRecentWorkspaces,
    /// Changes the open workspace on disk, then reloads it.
    Save(Box<SaveItem>),
    /// Imports a Postman collection, environment, or globals export into
    /// the open workspace. Credentials go to the vault (which must be
    /// unlocked if the file has any); answers `Imported` or
    /// `WorkspaceError`, then `WorkspaceLoaded`.
    ImportPostman(PathBuf),
    /// Opens the vault; with `create`, makes it when missing (see
    /// `VaultStatus`). `password` is needed only for a master-password
    /// vault, or to create one when no keychain is available.
    UnlockVault {
        password: Option<Zeroizing<String>>,
        create: bool,
    },
    /// Stores a secret value (new, or replacing `existing`). Answers
    /// `SecretStored` or `SecretFailed` with the same `tag`.
    PutSecret {
        tag: u64,
        existing: Option<SecretId>,
        kind: SecretKind,
        label: String,
        value: Zeroizing<String>,
    },
}

// Commands carry request contents and secret values: names only.
impl fmt::Debug for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancel(job) => write!(f, "Cancel({job:?})"),
            Self::CloseTab(tab) => write!(f, "CloseTab({tab:?})"),
            Self::SetVault(v) => write!(f, "SetVault({})", v.is_some()),
            Self::LoadHistory { limit, before_id } => {
                write!(f, "LoadHistory({limit}, {before_id:?})")
            }
            Self::OpenWorkspace(p) => write!(f, "OpenWorkspace({p:?})"),
            Self::CreateWorkspace { root, .. } => write!(f, "CreateWorkspace({root:?})"),
            Self::LoadRecentWorkspaces => f.write_str("LoadRecentWorkspaces"),
            Self::Save(item) => write!(f, "Save({})", item.kind()),
            Self::ImportPostman(p) => write!(f, "ImportPostman({p:?})"),
            Self::UnlockVault { .. } => f.write_str("UnlockVault"),
            Self::PutSecret { tag, .. } => write!(f, "PutSecret({tag})"),
        }
    }
}

/// A container as the UI has it, for edits that also update its `order`.
#[derive(Clone, Debug, PartialEq)]
pub struct ContainerRef {
    pub dir: PathBuf,
    pub is_collection: bool,
    pub meta: Container,
}

/// One change to the open workspace.
#[derive(Clone)]
pub enum SaveItem {
    /// Writes an existing request (renames its file if the name changed).
    Request {
        parent_dir: PathBuf,
        request: Request,
        current_path: Option<PathBuf>,
    },
    /// Adds a request to a collection or folder.
    NewRequest {
        parent: ContainerRef,
        request: Request,
    },
    /// Writes collection or folder metadata (name, auth, variables).
    Container {
        dir: PathBuf,
        is_collection: bool,
        meta: Container,
    },
    NewCollection {
        name: String,
    },
    NewFolder {
        parent: ContainerRef,
        name: String,
    },
    Environment {
        environment: Environment,
        current_path: Option<PathBuf>,
    },
    Globals(Globals),
    /// Workspace settings (name, default environment).
    WorkspaceFile(WorkspaceFile),
    /// Deletes a request or environment file.
    DeleteFile(PathBuf),
    /// Deletes a collection or folder with everything in it.
    DeleteContainer(PathBuf),
}

impl SaveItem {
    fn kind(&self) -> &'static str {
        match self {
            Self::Request { .. } => "Request",
            Self::NewRequest { .. } => "NewRequest",
            Self::Container { .. } => "Container",
            Self::NewCollection { .. } => "NewCollection",
            Self::NewFolder { .. } => "NewFolder",
            Self::Environment { .. } => "Environment",
            Self::Globals(_) => "Globals",
            Self::WorkspaceFile(_) => "WorkspaceFile",
            Self::DeleteFile(_) => "DeleteFile",
            Self::DeleteContainer(_) => "DeleteContainer",
        }
    }
}

/// Result of `UnlockVault`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VaultStatus {
    Unlocked {
        source: KeySource,
    },
    /// No vault file yet and `create` was false.
    NotCreated,
    /// Ask for the master password (`creating`: no vault exists yet and no
    /// keychain is available, so a new password vault will be made).
    NeedsPassword {
        creating: bool,
    },
    Failed {
        message: String,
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
    WorkspaceLoaded {
        workspace: Box<Workspace>,
    },
    /// Opening, creating, or saving failed (the workspace still reloads
    /// after a failed save).
    WorkspaceError {
        message: String,
    },
    /// (path, name), most recent first.
    RecentWorkspaces {
        items: Vec<(String, String)>,
    },
    Vault(VaultStatus),
    /// An import was written; `notes` lists what was dropped or changed.
    Imported {
        summary: String,
        notes: Vec<String>,
    },
    SecretStored {
        tag: u64,
        id: SecretId,
    },
    SecretFailed {
        tag: u64,
        message: String,
    },
}
