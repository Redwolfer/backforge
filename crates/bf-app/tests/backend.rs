//! Drives `Backend` end to end without a window: local test server, a
//! password vault in a temp dir (never the OS keychain), in-memory history.

mod common;

use std::time::Duration;

use bf_app::{Command, Event, JobId, SendRequest, TabId, WorkspaceRef};
use bf_core::{Auth, Container, Environment, KeyValue, Request, SecretValue, Variable};
use bf_http::HttpEvent;
use bf_secrets::{KdfParams, SecretKind, Vault, VaultHandle};
use common::{Server, TempDir, assert_quiet, backend, events_until, next_event, services};

const FAST_KDF: KdfParams = KdfParams {
    memory_kib: 64,
    iterations: 1,
    parallelism: 1,
};

fn request(url: &str) -> Request {
    let mut r = Request::new("t");
    r.url = url.to_owned();
    r
}

fn is_end(e: &Event) -> bool {
    matches!(
        e,
        Event::Http {
            event: HttpEvent::Done(_) | HttpEvent::Failed { .. },
            ..
        } | Event::RequestFailed { .. }
            | Event::Cancelled { .. }
    )
}

/// Sends and returns every event up to and including the history entry
/// (or the end, when nothing is recorded).
fn send_and_wait(b: &bf_app::Backend, send: SendRequest, expect_history: bool) -> Vec<Event> {
    let job = b.send_request(send);
    let mut ended = false;
    events_until(b, |e| {
        ended |= is_end(e);
        match e {
            Event::HistoryAdded { job: j, .. } => *j == job,
            _ => ended && !expect_history,
        }
    })
}

fn done_body(events: &[Event]) -> &bf_http::ResponseBody {
    events
        .iter()
        .find_map(|e| match e {
            Event::Http {
                event: HttpEvent::Done(b),
                ..
            } => Some(b),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no Done in {events:?}"))
}

fn vault_with(dir: &TempDir, values: &[(&str, &str)]) -> (VaultHandle, Vec<bf_core::SecretId>) {
    let mut v = Vault::create_with_password(&dir.0.join("vault.bfv"), "pw", FAST_KDF).unwrap();
    let ids = values
        .iter()
        .map(|(label, value)| v.insert(SecretKind::Token, label, value))
        .collect();
    v.save().unwrap();
    (VaultHandle::spawn(v).unwrap(), ids)
}

#[test]
fn resolves_scopes_and_vault_secrets_then_records_redacted_history() {
    let server = Server::start();
    let dir = TempDir::new("resolve");
    let (vault, ids) = vault_with(
        &dir,
        &[("token", "tok-s3cret-1"), ("trace", "trace-s3cret")],
    );
    let mut svc = services(&dir);
    svc.vault = Some(vault);
    let b = backend(svc);

    let mut env = Environment::new("dev");
    env.variables = vec![Variable::plain("baseUrl", server.base())];
    let mut collection = Container::new("api", true);
    collection.auth = Auth::Bearer {
        token: SecretValue::Ref {
            secret: ids[0].clone(),
        },
    };
    collection.variables = vec![Variable::secret("traceId", ids[1].clone())];
    let mut folder = Container::new("users", false);
    folder.auth = Auth::Inherit;
    folder.variables = vec![Variable::plain("path", "echo")];

    let mut req = request("{{baseUrl}}/{{path}}");
    req.headers = vec![
        KeyValue::new("X-Trace", "{{traceId}}"),
        KeyValue::new("X-Missing", "{{nope}}"),
    ];
    let ws = WorkspaceRef {
        id: bf_core::Id::new(),
        root: dir.0.clone(),
    };
    let send = SendRequest {
        tab: TabId(1),
        workspace: Some(ws),
        request: req,
        folders: vec![folder],
        collection: Some(collection),
        environment: Some(env),
        globals: Vec::new(),
        local: Vec::new(),
    };
    let events = send_and_wait(&b, send, true);

    match &events[0] {
        Event::Started {
            unresolved, tab, ..
        } => {
            assert_eq!(unresolved, &vec!["nope".to_owned()]);
            assert_eq!(*tab, TabId(1));
        }
        e => panic!("first event should be Started, got {e:?}"),
    }
    // The server echoes what it got: secrets were inserted on the wire.
    let echoed = String::from_utf8(done_body(&events).preview.clone()).unwrap();
    assert!(echoed.starts_with("GET /echo "), "{echoed}");
    assert!(
        echoed.contains("authorization: Bearer tok-s3cret-1"),
        "{echoed}"
    );
    assert!(echoed.contains("x-trace: trace-s3cret"), "{echoed}");
    assert!(server.requests.recv_timeout(Duration::from_secs(5)).is_ok());

    // UI-facing events never carry the secrets in Debug output.
    let debug = format!("{events:?}");
    assert!(!debug.contains("s3cret"), "{debug}");

    // History has the exchange with every secret masked.
    b.send(Command::LoadHistory {
        limit: 10,
        before_id: None,
    });
    let rows = match next_event(&b) {
        Event::History { rows } => rows,
        e => panic!("expected History, got {e:?}"),
    };
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.status, Some(200));
    assert!(row.url.ends_with("/echo"));
    assert!(row.ttfb_ms.is_some() && row.duration_ms.is_some());
    let stored = format!(
        "{} {} {:?}",
        row.request_json,
        String::from_utf8_lossy(row.response_preview.as_deref().unwrap_or_default()),
        row.response_head_json
    );
    assert!(!stored.contains("s3cret"), "{stored}");
    assert!(stored.contains("***"));
}

#[test]
fn secret_reference_without_vault_fails_before_sending() {
    let server = Server::start();
    let dir = TempDir::new("locked");
    let b = backend(services(&dir));
    let mut req = request(&format!("{}/echo", server.base()));
    req.auth = Auth::Bearer {
        token: SecretValue::Ref {
            secret: "some-id".into(),
        },
    };
    let events = send_and_wait(&b, SendRequest::scratch(TabId(1), req), false);
    assert!(
        matches!(
            events.as_slice(),
            [Event::RequestFailed {
                error: bf_app::Error::VaultLocked,
                ..
            }]
        ),
        "{events:?}"
    );
    assert!(
        server
            .requests
            .recv_timeout(Duration::from_millis(300))
            .is_err()
    );

    // Nothing was recorded.
    b.send(Command::LoadHistory {
        limit: 10,
        before_id: None,
    });
    assert!(matches!(next_event(&b), Event::History { rows } if rows.is_empty()));
}

#[test]
fn connection_failure_is_recorded_with_its_error() {
    let dir = TempDir::new("refused");
    let b = backend(services(&dir));
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let send = SendRequest::scratch(TabId(1), request(&format!("http://127.0.0.1:{port}/")));
    let events = send_and_wait(&b, send, true);
    assert!(events.iter().any(|e| matches!(
        e,
        Event::Http {
            event: HttpEvent::Failed { .. },
            ..
        }
    )));
    b.send(Command::LoadHistory {
        limit: 10,
        before_id: None,
    });
    let Event::History { rows } = next_event(&b) else {
        panic!("expected History")
    };
    assert_eq!(rows[0].status, None);
    assert!(
        rows[0]
            .error
            .as_deref()
            .unwrap()
            .contains("connection failed")
    );
}

fn wait_for_body(b: &bf_app::Backend, job: JobId) {
    events_until(b, |e| {
        matches!(e, Event::Http { job: j, event: HttpEvent::Progress { bytes }, .. }
            if *j == job && *bytes >= 2048)
    });
}

#[test]
fn cancel_ends_the_job_once_and_closes_the_connection() {
    let server = Server::start();
    let dir = TempDir::new("cancel");
    let mut svc = services(&dir);
    svc.preview_limit = 1024; // the slow body spills too
    let b = backend(svc);
    let job = b.send_request(SendRequest::scratch(
        TabId(7),
        request(&format!("{}/slow", server.base())),
    ));
    wait_for_body(&b, job);
    b.send(Command::Cancel(job));
    let events = events_until(&b, is_end);
    assert!(
        matches!(events.last(), Some(Event::Cancelled { job: j, tab: TabId(7) }) if *j == job),
        "{events:?}"
    );
    server
        .closed
        .recv_timeout(Duration::from_secs(5))
        .expect("server never saw the connection close");

    // A second cancel is a no-op; no stray events follow.
    b.send(Command::Cancel(job));
    assert_quiet(&b, Duration::from_millis(300));

    // Cancelled exchanges are not recorded, and the partial spill is gone.
    b.send(Command::LoadHistory {
        limit: 10,
        before_id: None,
    });
    assert!(matches!(next_event(&b), Event::History { rows } if rows.is_empty()));
    let tmp = dir.0.join("tmp");
    let left = std::fs::read_dir(&tmp).map_or(0, |d| d.count());
    assert_eq!(left, 0);
}

#[test]
fn new_send_in_same_tab_cancels_the_running_one() {
    let server = Server::start();
    let dir = TempDir::new("replace");
    let b = backend(services(&dir));
    let first = b.send_request(SendRequest::scratch(
        TabId(1),
        request(&format!("{}/slow", server.base())),
    ));
    wait_for_body(&b, first);
    let second = b.send_request(SendRequest::scratch(
        TabId(1),
        request(&format!("{}/echo", server.base())),
    ));
    let events = events_until(
        &b,
        |e| matches!(e, Event::Http { job, event: HttpEvent::Done(_), .. } if *job == second),
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Cancelled { job, .. } if *job == first))
    );
    // Nothing from the first job after its cancel.
    let cancel_at = events
        .iter()
        .position(|e| matches!(e, Event::Cancelled { .. }))
        .unwrap();
    assert!(events[cancel_at..].iter().all(|e| match e {
        Event::Http { job, .. } | Event::Started { job, .. } => *job != first,
        _ => true,
    }));
}

#[test]
fn spilled_bodies_belong_to_their_tab() {
    let server = Server::start();
    let dir = TempDir::new("spill");
    let mut svc = services(&dir);
    svc.preview_limit = 1000;
    let b = backend(svc);
    let big = || request(&format!("{}/big?n=5000", server.base()));

    let events = send_and_wait(&b, SendRequest::scratch(TabId(1), big()), true);
    let first = done_body(&events).spill_file.clone().unwrap();
    assert_eq!(std::fs::metadata(&first).unwrap().len(), 5000);

    // A new response in the tab replaces (and deletes) the old file.
    let events = send_and_wait(&b, SendRequest::scratch(TabId(1), big()), true);
    let second = done_body(&events).spill_file.clone().unwrap();
    assert!(second.exists());
    assert!(!first.exists());

    // Another tab keeps its own.
    let events = send_and_wait(&b, SendRequest::scratch(TabId(2), big()), true);
    let other = done_body(&events).spill_file.clone().unwrap();

    b.send(Command::CloseTab(TabId(1)));
    // Commands are handled in order: once History answers, CloseTab ran.
    b.send(Command::LoadHistory {
        limit: 1,
        before_id: None,
    });
    assert!(matches!(next_event(&b), Event::History { .. }));
    assert!(!second.exists());
    assert!(other.exists());
}

#[test]
fn startup_deletes_stale_spill_files_only() {
    let dir = TempDir::new("startup");
    let tmp = dir.0.join("tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    let stale = tmp.join("response-0190.body");
    let keep = tmp.join("notes.txt");
    std::fs::write(&stale, b"old").unwrap();
    std::fs::write(&keep, b"mine").unwrap();
    let b = backend(services(&dir));
    // The loop cleans before it handles the first command.
    b.send(Command::LoadHistory {
        limit: 1,
        before_id: None,
    });
    assert!(matches!(next_event(&b), Event::History { .. }));
    assert!(!stale.exists());
    assert!(keep.exists());
}

#[test]
fn events_wake_the_ui() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dir = TempDir::new("repaint");
    let woken = Arc::new(AtomicUsize::new(0));
    let w = woken.clone();
    let b = bf_app::Backend::start(
        services(&dir),
        Arc::new(move || {
            w.fetch_add(1, Ordering::SeqCst);
        }),
    )
    .unwrap();
    b.send(Command::LoadHistory {
        limit: 1,
        before_id: None,
    });
    next_event(&b);
    // The repaint call follows the send, so it may land just after the
    // event is received.
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while woken.load(Ordering::SeqCst) == 0 && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(woken.load(Ordering::SeqCst) >= 1);
}
