//! In-process HTTP/1.1 test server on 127.0.0.1. No external network.
//!
//! Routes (path only, query ignored unless noted):
//! - `/echo`: 200 `ok`
//! - `/login`: 200, sets cookie `session=abc123`
//! - `/redirect`: 302 to `/echo`
//! - `/stall`: never answers
//! - `/big?n=<bytes>`: 200 with `n` bytes of a repeating pattern
//! - `/trickle`: 200, then 1 KiB every 20 ms until the client goes away
//! - `/burst?n=<bytes>`: announces `2n` bytes, sends `n`, then waits for
//!   the client to go away
//!
//! Every parsed request goes to `received`; a closed connection on the
//! trickle and burst routes is reported on `closed`.

#![allow(dead_code)]

use std::net::SocketAddr;
use std::time::Duration;

use bf_core::{ResolvedAuth, ResolvedBody, ResolvedRequest, Settings};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

/// Byte `i` of a `/big` body.
pub fn pattern(i: u64) -> u8 {
    (i % 251) as u8
}

#[derive(Clone, Debug)]
pub struct Received {
    pub method: String,
    pub target: String,
    /// Names lowercased.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Received {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn header_count(&self, name: &str) -> usize {
        self.headers.iter().filter(|(k, _)| k == name).count()
    }
}

pub struct Server {
    pub addr: SocketAddr,
    pub received: mpsc::UnboundedReceiver<Received>,
    pub closed: mpsc::UnboundedReceiver<&'static str>,
}

impl Server {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (rtx, received) = mpsc::unbounded_channel();
        let (ctx, closed) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(connection(stream, rtx.clone(), ctx.clone()));
            }
        });
        Self {
            addr,
            received,
            closed,
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    pub async fn next_request(&mut self) -> Received {
        tokio::time::timeout(Duration::from_secs(10), self.received.recv())
            .await
            .expect("server got no request in time")
            .expect("server stopped")
    }
}

/// A plain GET with default settings.
pub fn get(url: String) -> ResolvedRequest {
    ResolvedRequest {
        method: "GET".into(),
        url,
        query: Vec::new(),
        headers: Vec::new(),
        body: ResolvedBody::None,
        auth: ResolvedAuth::None,
        settings: Settings::default(),
        unresolved: Vec::new(),
        has_secrets: false,
    }
}

/// A fresh temp folder, created.
pub fn temp_dir(tag: &str) -> std::path::PathBuf {
    let d = spill_dir(tag);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A fresh temp path, not created: `bf-http` creates it on the first spill.
pub fn spill_dir(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("bf-http-{tag}-{}", bf_core::Id::new()))
}

async fn connection(
    stream: TcpStream,
    received: mpsc::UnboundedSender<Received>,
    closed: mpsc::UnboundedSender<&'static str>,
) {
    let mut io = BufReader::new(stream);
    while let Some(req) = read_request(&mut io).await {
        let path = req.target.split('?').next().unwrap_or("").to_owned();
        let n = query_n(&req.target);
        let _ = received.send(req);
        let w = io.get_mut();
        let ok = match path.as_str() {
            "/echo" => respond(w, "200 OK", &[("content-type", "text/plain")], b"ok").await,
            "/login" => {
                respond(
                    w,
                    "200 OK",
                    &[("set-cookie", "session=abc123; Path=/")],
                    b"in",
                )
                .await
            }
            "/redirect" => respond(w, "302 Found", &[("location", "/echo")], b"").await,
            "/stall" => {
                tokio::time::sleep(Duration::from_secs(60)).await;
                false
            }
            "/big" => big(w, n).await,
            "/trickle" => {
                trickle(&mut io).await;
                let _ = closed.send("trickle");
                false
            }
            "/burst" => {
                burst(&mut io, n).await;
                let _ = closed.send("burst");
                false
            }
            _ => respond(w, "404 Not Found", &[], b"").await,
        };
        if !ok {
            return;
        }
    }
}

fn query_n(target: &str) -> u64 {
    target
        .split_once("n=")
        .and_then(|(_, v)| v.split('&').next())
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

async fn respond(w: &mut TcpStream, status: &str, headers: &[(&str, &str)], body: &[u8]) -> bool {
    let mut head = format!("HTTP/1.1 {status}\r\ncontent-length: {}\r\n", body.len());
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    w.write_all(head.as_bytes()).await.is_ok() && w.write_all(body).await.is_ok()
}

async fn big(w: &mut TcpStream, n: u64) -> bool {
    let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {n}\r\n\r\n");
    if w.write_all(head.as_bytes()).await.is_err() {
        return false;
    }
    // One reusable block; 251 divides nothing nice, so the block length is
    // a multiple of 251 to keep the pattern continuous.
    let block: Vec<u8> = (0..251 * 256).map(pattern).collect();
    let mut sent = 0u64;
    while sent < n {
        let take = (n - sent).min(block.len() as u64) as usize;
        if w.write_all(&block[..take]).await.is_err() {
            return false;
        }
        sent += take as u64;
    }
    true
}

/// Waits until the client closes the connection (read returns 0 or fails).
async fn until_closed<R: AsyncReadExt + Unpin>(r: &mut R) {
    let mut b = [0u8; 64];
    loop {
        match r.read(&mut b).await {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
    }
}

async fn trickle(io: &mut BufReader<TcpStream>) {
    let (mut rd, mut wr) = io.get_mut().split();
    let head = "HTTP/1.1 200 OK\r\ncontent-length: 100000000\r\n\r\n";
    if wr.write_all(head.as_bytes()).await.is_err() {
        return;
    }
    let chunk = [b'x'; 1024];
    let closed = until_closed(&mut rd);
    tokio::pin!(closed);
    loop {
        tokio::select! {
            () = &mut closed => return,
            () = tokio::time::sleep(Duration::from_millis(20)) => {
                if wr.write_all(&chunk).await.is_err() {
                    return;
                }
            }
        }
    }
}

async fn burst(io: &mut BufReader<TcpStream>, n: u64) {
    let w = io.get_mut();
    let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n", n * 2);
    if w.write_all(head.as_bytes()).await.is_err() {
        return;
    }
    let data = vec![b'b'; n as usize];
    if w.write_all(&data).await.is_err() {
        return;
    }
    until_closed(w).await;
}

async fn read_request(io: &mut BufReader<TcpStream>) -> Option<Received> {
    let mut line = String::new();
    if io.read_line(&mut line).await.ok()? == 0 {
        return None;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_owned();
    let target = parts.next()?.to_owned();
    let mut headers = Vec::new();
    loop {
        let mut h = String::new();
        if io.read_line(&mut h).await.ok()? == 0 {
            return None;
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        let (k, v) = h.split_once(':')?;
        headers.push((k.trim().to_ascii_lowercase(), v.trim().to_owned()));
    }
    let get = |name: &str| {
        headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v): &(String, String)| v.clone())
    };
    let mut body = Vec::new();
    if let Some(len) = get("content-length") {
        let len: usize = len.parse().ok()?;
        body.resize(len, 0);
        io.read_exact(&mut body).await.ok()?;
    } else if get("transfer-encoding").is_some_and(|v| v.contains("chunked")) {
        loop {
            let mut size = String::new();
            io.read_line(&mut size).await.ok()?;
            let size = usize::from_str_radix(size.trim(), 16).ok()?;
            let mut chunk = vec![0; size + 2];
            io.read_exact(&mut chunk).await.ok()?;
            if size == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..size]);
        }
    }
    Some(Received {
        method,
        target,
        headers,
        body,
    })
}
