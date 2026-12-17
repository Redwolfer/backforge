//! The command loop: the only owner of app state (running jobs, spilled
//! bodies per tab, HTTP clients per workspace, vault, history).
//!
//! UI commands and job reports arrive on one channel and are handled in
//! order, so a job's end is decided in one place: the UI gets exactly one
//! of done, failed, or cancelled.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use bf_core::Id;
use bf_http::{ClientConfig, HttpClient, HttpEvent, SendOptions};
use bf_secrets::{KdfParams, KeychainKey, VaultHandle};
use bf_store::LocalDb;
use tokio::sync::mpsc;
use tokio::task::AbortHandle;

use crate::command::{Command, Event, JobId, SendRequest, TabId, VaultStatus};
use crate::job::{self, JobCtx};
use crate::store::StoreMsg;
use crate::{Error, RepaintFn};

pub(crate) enum Msg {
    Command(Command),
    Send {
        job: JobId,
        request: Box<SendRequest>,
    },
    Job {
        job: JobId,
        tab: TabId,
        msg: JobMsg,
    },
    /// An unlock finished on the blocking pool.
    VaultOpened(VaultHandle),
    /// An event that must follow earlier loop messages.
    Notify(Event),
}

pub(crate) enum JobMsg {
    Started { unresolved: Vec<String> },
    Http(HttpEvent),
    Failed(Error),
    HistoryAdded(i64),
    BackgroundError(String),
}

/// Sends events to the UI and wakes it.
#[derive(Clone)]
pub(crate) struct EventSink {
    pub tx: std::sync::mpsc::Sender<Event>,
    pub repaint: RepaintFn,
}

impl EventSink {
    pub fn emit(&self, event: Event) {
        // The UI may be gone during shutdown; nothing to do then.
        if self.tx.send(event).is_ok() {
            (self.repaint)();
        }
    }
}

struct Running {
    tab: TabId,
    abort: AbortHandle,
}

pub(crate) struct State {
    sink: EventSink,
    /// For jobs to report back.
    tx: mpsc::UnboundedSender<Msg>,
    spill_dir: PathBuf,
    preview_limit: usize,
    http: ClientConfig,
    vault: Option<VaultHandle>,
    history: Option<Arc<Mutex<LocalDb>>>,
    clients: HashMap<Option<Id>, HttpClient>,
    jobs: HashMap<JobId, Running>,
    tab_jobs: HashMap<TabId, JobId>,
    /// Spilled body of each tab's last response; deleted when replaced or
    /// when the tab closes.
    bodies: HashMap<TabId, PathBuf>,
    store: std::sync::mpsc::Sender<StoreMsg>,
    vault_path: PathBuf,
    keychain: Option<Arc<KeychainKey>>,
    kdf: KdfParams,
}

impl State {
    pub fn new(
        sink: EventSink,
        tx: mpsc::UnboundedSender<Msg>,
        services: crate::Services,
        rt: tokio::runtime::Handle,
    ) -> std::io::Result<Self> {
        let history = services.history.map(|db| Arc::new(Mutex::new(db)));
        let store = crate::store::spawn(sink.clone(), history.clone(), rt)?;
        Ok(Self {
            sink,
            tx,
            spill_dir: services.paths.tmp(),
            vault_path: services.paths.vault(),
            preview_limit: services.preview_limit,
            http: services.http,
            vault: services.vault,
            history,
            clients: HashMap::new(),
            jobs: HashMap::new(),
            tab_jobs: HashMap::new(),
            bodies: HashMap::new(),
            store,
            keychain: services.keychain.map(Arc::new),
            kdf: services.kdf,
        })
    }
}

/// Deletes spilled bodies left by an earlier run, then handles messages
/// until the runtime shuts down.
/// History kept: the newest entries, and none older than this.
const HISTORY_MAX_ENTRIES: usize = 5_000;
const HISTORY_MAX_AGE_MS: i64 = 30 * 24 * 60 * 60 * 1000;

pub(crate) async fn run(mut state: State, mut rx: mpsc::UnboundedReceiver<Msg>) {
    let dir = state.spill_dir.clone();
    let history = state.history.clone();
    let _ = tokio::task::spawn_blocking(move || {
        clean_spill_dir(&dir);
        if let Some(db) = history {
            prune_history(&db);
        }
    })
    .await;
    while let Some(msg) = rx.recv().await {
        state.handle(msg);
    }
}

/// Removes this app's spill files from `dir`; other files stay.
pub(crate) fn clean_spill_dir(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if bf_http::is_spill_file(&path) {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn prune_history(db: &Mutex<LocalDb>) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    let db = db.lock().unwrap_or_else(|p| p.into_inner());
    match db.prune_http(HISTORY_MAX_ENTRIES, HISTORY_MAX_AGE_MS, now) {
        Ok(n) if n > 0 => tracing::info!(removed = n, "history pruned"),
        Ok(_) => {}
        Err(e) => tracing::warn!(error = %e, "history pruning failed"),
    }
}

fn delete_body(path: &Path) {
    let _ = std::fs::remove_file(path);
}

impl State {
    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Send { job, request } => self.start_send(job, *request),
            Msg::Command(Command::Cancel(job)) => self.cancel(job),
            Msg::Command(Command::CloseTab(tab)) => self.close_tab(tab),
            Msg::Command(Command::SetVault(vault)) => self.vault = vault,
            Msg::Command(Command::LoadHistory { limit, before_id }) => {
                self.load_history(limit, before_id);
            }
            Msg::Command(Command::OpenWorkspace(root)) => self.store(StoreMsg::Open(root)),
            Msg::Command(Command::CreateWorkspace { root, name }) => {
                self.store(StoreMsg::Create { root, name });
            }
            Msg::Command(Command::LoadRecentWorkspaces) => self.store(StoreMsg::Recent),
            Msg::Command(Command::Save(item)) => self.store(StoreMsg::Save(item)),
            Msg::Command(Command::ImportPostman(path)) => self.store(StoreMsg::ImportPostman {
                path,
                vault: self.vault.clone(),
            }),
            Msg::Command(Command::UnlockVault { password, create }) => {
                self.unlock_vault(password, create);
            }
            Msg::Command(Command::PutSecret {
                tag,
                existing,
                kind,
                label,
                value,
            }) => self.put_secret(tag, existing, kind, label, value),
            Msg::VaultOpened(handle) => self.vault = Some(handle),
            Msg::Notify(event) => self.sink.emit(event),
            Msg::Job { job, tab, msg } => self.job_msg(job, tab, msg),
        }
    }

    fn store(&self, msg: StoreMsg) {
        if self.store.send(msg).is_err() {
            self.sink.emit(Event::WorkspaceError {
                message: "the workspace thread has stopped".into(),
            });
        }
    }

    fn unlock_vault(&self, password: Option<zeroize::Zeroizing<String>>, create: bool) {
        let (path, keychain, kdf) = (self.vault_path.clone(), self.keychain.clone(), self.kdf);
        let (sink, tx) = (self.sink.clone(), self.tx.clone());
        tokio::task::spawn_blocking(move || {
            let pw = password.as_ref().map(|p| p.as_str());
            match crate::vault::unlock(&path, keychain.as_ref(), pw, kdf, create) {
                Ok((handle, source)) => {
                    // Through the loop, in this order: a send right after
                    // the event already sees the vault.
                    let _ = tx.send(Msg::VaultOpened(handle));
                    let _ = tx.send(Msg::Notify(Event::Vault(VaultStatus::Unlocked { source })));
                }
                Err(status) => sink.emit(Event::Vault(status)),
            }
        });
    }

    fn put_secret(
        &self,
        tag: u64,
        existing: Option<bf_core::SecretId>,
        kind: bf_secrets::SecretKind,
        label: String,
        value: zeroize::Zeroizing<String>,
    ) {
        let sink = self.sink.clone();
        let Some(vault) = self.vault.clone() else {
            return sink.emit(Event::SecretFailed {
                tag,
                message: crate::Error::VaultLocked.to_string(),
            });
        };
        tokio::spawn(async move {
            let result = match existing {
                Some(id) => vault.update(id.clone(), value).await.map(|()| id),
                None => vault.insert(kind, label, value).await,
            };
            sink.emit(match result {
                Ok(id) => Event::SecretStored { tag, id },
                Err(e) => Event::SecretFailed {
                    tag,
                    message: e.to_string(),
                },
            });
        });
    }

    fn client(&mut self, workspace: Option<Id>) -> HttpClient {
        let config = self.http;
        self.clients
            .entry(workspace)
            .or_insert_with(|| HttpClient::new(config))
            .clone()
    }

    fn start_send(&mut self, job: JobId, request: SendRequest) {
        let tab = request.tab;
        if let Some(previous) = self.tab_jobs.get(&tab).copied() {
            self.cancel(previous);
        }
        let mut opts = SendOptions::new(&self.spill_dir);
        opts.preview_limit = self.preview_limit;
        opts.base_dir = request.workspace.as_ref().map(|w| w.root.clone());
        let ctx = JobCtx {
            job,
            tab,
            tx: self.tx.clone(),
            client: self.client(request.workspace.as_ref().map(|w| w.id)),
            vault: self.vault.clone(),
            history: self.history.clone(),
            opts,
        };
        // Never log the URL, headers, or body: any of them may hold a secret.
        tracing::info!(job = job.0, tab = tab.0, method = %request.request.method, "request started");
        let handle = tokio::spawn(job::send_request(ctx, request));
        self.jobs.insert(
            job,
            Running {
                tab,
                abort: handle.abort_handle(),
            },
        );
        self.tab_jobs.insert(tab, job);
    }

    /// Removes `job` from the registry; returns its tab if it was running.
    fn unregister(&mut self, job: JobId) -> Option<Running> {
        let running = self.jobs.remove(&job)?;
        if self.tab_jobs.get(&running.tab) == Some(&job) {
            self.tab_jobs.remove(&running.tab);
        }
        Some(running)
    }

    fn cancel(&mut self, job: JobId) {
        if let Some(running) = self.unregister(job) {
            // Aborting drops the request future: the connection closes and
            // a partly written spill file deletes itself (bf-http).
            running.abort.abort();
            tracing::info!(job = job.0, "request cancelled");
            self.sink.emit(Event::Cancelled {
                tab: running.tab,
                job,
            });
        }
    }

    fn close_tab(&mut self, tab: TabId) {
        if let Some(job) = self.tab_jobs.get(&tab).copied() {
            self.cancel(job);
        }
        if let Some(path) = self.bodies.remove(&tab) {
            delete_body(&path);
        }
    }

    fn job_msg(&mut self, job: JobId, tab: TabId, msg: JobMsg) {
        match msg {
            // These may follow the job's end.
            JobMsg::HistoryAdded(id) => {
                return self.sink.emit(Event::HistoryAdded { tab, job, id });
            }
            JobMsg::BackgroundError(message) => {
                return self.sink.emit(Event::BackgroundError { message });
            }
            _ => {}
        }
        if !self.jobs.contains_key(&job) {
            // Cancelled meanwhile: drop the report, and any file it made.
            if let JobMsg::Http(HttpEvent::Done(body)) = msg
                && let Some(path) = body.spill_file
            {
                delete_body(&path);
            }
            return;
        }
        match msg {
            JobMsg::Started { unresolved } => self.sink.emit(Event::Started {
                tab,
                job,
                unresolved,
            }),
            JobMsg::Http(event) => {
                match &event {
                    HttpEvent::Done(body) => {
                        tracing::info!(
                            job = job.0,
                            bytes = body.body_bytes,
                            ms = body.total.as_millis() as u64,
                            spilled = body.spill_file.is_some(),
                            "request done"
                        );
                        self.unregister(job);
                        if let Some(old) = self.bodies.remove(&tab) {
                            delete_body(&old);
                        }
                        if let Some(path) = &body.spill_file {
                            self.bodies.insert(tab, path.clone());
                        }
                    }
                    HttpEvent::Failed { error, .. } => {
                        tracing::info!(job = job.0, error = %error, "request failed");
                        self.unregister(job);
                    }
                    _ => {}
                }
                self.sink.emit(Event::Http { tab, job, event });
            }
            JobMsg::Failed(error) => {
                tracing::info!(job = job.0, error = %error, "request not sent");
                self.unregister(job);
                self.sink.emit(Event::RequestFailed { tab, job, error });
            }
            JobMsg::HistoryAdded(_) | JobMsg::BackgroundError(_) => {}
        }
    }

    fn load_history(&self, limit: usize, before_id: Option<i64>) {
        let Some(db) = self.history.clone() else {
            return self.sink.emit(Event::History { rows: Vec::new() });
        };
        let sink = self.sink.clone();
        tokio::task::spawn_blocking(move || {
            let db = db.lock().unwrap_or_else(|p| p.into_inner());
            match db.list_http(limit, before_id) {
                Ok(rows) => sink.emit(Event::History { rows }),
                Err(e) => sink.emit(Event::BackgroundError {
                    message: e.to_string(),
                }),
            }
        });
    }
}
