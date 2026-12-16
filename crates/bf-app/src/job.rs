//! One `SendRequest` job: fetch secrets, resolve, send, record history.
//!
//! Every event goes to the command loop (as [`Msg::Job`]), never straight
//! to the UI, so the loop can drop events of a job it already cancelled.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bf_core::{
    Auth, SecretId, SecretValue, Variable, VariableSet, effective_auth, resolve_request,
};
use bf_http::{HttpClient, HttpEvent, RequestInfo, ResponseHead, SendOptions};
use bf_secrets::VaultHandle;
use bf_store::{HttpExchange, LocalDb, PREVIEW_LIMIT};
use tokio::sync::mpsc;
use zeroize::Zeroizing;

use crate::Error;
use crate::command::{JobId, SendRequest, TabId};
use crate::state::{JobMsg, Msg};

type Secrets = HashMap<SecretId, Zeroizing<String>>;

pub(crate) struct JobCtx {
    pub job: JobId,
    pub tab: TabId,
    pub tx: mpsc::UnboundedSender<Msg>,
    pub client: HttpClient,
    pub vault: Option<VaultHandle>,
    pub history: Option<Arc<Mutex<LocalDb>>>,
    pub opts: SendOptions,
}

impl JobCtx {
    fn post(&self, msg: JobMsg) {
        let _ = self.tx.send(Msg::Job {
            job: self.job,
            tab: self.tab,
            msg,
        });
    }
}

pub(crate) async fn send_request(ctx: JobCtx, send: SendRequest) {
    let secrets = match fetch_secrets(&send, ctx.vault.as_ref()).await {
        Ok(s) => s,
        Err(error) => return ctx.post(JobMsg::Failed(error)),
    };
    let resolved = with_variables(&send, |vars| {
        resolve_request(&send.request, &parent_auths(&send), vars, &secrets)
    });
    let resolved = match resolved {
        Ok(r) => r,
        Err(e) => return ctx.post(JobMsg::Failed(e.into())),
    };
    ctx.post(JobMsg::Started {
        unresolved: resolved.unresolved.clone(),
    });

    let started_at_ms = now_ms();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut record = Record::default();
    let forward = async {
        while let Some(event) = rx.recv().await {
            record.observe(&event);
            ctx.post(JobMsg::Http(event));
        }
    };
    tokio::join!(ctx.client.run(resolved, ctx.opts.clone(), tx), forward);

    if let Some(db) = ctx.history.clone()
        && record.sent.is_some()
    {
        let workspace_id = send.workspace.as_ref().map(|w| w.id.to_string());
        let request_id = send.request.id.to_string();
        let result = tokio::task::spawn_blocking(move || {
            record.insert(
                &db,
                started_at_ms,
                workspace_id.as_deref(),
                &request_id,
                &secrets,
            )
        })
        .await;
        match result {
            Ok(Ok(id)) => ctx.post(JobMsg::HistoryAdded(id)),
            Ok(Err(e)) => ctx.post(JobMsg::BackgroundError(e.to_string())),
            Err(e) => ctx.post(JobMsg::BackgroundError(format!("history task failed: {e}"))),
        }
    }
}

/// The scope stack for `send`: local, environment, folders (nearest
/// first), collection, globals.
fn with_variables<R>(send: &SendRequest, f: impl FnOnce(&VariableSet<'_>) -> R) -> R {
    let folder_vars: Vec<&[Variable]> = send
        .folders
        .iter()
        .map(|c| c.variables.as_slice())
        .collect();
    let vars = VariableSet::for_request(
        &send.local,
        send.environment.as_ref().map(|e| e.variables.as_slice()),
        &folder_vars,
        send.collection
            .as_ref()
            .map_or(&[][..], |c| c.variables.as_slice()),
        &send.globals,
    );
    f(&vars)
}

fn parent_auths(send: &SendRequest) -> Vec<&Auth> {
    send.folders
        .iter()
        .map(|f| &f.auth)
        .chain(send.collection.iter().map(|c| &c.auth))
        .collect()
}

/// Every secret the request can use: variables in scope plus the auth that
/// applies. Without a vault, any secret reference is an error.
async fn fetch_secrets(send: &SendRequest, vault: Option<&VaultHandle>) -> Result<Secrets, Error> {
    let mut ids = with_variables(send, |vars| vars.secret_ids());
    let auth_ref = match effective_auth(&send.request.auth, &parent_auths(send)) {
        Auth::Basic {
            password: SecretValue::Ref { secret },
            ..
        }
        | Auth::Bearer {
            token: SecretValue::Ref { secret },
        }
        | Auth::ApiKey {
            value: SecretValue::Ref { secret },
            ..
        } => Some(secret.clone()),
        _ => None,
    };
    if let Some(id) = auth_ref
        && !ids.contains(&id)
    {
        ids.push(id);
    }
    if ids.is_empty() {
        return Ok(Secrets::new());
    }
    let vault = vault.ok_or(Error::VaultLocked)?;
    Ok(vault.get_many(ids).await?)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn millis(d: Duration) -> i64 {
    i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
}

/// What history needs, collected from the events as they pass.
#[derive(Default)]
struct Record {
    sent: Option<RequestInfo>,
    head: Option<ResponseHead>,
    preview: Option<Vec<u8>>,
    body_bytes: Option<u64>,
    duration: Option<Duration>,
    error: Option<String>,
}

impl Record {
    fn observe(&mut self, event: &HttpEvent) {
        match event {
            HttpEvent::Sent(info) => self.sent = Some(info.clone()),
            HttpEvent::Head(head) => self.head = Some(head.clone()),
            HttpEvent::Progress { .. } => {}
            HttpEvent::Done(body) => {
                // History keeps 64 KiB; copy no more than that.
                let n = body.preview.len().min(PREVIEW_LIMIT);
                self.preview = Some(body.preview[..n].to_vec());
                self.body_bytes = Some(body.body_bytes);
                self.duration = Some(body.total);
            }
            HttpEvent::Failed { error, elapsed } => {
                self.error = Some(error.to_string());
                self.duration = Some(*elapsed);
            }
        }
    }

    fn insert(
        &self,
        db: &Mutex<LocalDb>,
        started_at_ms: i64,
        workspace_id: Option<&str>,
        request_id: &str,
        secrets: &Secrets,
    ) -> Result<i64, Error> {
        let Some(sent) = &self.sent else {
            return Err(Error::Task("nothing was sent".into()));
        };
        let secret_values: Vec<&str> = secrets.values().map(|s| s.as_str()).collect();
        let exchange = HttpExchange {
            workspace_id,
            request_id: Some(request_id),
            started_at_ms,
            method: &sent.method,
            url: &sent.url,
            request_headers: &sent.headers,
            request_body: sent.body_text.as_deref(),
            status: self.head.as_ref().map(|h| h.status),
            duration_ms: self.duration.map(millis),
            ttfb_ms: self.head.as_ref().map(|h| millis(h.ttfb)),
            response_bytes: self
                .body_bytes
                .map(|b| i64::try_from(b).unwrap_or(i64::MAX)),
            response_headers: self.head.as_ref().map_or(&[], |h| h.headers.as_slice()),
            response_preview: self.preview.as_deref(),
            error: self.error.as_deref(),
        };
        let db = db.lock().unwrap_or_else(|p| p.into_inner());
        Ok(db.insert_http(&exchange, &secret_values)?)
    }
}
