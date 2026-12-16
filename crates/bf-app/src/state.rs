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
use bf_secrets::VaultHandle;
use bf_store::LocalDb;
use tokio::sync::mpsc;
use tokio::task::AbortHandle;

use crate::command::{Command, Event, JobId, SendRequest, TabId};
use crate::job::{self, JobCtx};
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
    fn emit(&self, event: Event) {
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
}

impl State {
    pub fn new(sink: EventSink, tx: mpsc::UnboundedSender<Msg>, services: crate::Services) -> Self {
        Self {
            sink,
            tx,
            spill_dir: services.paths.tmp(),
            preview_limit: services.preview_limit,
            http: services.http,
            vault: services.vault,
            history: services.history.map(|db| Arc::new(Mutex::new(db))),
            clients: HashMap::new(),
            jobs: HashMap::new(),
            tab_jobs: HashMap::new(),
            bodies: HashMap::new(),
        }
    }
}

/// Deletes spilled bodies left by an earlier run, then handles messages
/// until the runtime shuts down.
pub(crate) async fn run(mut state: State, mut rx: mpsc::UnboundedReceiver<Msg>) {
    let dir = state.spill_dir.clone();
    let _ = tokio::task::spawn_blocking(move || clean_spill_dir(&dir)).await;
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
            Msg::Job { job, tab, msg } => self.job_msg(job, tab, msg),
        }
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
                        self.unregister(job);
                        if let Some(old) = self.bodies.remove(&tab) {
                            delete_body(&old);
                        }
                        if let Some(path) = &body.spill_file {
                            self.bodies.insert(tab, path.clone());
                        }
                    }
                    HttpEvent::Failed { .. } => {
                        self.unregister(job);
                    }
                    _ => {}
                }
                self.sink.emit(Event::Http { tab, job, event });
            }
            JobMsg::Failed(error) => {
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
