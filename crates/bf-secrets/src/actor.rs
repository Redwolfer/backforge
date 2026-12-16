//! Single owner of the open vault. Runs on its own thread so keychain and
//! file access are never concurrent; async callers talk to it via a handle.

use std::collections::HashMap;
use std::sync::mpsc;
use std::thread;

use bf_core::SecretId;
use tokio::sync::oneshot;
use zeroize::Zeroizing;

use crate::Error;
use crate::vault::{SecretKind, SecretMeta, Vault};

enum Msg {
    GetMany(
        Vec<SecretId>,
        oneshot::Sender<HashMap<SecretId, Zeroizing<String>>>,
    ),
    Insert {
        kind: SecretKind,
        label: String,
        value: Zeroizing<String>,
        reply: oneshot::Sender<Result<SecretId, Error>>,
    },
    Update {
        id: SecretId,
        value: Zeroizing<String>,
        reply: oneshot::Sender<Result<(), Error>>,
    },
    Remove(SecretId, oneshot::Sender<Result<bool, Error>>),
    List(oneshot::Sender<Vec<SecretMeta>>),
}

/// Cheap to clone; every clone talks to the same vault thread. The thread
/// ends when the last handle is dropped.
#[derive(Clone)]
pub struct VaultHandle {
    tx: mpsc::Sender<Msg>,
}

impl std::fmt::Debug for VaultHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("VaultHandle")
    }
}

impl VaultHandle {
    /// Moves the unlocked vault onto a dedicated `bf-vault` thread.
    pub fn spawn(vault: Vault) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel::<Msg>();
        thread::Builder::new()
            .name("bf-vault".into())
            .spawn(move || run(vault, rx))?;
        Ok(Self { tx })
    }

    /// Values for the given ids; unknown ids are left out. The result
    /// implements `bf_core::SecretSource`.
    pub async fn get_many(
        &self,
        ids: Vec<SecretId>,
    ) -> Result<HashMap<SecretId, Zeroizing<String>>, Error> {
        let (reply, rx) = oneshot::channel();
        self.send(Msg::GetMany(ids, reply))?;
        rx.await.map_err(|_| Error::ActorStopped)
    }

    /// Stores a new secret, saves the vault, returns the new id.
    pub async fn insert(
        &self,
        kind: SecretKind,
        label: impl Into<String>,
        value: Zeroizing<String>,
    ) -> Result<SecretId, Error> {
        let (reply, rx) = oneshot::channel();
        self.send(Msg::Insert {
            kind,
            label: label.into(),
            value,
            reply,
        })?;
        rx.await.map_err(|_| Error::ActorStopped)?
    }

    /// Replaces a secret's value and saves.
    pub async fn update(&self, id: SecretId, value: Zeroizing<String>) -> Result<(), Error> {
        let (reply, rx) = oneshot::channel();
        self.send(Msg::Update { id, value, reply })?;
        rx.await.map_err(|_| Error::ActorStopped)?
    }

    /// Removes a secret and saves; returns whether it existed.
    pub async fn remove(&self, id: SecretId) -> Result<bool, Error> {
        let (reply, rx) = oneshot::channel();
        self.send(Msg::Remove(id, reply))?;
        rx.await.map_err(|_| Error::ActorStopped)?
    }

    /// All secrets without values.
    pub async fn list(&self) -> Result<Vec<SecretMeta>, Error> {
        let (reply, rx) = oneshot::channel();
        self.send(Msg::List(reply))?;
        rx.await.map_err(|_| Error::ActorStopped)
    }

    fn send(&self, msg: Msg) -> Result<(), Error> {
        self.tx.send(msg).map_err(|_| Error::ActorStopped)
    }
}

fn run(mut vault: Vault, rx: mpsc::Receiver<Msg>) {
    // A failed send only means the caller stopped waiting; ignore it.
    for msg in rx {
        match msg {
            Msg::GetMany(ids, reply) => {
                let _ = reply.send(vault.get_many(&ids));
            }
            Msg::Insert {
                kind,
                label,
                value,
                reply,
            } => {
                let id = vault.insert(kind, &label, &value);
                let result = match vault.save() {
                    Ok(()) => Ok(id),
                    Err(e) => {
                        vault.remove(&id);
                        Err(e)
                    }
                };
                let _ = reply.send(result);
            }
            Msg::Update { id, value, reply } => {
                let _ = reply.send(vault.update(&id, &value).and_then(|()| vault.save()));
            }
            Msg::Remove(id, reply) => {
                let existed = vault.remove(&id);
                let result = if existed {
                    vault.save().map(|()| true)
                } else {
                    Ok(false)
                };
                let _ = reply.send(result);
            }
            Msg::List(reply) => {
                let _ = reply.send(vault.list());
            }
        }
    }
}
