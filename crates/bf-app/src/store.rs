//! Workspace file operations on one dedicated `bf-store` thread, in the
//! order the UI sent them. After every change the workspace is reloaded
//! and sent whole (`Event::WorkspaceLoaded`), so the UI never has to guess
//! file names after a rename.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use bf_store::{LocalDb, Workspace};

use crate::command::{Event, SaveItem};
use crate::state::EventSink;

pub(crate) enum StoreMsg {
    Open(PathBuf),
    Create {
        root: PathBuf,
        name: String,
    },
    Recent,
    Save(Box<SaveItem>),
    ImportPostman {
        path: PathBuf,
        vault: Option<bf_secrets::VaultHandle>,
    },
}

pub(crate) fn spawn(
    sink: EventSink,
    history: Option<Arc<Mutex<LocalDb>>>,
    rt: tokio::runtime::Handle,
) -> std::io::Result<mpsc::Sender<StoreMsg>> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("bf-store".into())
        .spawn(move || {
            let mut worker = Worker {
                sink,
                history,
                root: None,
                rt,
            };
            for msg in rx {
                worker.handle(msg);
            }
        })?;
    Ok(tx)
}

struct Worker {
    sink: EventSink,
    history: Option<Arc<Mutex<LocalDb>>>,
    /// The open workspace; saves apply to it.
    root: Option<PathBuf>,
    /// For vault calls during import (this is a plain thread).
    rt: tokio::runtime::Handle,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

impl Worker {
    fn handle(&mut self, msg: StoreMsg) {
        match msg {
            StoreMsg::Open(root) => {
                let result = Workspace::open(&root);
                self.loaded(root, result);
            }
            StoreMsg::Create { root, name } => {
                let result = Workspace::create(&root, &name);
                self.loaded(root, result);
            }
            StoreMsg::Recent => self.recent(),
            StoreMsg::Save(item) => self.save(*item),
            StoreMsg::ImportPostman { path, vault } => self.import(&path, vault.as_ref()),
        }
    }

    fn error(&self, message: String) {
        self.sink.emit(Event::WorkspaceError { message });
    }

    fn loaded(&mut self, root: PathBuf, result: Result<Workspace, bf_store::Error>) {
        match result {
            Ok(ws) => {
                if let Some(db) = &self.history {
                    let db = db.lock().unwrap_or_else(|p| p.into_inner());
                    let _ =
                        db.touch_recent_workspace(&root.to_string_lossy(), &ws.file.name, now_ms());
                }
                self.root = Some(root);
                self.sink.emit(Event::WorkspaceLoaded {
                    workspace: Box::new(ws),
                });
            }
            Err(e) => {
                tracing::warn!(error = %e, "workspace load failed");
                self.error(e.to_string());
            }
        }
    }

    fn recent(&self) {
        let items = match &self.history {
            Some(db) => {
                let db = db.lock().unwrap_or_else(|p| p.into_inner());
                match db.recent_workspaces(20) {
                    Ok(items) => items,
                    Err(e) => return self.error(e.to_string()),
                }
            }
            None => Vec::new(),
        };
        self.sink.emit(Event::RecentWorkspaces { items });
    }

    fn import(&mut self, path: &Path, vault: Option<&bf_secrets::VaultHandle>) {
        let Some(root) = self.root.clone() else {
            return self.error("Open a workspace before importing".into());
        };
        match crate::import::postman(&root, path, vault, &self.rt) {
            Ok((summary, notes)) => {
                tracing::info!("postman import written");
                self.sink.emit(Event::Imported { summary, notes });
            }
            Err(message) => {
                tracing::warn!(error = %message, "postman import failed");
                self.error(message);
            }
        }
        let result = Workspace::open(&root);
        self.loaded(root, result);
    }

    fn save(&mut self, item: SaveItem) {
        let Some(root) = self.root.clone() else {
            return self.error("no workspace is open".into());
        };
        if let Err(e) = apply(&root, item) {
            tracing::warn!(error = %e, "workspace save failed");
            self.error(e.to_string());
        }
        // Reload either way: after a partial failure the files on disk are
        // the truth.
        let result = Workspace::open(&root);
        self.loaded(root, result);
    }
}

fn apply(root: &Path, item: SaveItem) -> Result<(), bf_store::Error> {
    use bf_store::*;
    match item {
        SaveItem::Request {
            parent_dir,
            request,
            current_path,
        } => {
            save_request(&parent_dir, &request, current_path.as_deref())?;
        }
        SaveItem::NewRequest { parent, request } => {
            save_request(&parent.dir, &request, None)?;
            let mut meta = parent.meta;
            meta.order.push(request.id);
            save_container(&parent.dir, parent.is_collection, &meta)?;
        }
        SaveItem::Container {
            dir,
            is_collection,
            meta,
        } => {
            save_container(&dir, is_collection, &meta)?;
        }
        SaveItem::NewCollection { name } => {
            create_collection(root, &name)?;
        }
        SaveItem::NewFolder { parent, name } => {
            let folder = create_folder(&parent.dir, &name)?;
            let mut meta = parent.meta;
            meta.order.push(folder.meta.id);
            save_container(&parent.dir, parent.is_collection, &meta)?;
        }
        SaveItem::Environment {
            environment,
            current_path,
        } => {
            save_environment(root, &environment, current_path.as_deref())?;
        }
        SaveItem::Globals(globals) => save_globals(root, &globals)?,
        SaveItem::WorkspaceFile(file) => save_workspace_file(root, &file)?,
        SaveItem::DeleteFile(path) => delete_file(&path)?,
        SaveItem::DeleteContainer(dir) => delete_container(&dir)?,
    }
    Ok(())
}
