//! A 64 MiB body streams with flat memory: the heap grows by about the
//! preview cap, not by the body size (M1 exit criterion, ADR-005 rule 1).
//!
//! Its own test binary, with one test, so the counting allocator sees no
//! other test's allocations.

mod common;

use std::alloc::System;
use std::io::{Read, Seek, SeekFrom};
use std::time::Duration;

use bf_http::{ClientConfig, HttpClient, HttpEvent, ResponseBody, SendOptions};
use cap::Cap;
use common::{Server, get, pattern, spill_dir};

#[global_allocator]
static ALLOC: Cap<System> = Cap::new(System, usize::MAX);

const BODY: u64 = 64 * 1024 * 1024;
const MIB: usize = 1024 * 1024;
/// Client, server, spill-file, and channel buffers on top of the preview
/// (measured ~1.0-1.4 MiB on Windows, 2026-12-16).
const SLACK: usize = 3 * MIB;

async fn download(client: &HttpClient, url: String, preview_limit: usize) -> (ResponseBody, usize) {
    let mut o = SendOptions::new(spill_dir("ram"));
    o.preview_limit = preview_limit;
    let before = ALLOC.allocated();
    let mut running = client.spawn(&tokio::runtime::Handle::current(), get(url), o);
    let mut done = None;
    let run = async {
        while let Some(ev) = running.next().await {
            match ev {
                HttpEvent::Done(b) => done = Some(b),
                HttpEvent::Failed { error, .. } => panic!("{error}"),
                _ => {}
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(120), run)
        .await
        .expect("download did not finish in time");
    (done.expect("no Done event"), before)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn streams_64_mib_with_flat_memory() {
    let server = Server::start().await;
    let client = HttpClient::new(ClientConfig {
        system_proxy: false,
    });
    let url = server.url(&format!("/big?n={BODY}"));

    // Warm up the connection pool so its buffers are in the baseline.
    let _ = download(&client, server.url("/big?n=10"), 1024).await;

    // Small cap first: the allocator's peak only goes up, so the run with
    // the larger cap must come second.
    for limit in [MIB, bf_http::DEFAULT_PREVIEW_LIMIT] {
        let (body, before) = download(&client, url.clone(), limit).await;
        let peak = ALLOC.max_allocated();
        let growth = peak.saturating_sub(before);
        println!("cap {limit}: heap grew by {growth} bytes");
        assert!(
            growth < limit + SLACK,
            "cap {limit}: heap grew by {growth} bytes for a {BODY}-byte body"
        );
        assert_eq!(body.body_bytes, BODY);
        assert_eq!(body.preview.len(), limit);
        let file = body.spill_file.expect("body should spill");
        assert_eq!(std::fs::metadata(&file).unwrap().len(), BODY);
        // Spot-check the file at the cap boundary and the end, without
        // reading it into memory (that would raise the peak).
        let mut f = std::fs::File::open(&file).unwrap();
        for i in [0, limit as u64 - 1, limit as u64, BODY - 1] {
            let mut b = [0u8];
            f.seek(SeekFrom::Start(i)).unwrap();
            f.read_exact(&mut b).unwrap();
            assert_eq!(b[0], pattern(i), "byte {i}");
        }
        drop(f);
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }
}
