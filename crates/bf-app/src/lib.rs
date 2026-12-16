//! Service layer between the UI and the core crates.
//!
//! Owns the tokio runtime. The UI sends commands and drains events; this
//! crate never depends on egui (it wakes the UI through a repaint callback).
//! See `docs/architecture/ARCHITECTURE.md` (threading and messaging,
//! request lifecycle).

mod command;
mod job;
mod state;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use bf_http::ClientConfig;
use bf_secrets::VaultHandle;
use bf_store::{AppPaths, LocalDb};
use tokio::sync::mpsc;

pub use command::{Command, Event, JobId, SendRequest, TabId, WorkspaceRef};

/// Wakes the UI when new events are ready.
pub type RepaintFn = Arc<dyn Fn() + Send + Sync>;

/// Errors reported in events. Messages never contain secret values.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the vault is locked: unlock it to send requests that use secrets")]
    VaultLocked,
    #[error(transparent)]
    Vault(#[from] bf_secrets::Error),
    #[error(transparent)]
    Resolve(#[from] bf_core::ResolveError),
    #[error(transparent)]
    Store(#[from] bf_store::Error),
    #[error("background task failed: {0}")]
    Task(String),
}

/// What the backend works with. Build it at startup.
pub struct Services {
    /// Spilled bodies go to `paths.tmp()`; stale ones are deleted at start.
    pub paths: AppPaths,
    /// History store; `None` records nothing.
    pub history: Option<LocalDb>,
    /// The unlocked vault, if any (also settable later with
    /// [`Command::SetVault`]).
    pub vault: Option<VaultHandle>,
    pub http: ClientConfig,
    /// In-memory response preview cap.
    pub preview_limit: usize,
}

impl Services {
    pub fn new(paths: AppPaths) -> Self {
        Self {
            paths,
            history: None,
            vault: None,
            http: ClientConfig::default(),
            preview_limit: bf_http::DEFAULT_PREVIEW_LIMIT,
        }
    }

    /// The real app data directory (`%LOCALAPPDATA%\Backforge\data` on
    /// Windows) with its history database. The vault is unlocked later.
    pub fn os_default() -> Result<Self, Error> {
        let paths = AppPaths::os_default()?;
        let history = LocalDb::open(&paths.local_db())?;
        let mut services = Self::new(paths);
        services.history = Some(history);
        Ok(services)
    }
}

/// Background runtime plus the command loop. Dropping it stops all work.
pub struct Backend {
    // Declared first so it drops first: tasks stop before the channels go.
    runtime: tokio::runtime::Runtime,
    repaint: RepaintFn,
    tx: mpsc::UnboundedSender<state::Msg>,
    events: std::sync::mpsc::Receiver<Event>,
    next_job: AtomicU64,
}

impl Backend {
    /// Starts a small multi-thread runtime (two workers: the app is mostly
    /// idle) and the command loop.
    pub fn start(services: Services, repaint: RepaintFn) -> std::io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("bf-worker")
            .enable_all()
            .build()?;
        let (tx, rx) = mpsc::unbounded_channel();
        let (event_tx, events) = std::sync::mpsc::channel();
        let sink = state::EventSink {
            tx: event_tx,
            repaint: repaint.clone(),
        };
        let state = state::State::new(sink, tx.clone(), services);
        runtime.spawn(state::run(state, rx));
        Ok(Self {
            runtime,
            repaint,
            tx,
            events,
            next_job: AtomicU64::new(1),
        })
    }

    /// Resolves and sends a request in the background. A request still
    /// running in the same tab is cancelled first.
    pub fn send_request(&self, request: SendRequest) -> JobId {
        let job = JobId(self.next_job.fetch_add(1, Ordering::Relaxed));
        let _ = self.tx.send(state::Msg::Send {
            job,
            request: Box::new(request),
        });
        job
    }

    pub fn send(&self, command: Command) {
        let _ = self.tx.send(state::Msg::Command(command));
    }

    /// Events in arrival order. The UI drains it each frame with
    /// `try_iter()`; tests may block with `recv_timeout`.
    pub fn events(&self) -> &std::sync::mpsc::Receiver<Event> {
        &self.events
    }

    /// Handle for spawning background work.
    pub fn handle(&self) -> &tokio::runtime::Handle {
        self.runtime.handle()
    }

    /// Asks the UI to redraw.
    pub fn request_repaint(&self) {
        (self.repaint)();
    }
}
