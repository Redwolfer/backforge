//! End-to-end sends against the in-process test server (`common`).

mod common;

use std::time::Duration;

use bf_core::{
    ApiKeyLocation, ResolvedAuth, ResolvedBody, ResolvedFormPart, ResolvedFormRow, ResolvedRequest,
};
use bf_http::{
    ClientConfig, Error, HttpClient, HttpEvent, MASK, RequestInfo, ResponseBody, ResponseHead,
    SendOptions,
};
use common::{Server, get, pattern, spill_dir, temp_dir};
use zeroize::Zeroizing;

fn client() -> HttpClient {
    HttpClient::new(ClientConfig {
        system_proxy: false,
    })
}

fn opts(tag: &str) -> SendOptions {
    let mut o = SendOptions::new(spill_dir(tag));
    o.progress_interval = Duration::ZERO;
    o
}

/// Everything one exchange reported.
#[derive(Debug, Default)]
struct Outcome {
    sent: Option<RequestInfo>,
    head: Option<ResponseHead>,
    progress: Vec<u64>,
    done: Option<ResponseBody>,
    failed: Option<Error>,
}

async fn send_with(c: &HttpClient, req: ResolvedRequest, o: SendOptions) -> Outcome {
    let mut running = c.spawn(&tokio::runtime::Handle::current(), req, o);
    let mut out = Outcome::default();
    let collect = async {
        while let Some(ev) = running.next().await {
            match ev {
                HttpEvent::Sent(i) => out.sent = Some(i),
                HttpEvent::Head(h) => out.head = Some(h),
                HttpEvent::Progress { bytes } => out.progress.push(bytes),
                HttpEvent::Done(b) => out.done = Some(b),
                HttpEvent::Failed { error, .. } => out.failed = Some(error),
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(20), collect)
        .await
        .expect("exchange did not finish in time");
    out
}

async fn send(req: ResolvedRequest) -> Outcome {
    send_with(&client(), req, opts("send")).await
}

fn sent_header<'a>(info: &'a RequestInfo, name: &str) -> Option<&'a str> {
    info.headers
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

fn secret(s: &str) -> Zeroizing<String> {
    Zeroizing::new(s.to_owned())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn get_with_query_headers_and_auto_headers() {
    let mut server = Server::start().await;
    let mut req = get(server.url("/echo"));
    req.query = vec![
        ("q".into(), "a b&c".into()),
        ("empty".into(), String::new()),
    ];
    req.headers = vec![
        ("X-Trace".into(), "t-1".into()),
        ("X-Multi".into(), "1".into()),
        ("X-Multi".into(), "2".into()),
        ("  ".into(), "skipped".into()),
    ];
    let out = send(req).await;
    assert!(out.failed.is_none(), "{:?}", out.failed);
    let got = server.next_request().await;
    assert_eq!(got.method, "GET");
    assert_eq!(got.target, "/echo?q=a+b%26c&empty=");
    assert_eq!(got.header("x-trace"), Some("t-1"));
    assert_eq!(got.header_count("x-multi"), 2);
    assert_eq!(got.header("accept"), Some("*/*"));

    // Every header the server saw is reported as sent, with the same value.
    let info = out.sent.unwrap();
    assert_eq!(info.method, "GET");
    assert!(info.url.ends_with("/echo?q=a+b%26c&empty="));
    for (k, v) in &got.headers {
        let reported: Vec<&str> = info
            .headers
            .iter()
            .filter(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
            .collect();
        assert!(
            reported.contains(&v.as_str()),
            "{k}: {v} not in {reported:?}"
        );
    }
    assert_eq!(
        got.headers.len(),
        info.headers.len(),
        "{:?} vs {:?}",
        got.headers,
        info.headers
    );

    let head = out.head.unwrap();
    assert_eq!(head.status, 200);
    assert_eq!(head.reason, Some("OK"));
    assert_eq!(head.version, "HTTP/1.1");
    assert!(head.final_url.ends_with("/echo?q=a+b%26c&empty="));
    assert!(
        head.headers
            .iter()
            .any(|(k, v)| k == "content-type" && v == "text/plain")
    );
    let body = out.done.unwrap();
    assert_eq!(body.preview, b"ok");
    assert!(!body.is_truncated());
    assert_eq!(body.body_bytes, 2);
    assert!(body.header_bytes > 0);
    assert!(body.total >= head.ttfb);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn auto_headers_off_sends_no_defaults() {
    let mut server = Server::start().await;
    let mut req = get(server.url("/echo"));
    req.method = "POST".into();
    req.settings.auto_headers = false;
    req.body = ResolvedBody::Raw {
        content_type: "application/json",
        text: "{}".into(),
    };
    let out = send(req).await;
    assert!(out.failed.is_none(), "{:?}", out.failed);
    let got = server.next_request().await;
    assert_eq!(got.header("accept-encoding"), None);
    assert_eq!(got.header("content-type"), None);
    // reqwest always adds `accept: */*`; it is reported, not hidden.
    assert_eq!(got.header("accept"), Some("*/*"));
    let info = out.sent.unwrap();
    assert_eq!(sent_header(&info, "accept-encoding"), None);
    assert_eq!(sent_header(&info, "accept"), Some("*/*"));
    assert_eq!(got.body, b"{}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn raw_body_gets_default_content_type_unless_set() {
    let mut server = Server::start().await;
    let mut req = get(server.url("/echo"));
    req.method = "POST".into();
    req.body = ResolvedBody::Raw {
        content_type: "application/json",
        text: r#"{"a":1}"#.into(),
    };
    let out = send(req.clone()).await;
    let got = server.next_request().await;
    assert_eq!(got.header("content-type"), Some("application/json"));
    assert_eq!(got.header("content-length"), Some("7"));
    assert_eq!(got.body, br#"{"a":1}"#);
    let info = out.sent.unwrap();
    assert_eq!(info.body_text.as_deref(), Some(r#"{"a":1}"#));
    assert_eq!(sent_header(&info, "content-length"), Some("7"));

    req.headers = vec![("Content-Type".into(), "application/vnd.x+json".into())];
    send(req).await;
    let got = server.next_request().await;
    assert_eq!(got.header("content-type"), Some("application/vnd.x+json"));
    assert_eq!(got.header_count("content-type"), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn urlencoded_body() {
    let mut server = Server::start().await;
    let mut req = get(server.url("/echo"));
    req.method = "POST".into();
    req.body = ResolvedBody::Urlencoded(vec![
        ("name".into(), "Ada Lovelace".into()),
        ("tags".into(), "a&b=c".into()),
    ]);
    let out = send(req).await;
    let got = server.next_request().await;
    assert_eq!(
        got.header("content-type"),
        Some("application/x-www-form-urlencoded")
    );
    assert_eq!(got.body, b"name=Ada+Lovelace&tags=a%26b%3Dc");
    assert_eq!(
        out.sent.unwrap().body_text.as_deref(),
        Some("name=Ada+Lovelace&tags=a%26b%3Dc")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn multipart_form_with_text_and_file() {
    let mut server = Server::start().await;
    let dir = temp_dir("multipart");
    std::fs::write(dir.join("hello.txt"), b"file contents here").unwrap();
    let mut req = get(server.url("/echo"));
    req.method = "POST".into();
    // A hand-written content type would break the boundary: it is replaced.
    req.headers = vec![("Content-Type".into(), "text/plain".into())];
    req.body = ResolvedBody::FormData(vec![
        ResolvedFormRow {
            key: "title".into(),
            part: ResolvedFormPart::Text("hi there".into()),
            content_type: None,
        },
        ResolvedFormRow {
            key: "meta".into(),
            part: ResolvedFormPart::Text("{}".into()),
            content_type: Some("application/json".into()),
        },
        ResolvedFormRow {
            key: "upload".into(),
            part: ResolvedFormPart::File(Some("hello.txt".into())),
            content_type: None,
        },
        ResolvedFormRow {
            key: "unset".into(),
            part: ResolvedFormPart::File(None),
            content_type: None,
        },
    ]);
    let mut o = opts("multipart");
    o.base_dir = Some(dir.clone());
    let out = send_with(&client(), req, o).await;
    assert!(out.failed.is_none(), "{:?}", out.failed);
    let got = server.next_request().await;
    let ct = got.header("content-type").unwrap();
    assert!(ct.starts_with("multipart/form-data; boundary="), "{ct}");
    assert_eq!(got.header_count("content-type"), 1);
    assert_eq!(
        got.header("content-length").unwrap(),
        got.body.len().to_string()
    );
    let body = String::from_utf8(got.body.clone()).unwrap();
    assert!(
        body.contains("name=\"title\"\r\n\r\nhi there\r\n"),
        "{body}"
    );
    assert!(
        body.contains("name=\"meta\"\r\nContent-Type: application/json\r\n\r\n{}"),
        "{body}"
    );
    assert!(body.contains("name=\"upload\"; filename=\"hello.txt\"\r\nContent-Type: text/plain"));
    assert!(body.contains("file contents here"));
    assert!(!body.contains("unset"));
    let info = out.sent.unwrap();
    assert_eq!(info.body_text, None);
    assert_eq!(sent_header(&info, "content-type"), Some(ct));
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn binary_file_body_streams_with_length() {
    let mut server = Server::start().await;
    let dir = temp_dir("binary");
    let data: Vec<u8> = (0..200_000u64).map(pattern).collect();
    std::fs::write(dir.join("blob.bin"), &data).unwrap();
    let mut req = get(server.url("/echo"));
    req.method = "PUT".into();
    req.body = ResolvedBody::Binary(Some("blob.bin".into()));
    let mut o = opts("binary");
    o.base_dir = Some(dir.clone());
    let out = send_with(&client(), req, o).await;
    assert!(out.failed.is_none(), "{:?}", out.failed);
    let got = server.next_request().await;
    assert_eq!(got.method, "PUT");
    assert_eq!(got.header("content-length"), Some("200000"));
    assert_eq!(got.header("content-type"), Some("application/octet-stream"));
    assert_eq!(got.header("transfer-encoding"), None);
    assert!(got.body == data);
    let info = out.sent.unwrap();
    assert_eq!(sent_header(&info, "content-length"), Some("200000"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_or_relative_file_fails_before_sending() {
    let server = Server::start().await;
    let mut req = get(server.url("/echo"));
    req.body = ResolvedBody::Binary(Some("nope.bin".into()));
    let out = send(req.clone()).await;
    assert!(out.sent.is_none());
    assert!(matches!(out.failed, Some(Error::RelativePath(_))));

    let mut o = opts("missing");
    o.base_dir = Some(spill_dir("missing-base"));
    let out = send_with(&client(), req, o).await;
    assert!(out.sent.is_none());
    assert!(matches!(out.failed, Some(Error::File { .. })));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn basic_auth_replaces_hand_written_header_and_is_masked() {
    let mut server = Server::start().await;
    let mut req = get(server.url("/echo"));
    req.headers = vec![("Authorization".into(), "Bearer old".into())];
    req.auth = ResolvedAuth::Basic {
        username: "ada".into(),
        password: secret("pa55word"),
    };
    let out = send(req).await;
    let got = server.next_request().await;
    // base64("ada:pa55word")
    assert_eq!(got.header("authorization"), Some("Basic YWRhOnBhNTV3b3Jk"));
    assert_eq!(got.header_count("authorization"), 1);
    let info = out.sent.unwrap();
    assert_eq!(sent_header(&info, "authorization"), Some(MASK));
    assert!(!format!("{info:?}").contains("YWRh"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bearer_auth() {
    let mut server = Server::start().await;
    let mut req = get(server.url("/echo"));
    req.auth = ResolvedAuth::Bearer {
        token: secret("tok-123456"),
    };
    let out = send(req).await;
    let got = server.next_request().await;
    assert_eq!(got.header("authorization"), Some("Bearer tok-123456"));
    let info = out.sent.unwrap();
    assert_eq!(sent_header(&info, "authorization"), Some(MASK));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn api_key_in_header_and_query() {
    let mut server = Server::start().await;
    let mut req = get(server.url("/echo"));
    req.auth = ResolvedAuth::ApiKey {
        key: "X-Api-Key".into(),
        value: secret("k-secret-1"),
        location: ApiKeyLocation::Header,
    };
    let out = send(req).await;
    let got = server.next_request().await;
    assert_eq!(got.header("x-api-key"), Some("k-secret-1"));
    assert_eq!(sent_header(&out.sent.unwrap(), "x-api-key"), Some(MASK));

    // In the query, through a redirect: both reported URLs are masked.
    let mut req = get(server.url("/redirect"));
    req.query = vec![("page".into(), "2".into())];
    req.auth = ResolvedAuth::ApiKey {
        key: "api_key".into(),
        value: secret("k-secret-2"),
        location: ApiKeyLocation::Query,
    };
    let out = send(req).await;
    let got = server.next_request().await;
    assert_eq!(got.target, "/redirect?page=2&api_key=k-secret-2");
    let info = out.sent.unwrap();
    assert!(
        info.url.ends_with("/redirect?page=2&api_key=***"),
        "{}",
        info.url
    );
    let head = out.head.unwrap();
    assert!(!head.final_url.contains("k-secret-2"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn redirects_followed_or_not() {
    let mut server = Server::start().await;
    let out = send(get(server.url("/redirect"))).await;
    let head = out.head.unwrap();
    assert_eq!(head.status, 200);
    assert!(head.final_url.ends_with("/echo"));
    assert_eq!(server.next_request().await.target, "/redirect");
    assert_eq!(server.next_request().await.target, "/echo");

    let mut req = get(server.url("/redirect"));
    req.settings.follow_redirects = false;
    let out = send(req).await;
    let head = out.head.unwrap();
    assert_eq!(head.status, 302);
    assert!(head.final_url.ends_with("/redirect"));
    assert!(
        head.headers
            .iter()
            .any(|(k, v)| k == "location" && v == "/echo")
    );
    assert!(out.done.is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn timeout_fails_with_timeout_error() {
    let server = Server::start().await;
    let mut req = get(server.url("/stall"));
    req.settings.timeout_ms = 300;
    let started = std::time::Instant::now();
    let out = send(req).await;
    assert!(
        matches!(out.failed, Some(Error::Timeout)),
        "{:?}",
        out.failed
    );
    assert!(out.sent.is_some());
    assert!(out.head.is_none());
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connection_refused_is_a_connect_error() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let out = send(get(format!("http://{addr}/"))).await;
    assert!(
        matches!(out.failed, Some(Error::Connect(_))),
        "{:?}",
        out.failed
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn invalid_inputs_fail_without_echoing_values() {
    let out = send(get("ftp://example.invalid/".into())).await;
    assert!(matches!(out.failed, Some(Error::UnsupportedScheme(_))));

    let mut req = get("http://127.0.0.1:9/".into());
    req.headers = vec![("Bad Header".into(), "v".into())];
    let out = send(req).await;
    assert!(matches!(out.failed, Some(Error::InvalidHeaderName(_))));

    let mut req = get("http://127.0.0.1:9/".into());
    req.headers = vec![("X-Ok".into(), "line\nbreak-s3cret".into())];
    let out = send(req).await;
    let err = out.failed.unwrap();
    assert!(matches!(err, Error::InvalidHeaderValue(_)));
    assert!(!err.to_string().contains("s3cret"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cookies_are_kept_per_client_and_reported() {
    let mut server = Server::start().await;
    let c = client();
    send_with(&c, get(server.url("/login")), opts("cookies")).await;
    server.next_request().await;
    let out = send_with(&c, get(server.url("/echo")), opts("cookies")).await;
    let got = server.next_request().await;
    assert_eq!(got.header("cookie"), Some("session=abc123"));
    assert_eq!(
        sent_header(&out.sent.unwrap(), "cookie"),
        Some("session=abc123")
    );

    // Another client (another workspace) has its own jar.
    send(get(server.url("/echo"))).await;
    assert_eq!(server.next_request().await.header("cookie"), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn preview_cap_and_spill_file() {
    let mut server = Server::start().await;
    let mut o = opts("spill");
    o.preview_limit = 100_000;
    let dir = o.spill_dir.clone();
    let out = send_with(&client(), get(server.url("/big?n=300000")), o).await;
    server.next_request().await;
    assert!(out.failed.is_none(), "{:?}", out.failed);
    let body = out.done.unwrap();
    assert_eq!(body.body_bytes, 300_000);
    assert_eq!(body.preview.len(), 100_000);
    assert!(
        body.preview
            .iter()
            .enumerate()
            .all(|(i, b)| *b == pattern(i as u64))
    );
    let file = body.spill_file.clone().unwrap();
    assert!(file.starts_with(&dir));
    let all = std::fs::read(&file).unwrap();
    assert_eq!(all.len(), 300_000);
    assert!(all.iter().enumerate().all(|(i, b)| *b == pattern(i as u64)));
    assert!(!out.progress.is_empty());
    assert!(out.progress.windows(2).all(|w| w[0] <= w[1]));
    assert!(*out.progress.last().unwrap() <= 300_000);
    std::fs::remove_dir_all(dir).unwrap();

    // A body that fits makes no file.
    let o = opts("nospill");
    let dir = o.spill_dir.clone();
    let out = send_with(&client(), get(server.url("/big?n=5000")), o).await;
    let body = out.done.unwrap();
    assert_eq!(body.preview.len(), 5000);
    assert!(body.spill_file.is_none());
    assert!(!dir.exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dropping_the_request_closes_the_connection() {
    let mut server = Server::start().await;
    let mut running = client().spawn(
        &tokio::runtime::Handle::current(),
        get(server.url("/trickle")),
        opts("cancel"),
    );
    // Wait until the body is flowing.
    let flowing = async {
        while let Some(ev) = running.next().await {
            if let HttpEvent::Progress { bytes } = ev
                && bytes >= 2048
            {
                return;
            }
        }
        panic!("events ended early");
    };
    tokio::time::timeout(Duration::from_secs(10), flowing)
        .await
        .unwrap();
    let cancelled_at = std::time::Instant::now();
    drop(running);
    let which = tokio::time::timeout(Duration::from_secs(5), server.closed.recv())
        .await
        .expect("server never saw the connection close");
    assert_eq!(which, Some("trickle"));
    assert!(cancelled_at.elapsed() < Duration::from_secs(5));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn abort_during_spill_deletes_the_partial_file() {
    let mut server = Server::start().await;
    let mut o = opts("abort-spill");
    o.preview_limit = 64 * 1024;
    let dir = o.spill_dir.clone();
    let mut running = client().spawn(
        &tokio::runtime::Handle::current(),
        get(server.url("/burst?n=1000000")),
        o,
    );
    let spilling = async {
        while let Some(ev) = running.next().await {
            if let HttpEvent::Progress { bytes } = ev
                && bytes >= 1_000_000
            {
                return;
            }
        }
        panic!("events ended early");
    };
    tokio::time::timeout(Duration::from_secs(10), spilling)
        .await
        .unwrap();
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    running.abort();
    let which = tokio::time::timeout(Duration::from_secs(5), server.closed.recv())
        .await
        .expect("server never saw the connection close");
    assert_eq!(which, Some("burst"));
    // The task's drop runs on a worker; give it a moment.
    let mut left = usize::MAX;
    for _ in 0..50 {
        left = std::fs::read_dir(&dir).unwrap().count();
        if left == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(left, 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn event_debug_output_has_no_secret_values() {
    let mut server = Server::start().await;
    let mut req = get(server.url("/echo"));
    req.method = "POST".into();
    req.headers = vec![("X-Custom".into(), "hdr-s3cret".into())];
    req.body = ResolvedBody::Raw {
        content_type: "text/plain",
        text: "body-s3cret".into(),
    };
    req.auth = ResolvedAuth::Bearer {
        token: secret("tok-s3cret"),
    };
    let mut running = client().spawn(&tokio::runtime::Handle::current(), req, opts("debug"));
    let mut all = String::new();
    while let Some(ev) = tokio::time::timeout(Duration::from_secs(10), running.next())
        .await
        .unwrap()
    {
        all.push_str(&format!("{ev:?}\n"));
    }
    server.next_request().await;
    assert!(all.contains("Done"), "{all}");
    assert!(!all.contains("s3cret"), "{all}");
}
