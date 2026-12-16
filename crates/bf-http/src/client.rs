//! The client: one `reqwest::Client` per settings combination, sharing a
//! cookie jar, and the send loop that turns a response into events.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use bf_core::ResolvedRequest;
use reqwest::cookie::{CookieStore, Jar};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::body::BodySink;
use crate::prepare::{self, ClientKey};
use crate::{Error, HttpEvent, ResponseBody, ResponseHead, SendOptions};

/// Redirects followed before giving up.
const MAX_REDIRECTS: usize = 10;

/// Client-wide options.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientConfig {
    /// Use the OS proxy settings (and `HTTP_PROXY`-style variables).
    pub system_proxy: bool,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self { system_proxy: true }
    }
}

/// Sends requests. Cheap to clone; clones share connections and cookies.
/// Use one per workspace so cookies do not leak between workspaces.
#[derive(Clone)]
pub struct HttpClient {
    inner: Arc<Inner>,
}

struct Inner {
    config: ClientConfig,
    jar: Arc<Jar>,
    clients: Mutex<[Option<reqwest::Client>; 8]>,
}

impl Default for HttpClient {
    fn default() -> Self {
        Self::new(ClientConfig::default())
    }
}

impl HttpClient {
    pub fn new(config: ClientConfig) -> Self {
        Self {
            inner: Arc::new(Inner {
                config,
                jar: Arc::new(Jar::default()),
                clients: Mutex::new(Default::default()),
            }),
        }
    }

    fn client(&self, key: ClientKey) -> Result<reqwest::Client, Error> {
        let mut clients = self
            .inner
            .clients
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let slot = &mut clients[key.index()];
        if let Some(c) = slot {
            return Ok(c.clone());
        }
        let mut b = reqwest::Client::builder()
            .cookie_provider(self.inner.jar.clone())
            .redirect(if key.follow_redirects {
                reqwest::redirect::Policy::limited(MAX_REDIRECTS)
            } else {
                reqwest::redirect::Policy::none()
            })
            .tls_danger_accept_invalid_certs(!key.verify_tls)
            .gzip(key.auto_headers)
            .brotli(key.auto_headers)
            .deflate(key.auto_headers);
        if !self.inner.config.system_proxy {
            b = b.no_proxy();
        }
        let c = b
            .build()
            .map_err(|e| Error::Client(e.without_url().to_string()))?;
        *slot = Some(c.clone());
        Ok(c)
    }

    /// Sends `request` and reports every step on `events`. Returns after
    /// `Done` or `Failed` was sent, or early if the receiver is gone.
    ///
    /// Cancel by dropping this future or aborting its task: the connection
    /// closes and a partly written spill file is deleted.
    pub async fn run(
        &self,
        request: ResolvedRequest,
        opts: SendOptions,
        events: mpsc::UnboundedSender<HttpEvent>,
    ) {
        let start = Instant::now();
        if let Err(error) = self.exchange(request, &opts, &events, start).await {
            let _ = events.send(HttpEvent::Failed {
                error,
                elapsed: start.elapsed(),
            });
        }
    }

    /// Runs [`HttpClient::run`] as a task on `runtime`.
    pub fn spawn(
        &self,
        runtime: &tokio::runtime::Handle,
        request: ResolvedRequest,
        opts: SendOptions,
    ) -> RunningRequest {
        let (tx, rx) = mpsc::unbounded_channel();
        let client = self.clone();
        let task = runtime.spawn(async move { client.run(request, opts, tx).await });
        RunningRequest { events: rx, task }
    }

    async fn exchange(
        &self,
        request: ResolvedRequest,
        opts: &SendOptions,
        events: &mpsc::UnboundedSender<HttpEvent>,
        start: Instant,
    ) -> Result<(), Error> {
        let draft = prepare::draft(request, opts).await?;
        let client = self.client(draft.key)?;
        let cookies = draft_cookies(&self.inner.jar, &draft);
        let prepare::Prepared {
            request,
            info,
            masked_param,
        } = prepare::finish(draft, &client, cookies)?;

        if events.send(HttpEvent::Sent(info)).is_err() {
            return Ok(());
        }

        let mut response = client.execute(request).await.map_err(Error::from_reqwest)?;
        let ttfb = start.elapsed();

        let mut header_bytes = 2u64; // blank line after the headers
        let headers = response
            .headers()
            .iter()
            .map(|(k, v)| {
                header_bytes += (k.as_str().len() + v.len() + 4) as u64;
                (
                    k.as_str().to_owned(),
                    String::from_utf8_lossy(v.as_bytes()).into_owned(),
                )
            })
            .collect();
        let status = response.status();
        let head = ResponseHead {
            status: status.as_u16(),
            reason: status.canonical_reason(),
            version: version_name(response.version()),
            headers,
            final_url: prepare::mask_query_param(response.url(), masked_param.as_deref()),
            ttfb,
        };
        if events.send(HttpEvent::Head(head)).is_err() {
            return Ok(());
        }

        let mut sink = BodySink::new(
            opts.preview_limit,
            &opts.spill_dir,
            response.content_length(),
        );
        let mut last_progress = Instant::now();
        while let Some(chunk) = response.chunk().await.map_err(Error::from_reqwest)? {
            sink.push(&chunk).await?;
            if last_progress.elapsed() >= opts.progress_interval {
                last_progress = Instant::now();
                if events
                    .send(HttpEvent::Progress {
                        bytes: sink.total(),
                    })
                    .is_err()
                {
                    return Ok(());
                }
            }
        }
        drop(response);
        let (preview, spill_file, body_bytes) = sink.finish().await?;
        let body = ResponseBody {
            preview,
            spill_file,
            body_bytes,
            header_bytes,
            total: start.elapsed(),
        };
        if let Err(mpsc::error::SendError(HttpEvent::Done(body))) =
            events.send(HttpEvent::Done(body))
        {
            // Nobody will clean up the file: do it here.
            if let Some(p) = body.spill_file {
                let _ = std::fs::remove_file(p);
            }
        }
        Ok(())
    }
}

fn draft_cookies(jar: &Jar, draft: &prepare::Draft) -> Option<reqwest::header::HeaderValue> {
    jar.cookies(draft.url())
}

fn version_name(v: reqwest::Version) -> &'static str {
    match v {
        reqwest::Version::HTTP_09 => "HTTP/0.9",
        reqwest::Version::HTTP_10 => "HTTP/1.0",
        reqwest::Version::HTTP_11 => "HTTP/1.1",
        reqwest::Version::HTTP_2 => "HTTP/2",
        reqwest::Version::HTTP_3 => "HTTP/3",
        _ => "HTTP/?",
    }
}

/// A request running as its own task. Dropping it cancels the request.
pub struct RunningRequest {
    pub events: mpsc::UnboundedReceiver<HttpEvent>,
    task: JoinHandle<()>,
}

impl RunningRequest {
    /// Cancels the request; no more events arrive after the task stops.
    pub fn abort(&self) {
        self.task.abort();
    }

    /// Handle for a job registry that cancels without owning the events.
    pub fn abort_handle(&self) -> tokio::task::AbortHandle {
        self.task.abort_handle()
    }

    /// Waits for the next event; `None` once the exchange is over.
    pub async fn next(&mut self) -> Option<HttpEvent> {
        self.events.recv().await
    }
}

impl Drop for RunningRequest {
    fn drop(&mut self) {
        self.task.abort();
    }
}
