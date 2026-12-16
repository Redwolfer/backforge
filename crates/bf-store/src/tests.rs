//! Tests use temp directories and in-memory SQLite only.

use std::fs;
use std::path::PathBuf;

use bf_core::{Auth, Container, Environment, Request, SecretId, Variable};

use crate::*;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("bf-store-test-{}", bf_core::Id::new()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// ---------- files ----------

#[test]
fn slugs_are_portable() {
    assert_eq!(slug("Create Order (v2)!"), "create-order-v2");
    assert_eq!(slug("  ---  "), "untitled");
    assert_eq!(slug("Ünïcode name"), "n-code-name");
    assert_eq!(slug("CON"), "con-item");
    assert_eq!(slug(&"a".repeat(100)).len(), 60);
}

#[test]
fn json_is_pretty_lf_with_trailing_newline_and_stable() {
    let dir = TempDir::new();
    let path = dir.0.join("r.request.json");
    let req = Request::new("x");
    write_json(&path, &req).unwrap();
    let first = fs::read(&path).unwrap();
    write_json(&path, &req).unwrap();
    assert_eq!(first, fs::read(&path).unwrap());
    let text = String::from_utf8(first).unwrap();
    assert!(text.starts_with("{\n  \"formatVersion\": 1,"));
    assert!(text.ends_with("}\n"));
    assert!(!text.contains('\r'));
    assert!(!dir.0.join("r.request.json.tmp").exists());
}

// ---------- workspace ----------

#[test]
fn create_and_reopen_empty_workspace() {
    let dir = TempDir::new();
    let ws = Workspace::create(&dir.0, "My API").unwrap();
    assert_eq!(ws.file.name, "My API");
    assert!(ws.problems.is_empty());
    for d in [COLLECTIONS_DIR, ENVIRONMENTS_DIR, CONNECTIONS_DIR] {
        assert!(dir.0.join(d).is_dir());
    }
    let again = Workspace::open(&dir.0).unwrap();
    assert_eq!(again.file, ws.file);
    assert!(matches!(
        Workspace::create(&dir.0, "twice"),
        Err(Error::AlreadyExists(_))
    ));
}

#[test]
fn tree_loads_in_saved_order_then_by_name() {
    let dir = TempDir::new();
    Workspace::create(&dir.0, "ws").unwrap();
    let mut coll = create_collection(&dir.0, "Orders API").unwrap();
    let folder = create_folder(&coll.dir, "Admin").unwrap();

    let zeta = Request::new("Zeta");
    let alpha = Request::new("alpha");
    let first = Request::new("Pinned first");
    save_request(&coll.dir, &zeta, None).unwrap();
    save_request(&coll.dir, &alpha, None).unwrap();
    save_request(&coll.dir, &first, None).unwrap();
    save_request(&folder.dir, &Request::new("Delete order"), None).unwrap();

    coll.meta.order = vec![first.id, folder.meta.id];
    save_container(&coll.dir, true, &coll.meta).unwrap();

    let ws = Workspace::open(&dir.0).unwrap();
    assert!(ws.problems.is_empty(), "{:?}", ws.problems);
    let c = &ws.collections[0];
    assert!(c.is_collection);
    let names: Vec<&str> = c.children.iter().map(Node::name).collect();
    assert_eq!(names, ["Pinned first", "Admin", "alpha", "Zeta"]);
    let Node::Folder(f) = &c.children[1] else {
        panic!("expected folder")
    };
    assert!(!f.is_collection);
    assert_eq!(f.meta.auth, Auth::Inherit);
    assert_eq!(f.children[0].name(), "Delete order");
    assert_eq!(c.meta.auth, Auth::None);
}

#[test]
fn renaming_a_request_moves_its_file() {
    let dir = TempDir::new();
    let mut req = Request::new("Old name");
    let p1 = save_request(&dir.0, &req, None).unwrap();
    assert!(p1.ends_with("old-name.request.json"));
    req.name = "New name".into();
    let p2 = save_request(&dir.0, &req, Some(&p1)).unwrap();
    assert!(p2.ends_with("new-name.request.json"));
    assert!(!p1.exists());
    // Saving again under the same name keeps the path.
    assert_eq!(save_request(&dir.0, &req, Some(&p2)).unwrap(), p2);
}

#[test]
fn same_name_requests_get_distinct_files() {
    let dir = TempDir::new();
    let a = save_request(&dir.0, &Request::new("Get user"), None).unwrap();
    let b = save_request(&dir.0, &Request::new("Get user"), None).unwrap();
    assert!(a.ends_with("get-user.request.json"));
    assert!(b.ends_with("get-user-2.request.json"));
}

#[test]
fn renaming_a_folder_renames_its_directory() {
    let dir = TempDir::new();
    let mut f = create_folder(&dir.0, "Before").unwrap();
    save_request(&f.dir, &Request::new("inside"), None).unwrap();
    f.meta.name = "After".into();
    let new_dir = save_container(&f.dir, false, &f.meta).unwrap();
    assert!(new_dir.ends_with("after"));
    assert!(!f.dir.exists());
    assert!(new_dir.join("inside.request.json").exists());
}

#[test]
fn broken_and_newer_files_become_problems() {
    let dir = TempDir::new();
    Workspace::create(&dir.0, "ws").unwrap();
    let coll = create_collection(&dir.0, "C").unwrap();
    save_request(&coll.dir, &Request::new("good"), None).unwrap();
    fs::write(coll.dir.join("bad.request.json"), "{ not json").unwrap();
    let mut newer = serde_json::to_value(Request::new("future")).unwrap();
    newer["formatVersion"] = 99.into();
    fs::write(coll.dir.join("future.request.json"), newer.to_string()).unwrap();
    fs::create_dir_all(coll.dir.join("stray")).unwrap();

    let ws = Workspace::open(&dir.0).unwrap();
    assert_eq!(ws.collections[0].children.len(), 1);
    assert_eq!(ws.problems.len(), 3, "{:?}", ws.problems);
    assert!(ws.problems.iter().any(|p| p.message.contains("newer")));
    assert!(
        ws.problems
            .iter()
            .any(|p| p.message.contains("_folder.json"))
    );
}

#[test]
fn environments_and_globals_round_trip_without_secret_values() {
    let dir = TempDir::new();
    Workspace::create(&dir.0, "ws").unwrap();
    let mut env = Environment::new("Staging");
    env.variables
        .push(Variable::plain("baseUrl", "https://s.example.test"));
    env.variables
        .push(Variable::secret("token", SecretId::from("s-1")));
    let p = save_environment(&dir.0, &env, None).unwrap();
    assert!(p.ends_with("staging.environment.json"));

    let mut globals = bf_core::Globals::default();
    globals.variables.push(Variable::plain("g", "1"));
    save_globals(&dir.0, &globals).unwrap();

    let ws = Workspace::open(&dir.0).unwrap();
    assert_eq!(ws.environments[0].environment, env);
    assert_eq!(ws.globals, globals);
    let text = fs::read_to_string(&p).unwrap();
    assert!(text.contains("\"secret\": \"s-1\""));
}

#[test]
fn delete_container_refuses_non_backforge_dirs() {
    let dir = TempDir::new();
    let plain = dir.0.join("not-a-folder");
    fs::create_dir_all(&plain).unwrap();
    assert!(matches!(
        delete_container(&plain),
        Err(Error::NotAContainer(_))
    ));
    assert!(plain.exists());
    let f = create_folder(&dir.0, "F").unwrap();
    delete_container(&f.dir).unwrap();
    assert!(!f.dir.exists());
}

#[test]
fn new_container_defaults() {
    assert_eq!(Container::new("c", true).auth, Auth::None);
    assert_eq!(Container::new("f", false).auth, Auth::Inherit);
}

// ---------- local database ----------

fn exchange<'a>(
    url: &'a str,
    req_headers: &'a [(String, String)],
    resp_headers: &'a [(String, String)],
    body: Option<&'a str>,
    preview: Option<&'a [u8]>,
    started: i64,
) -> HttpExchange<'a> {
    HttpExchange {
        workspace_id: Some("ws-1"),
        request_id: None,
        started_at_ms: started,
        method: "POST",
        url,
        request_headers: req_headers,
        request_body: body,
        status: Some(201),
        duration_ms: Some(120),
        ttfb_ms: Some(80),
        response_bytes: Some(42),
        response_headers: resp_headers,
        response_preview: preview,
        error: None,
    }
}

fn h(k: &str, v: &str) -> (String, String) {
    (k.to_owned(), v.to_owned())
}

#[test]
fn migrations_run_once_and_persist() {
    let dir = TempDir::new();
    let path = dir.0.join("local.sqlite");
    let db = LocalDb::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), 1);
    db.set_ui_state("tabs", "[]").unwrap();
    drop(db);
    let db = LocalDb::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), 1);
    assert_eq!(db.ui_state("tabs").unwrap().as_deref(), Some("[]"));
    assert_eq!(db.ui_state("missing").unwrap(), None);
}

#[test]
fn history_is_redacted_before_it_is_stored() {
    let db = LocalDb::open_in_memory().unwrap();
    let secret = "sk_live_ABCDEF123456";
    let req_headers = [
        h("Authorization", "Bearer anything-at-all"),
        h("X-Api-Key", secret),
        h("Accept", "application/json"),
    ];
    let resp_headers = [
        h("Set-Cookie", "sid=xyz"),
        h("Content-Type", "application/json"),
    ];
    let url = format!("https://api.example.test/v1?key={secret}&page=2");
    let body = format!(r#"{{"token":"{secret}"}}"#);
    let preview = format!(r#"{{"echo":"{secret}"}}"#);
    db.insert_http(
        &exchange(
            &url,
            &req_headers,
            &resp_headers,
            Some(&body),
            Some(preview.as_bytes()),
            1000,
        ),
        &[secret],
    )
    .unwrap();

    let row = &db.list_http(10, None).unwrap()[0];
    let all = format!(
        "{} {} {} {}",
        row.url,
        row.request_json,
        row.response_head_json.as_deref().unwrap_or(""),
        String::from_utf8_lossy(row.response_preview.as_deref().unwrap_or(b""))
    );
    assert!(!all.contains(secret), "{all}");
    assert!(!all.contains("anything-at-all"));
    assert!(!all.contains("sid=xyz"));
    assert!(row.url.contains("key=***&page=2"));
    assert!(row.request_json.contains("application/json"));
    assert_eq!(row.status, Some(201));
}

#[test]
fn binary_preview_with_secret_is_dropped() {
    let db = LocalDb::open_in_memory().unwrap();
    let mut bin = vec![0xff, 0xfe, 0x00];
    bin.extend_from_slice(b"secret-value");
    db.insert_http(
        &exchange("http://x.test", &[], &[], None, Some(&bin), 1),
        &["secret-value"],
    )
    .unwrap();
    assert_eq!(db.list_http(1, None).unwrap()[0].response_preview, None);
}

#[test]
fn history_lists_newest_first_pages_and_prunes() {
    let db = LocalDb::open_in_memory().unwrap();
    for t in 1..=10 {
        db.insert_http(
            &exchange("http://x.test", &[], &[], None, None, t * 1000),
            &[],
        )
        .unwrap();
    }
    let page1 = db.list_http(4, None).unwrap();
    assert_eq!(
        page1.iter().map(|r| r.started_at_ms).collect::<Vec<_>>(),
        [10000, 9000, 8000, 7000]
    );
    let page2 = db.list_http(4, Some(page1[3].id)).unwrap();
    assert_eq!(page2[0].started_at_ms, 6000);

    // Drop rows older than 3 s before t = 10 s (removes 1..6 s), then keep 3.
    let removed = db.prune_http(3, 3000, 10_000).unwrap();
    assert_eq!(removed, 7);
    let left = db.list_http(10, None).unwrap();
    assert_eq!(
        left.iter().map(|r| r.started_at_ms).collect::<Vec<_>>(),
        [10000, 9000, 8000]
    );
}

#[test]
fn recent_workspaces_upsert_and_order() {
    let db = LocalDb::open_in_memory().unwrap();
    db.touch_recent_workspace("D:/a", "A", 1).unwrap();
    db.touch_recent_workspace("D:/b", "B", 2).unwrap();
    db.touch_recent_workspace("D:/a", "A renamed", 3).unwrap();
    assert_eq!(
        db.recent_workspaces(10).unwrap(),
        vec![
            ("D:/a".into(), "A renamed".into()),
            ("D:/b".into(), "B".into())
        ]
    );
}

#[test]
fn short_secrets_are_not_masked() {
    let r = Redactor::new(&["ab", "longer-secret"]);
    assert_eq!(r.text("ab longer-secret"), "ab ***");
}

#[test]
fn app_paths_layout() {
    let p = AppPaths::at(std::path::Path::new("C:/data"));
    assert!(p.vault().ends_with("vault.bfv"));
    assert!(p.local_db().ends_with("local.sqlite"));
    assert!(p.tmp().ends_with("tmp"));
}
