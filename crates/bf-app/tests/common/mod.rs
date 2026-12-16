//! Blocking HTTP/1.1 test server on 127.0.0.1 (thread per connection) and
//! helpers to drive a `Backend` without a window. No external network.
//!
//! Routes:
//! - `/echo`: 200, body = the request line and headers as received
//! - `/slow`: 200, 1 KiB every 20 ms until the client goes away; then
//!   reports on `closed`
//! - `/big?n=<bytes>`: 200 with `n` bytes

#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::Duration;

use bf_app::{Backend, Event, Services};
use bf_store::AppPaths;

pub struct Server {
    pub addr: SocketAddr,
    pub requests: mpsc::Receiver<String>,
    pub closed: mpsc::Receiver<()>,
}

impl Server {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (rtx, requests) = mpsc::channel();
        let (ctx, closed) = mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (rtx, ctx) = (rtx.clone(), ctx.clone());
                std::thread::spawn(move || connection(stream, &rtx, &ctx));
            }
        });
        Self {
            addr,
            requests,
            closed,
        }
    }

    pub fn base(&self) -> String {
        format!("http://{}", self.addr)
    }
}

fn connection(stream: TcpStream, requests: &mpsc::Sender<String>, closed: &mpsc::Sender<()>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut w = stream;
    loop {
        let mut head = String::new();
        let mut len = 0usize;
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            if line == "\r\n" {
                break;
            }
            if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                len = v.trim().parse().unwrap_or(0);
            }
            head.push_str(&line);
        }
        let mut body = vec![0; len];
        if reader.read_exact(&mut body).is_err() {
            return;
        }
        let target = head.split_whitespace().nth(1).unwrap_or("").to_owned();
        let _ = requests.send(head.clone());
        let path = target.split('?').next().unwrap_or("");
        let ok = match path {
            "/echo" => respond(&mut w, head.as_bytes()),
            "/big" => {
                let n: usize = target
                    .split_once("n=")
                    .and_then(|(_, v)| v.parse().ok())
                    .unwrap_or(0);
                respond(&mut w, &vec![b'x'; n])
            }
            "/slow" => {
                slow(&mut w, &mut reader);
                let _ = closed.send(());
                false
            }
            _ => respond(&mut w, b""),
        };
        if !ok {
            return;
        }
    }
}

fn respond(w: &mut TcpStream, body: &[u8]) -> bool {
    let head = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\ncontent-length: {}\r\n\r\n",
        body.len()
    );
    w.write_all(head.as_bytes()).is_ok() && w.write_all(body).is_ok()
}

fn slow(w: &mut TcpStream, reader: &mut BufReader<TcpStream>) {
    if w.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 100000000\r\n\r\n")
        .is_err()
    {
        return;
    }
    // A short read timeout doubles as the pacing timer: a read that returns
    // 0 or fails for another reason means the client closed.
    reader
        .get_ref()
        .set_read_timeout(Some(Duration::from_millis(20)))
        .unwrap();
    let chunk = [b's'; 1024];
    let mut b = [0u8; 64];
    loop {
        match reader.read(&mut b) {
            Ok(0) => return,
            Ok(_) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => return,
        }
        if w.write_all(&chunk).is_err() {
            return;
        }
    }
}

pub struct TempDir(pub std::path::PathBuf);

impl TempDir {
    pub fn new(tag: &str) -> Self {
        let d = std::env::temp_dir().join(format!("bf-app-{tag}-{}", bf_core::Id::new()));
        std::fs::create_dir_all(&d).unwrap();
        Self(d)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Services rooted in `dir`, no system proxy, in-memory history.
pub fn services(dir: &TempDir) -> Services {
    let mut s = Services::new(AppPaths::at(&dir.0));
    s.http.system_proxy = false;
    s.history = Some(bf_store::LocalDb::open_in_memory().unwrap());
    s
}

pub fn backend(services: Services) -> Backend {
    Backend::start(services, std::sync::Arc::new(|| {})).unwrap()
}

pub fn next_event(b: &Backend) -> Event {
    b.events()
        .recv_timeout(Duration::from_secs(10))
        .expect("no event in time")
}

/// Collects events until `stop` matches one (included in the result).
pub fn events_until(b: &Backend, mut stop: impl FnMut(&Event) -> bool) -> Vec<Event> {
    let mut out = Vec::new();
    loop {
        let e = next_event(b);
        let done = stop(&e);
        out.push(e);
        if done {
            return out;
        }
    }
}

/// No event arrives within `wait`.
pub fn assert_quiet(b: &Backend, wait: Duration) {
    if let Ok(e) = b.events().recv_timeout(wait) {
        panic!("unexpected event: {e:?}");
    }
}
