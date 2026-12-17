//! Fixtures are written by hand from the public v2.1 schema; they contain
//! no real data. Check against a real export before relying on details
//! the schema leaves open (TODO.md).

use bf_core::{ApiKeyLocation, Auth, Body, FormPart, RawLanguage, Request, SecretValue, VarValue};

use crate::*;

const COLLECTION: &str = r#"{
  "info": {
    "_postman_id": "11111111-2222-3333-4444-555555555555",
    "name": "Shop API",
    "description": {"content": "Test shop", "type": "text/markdown"},
    "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"
  },
  "auth": {"type": "bearer", "bearer": [{"key": "token", "value": "{{token}}", "type": "string"}]},
  "variable": [
    {"key": "baseUrl", "value": "http://localhost:8080"},
    {"key": "old", "value": 1, "disabled": true}
  ],
  "event": [{"listen": "prerequest", "script": {"exec": ["console.log(1)"]}}],
  "item": [
    {
      "name": "Orders",
      "auth": {"type": "basic", "basic": [
        {"key": "username", "value": "ada"}, {"key": "password", "value": "s3cret-pw"}
      ]},
      "variable": [{"key": "shop", "value": "42"}],
      "item": [
        {
          "name": "Create order",
          "event": [{"listen": "test", "script": {"exec": ["pm.test('ok')"]}}],
          "protocolProfileBehavior": {"followRedirects": false, "strictSSL": false},
          "request": {
            "method": "post",
            "header": [
              {"key": "Accept", "value": "application/json"},
              {"key": "X-Off", "value": "1", "disabled": true}
            ],
            "body": {"mode": "raw", "raw": "{\"item\": 1}", "options": {"raw": {"language": "json"}}},
            "url": {
              "raw": "{{baseUrl}}/shops/:shop/orders?dryRun=true&skip=1#frag",
              "host": ["{{baseUrl}}"],
              "path": ["shops", ":shop", "orders"],
              "query": [{"key": "dryRun", "value": "true"}, {"key": "skip", "value": "1", "disabled": true}],
              "variable": [{"key": "shop", "value": "{{shop}}"}]
            }
          },
          "response": [{"name": "201", "code": 201, "body": "{}"}]
        },
        {
          "name": "Public list",
          "request": {"method": "GET", "auth": {"type": "noauth"}, "url": "{{baseUrl}}/orders?page=2"}
        },
        {
          "name": "Nested",
          "item": [
            {"name": "Upload", "request": {
              "method": "POST",
              "auth": {"type": "apikey", "apikey": [
                {"key": "key", "value": "api_key"}, {"key": "value", "value": "k-123456"}, {"key": "in", "value": "query"}
              ]},
              "body": {"mode": "formdata", "formdata": [
                {"key": "title", "value": "hi", "type": "text"},
                {"key": "meta", "value": "{}", "type": "text", "contentType": "application/json"},
                {"key": "doc", "src": ["files/a.txt", "files/b.txt"], "type": "file"},
                {"key": "off", "value": "x", "type": "text", "disabled": true}
              ]},
              "url": {"protocol": "https", "host": ["api", "example", "test"], "port": "8443", "path": ["v1", "upload"]}
            }}
          ]
        }
      ]
    },
    {"name": "Form", "request": {
      "method": "PUT",
      "body": {"mode": "urlencoded", "urlencoded": [
        {"key": "a", "value": "1"}, {"key": "b", "value": "2", "disabled": true}
      ]},
      "url": "{{baseUrl}}/form"
    }},
    {"name": "Blob", "request": {"method": "PUT", "body": {"mode": "file", "file": {"src": "files/blob.bin"}}, "url": "{{baseUrl}}/blob"}},
    {"name": "GraphQL", "request": {"method": "POST",
      "body": {"mode": "graphql", "graphql": {"query": "{ me { id } }", "variables": "{\"x\": 1}"}},
      "url": "{{baseUrl}}/graphql"}},
    {"name": "Digest", "request": {"method": "GET", "auth": {"type": "digest", "digest": []}, "url": "{{baseUrl}}/d"}},
    {"name": "Bare", "request": "http://h/bare"},
    {"name": "Disabled body", "request": {"method": "POST", "body": {"mode": "raw", "raw": "x", "disabled": true}, "url": "http://h/"}}
  ]
}"#;

fn collection() -> ImportedCollection {
    match parse_postman(COLLECTION).unwrap() {
        PostmanFile::Collection(c) => c,
        other => panic!("expected a collection, got {other:?}"),
    }
}

fn folder<'a>(f: &'a ImportedFolder, name: &str) -> &'a ImportedFolder {
    f.children
        .iter()
        .find_map(|c| match c {
            ImportedNode::Folder(f) if f.meta.name == name => Some(f),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no folder {name}"))
}

fn req<'a>(f: &'a ImportedFolder, name: &str) -> &'a Request {
    f.children
        .iter()
        .find_map(|c| match c {
            ImportedNode::Request(r) if r.name == name => Some(r),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no request {name}"))
}

fn kv(rows: &[bf_core::KeyValue]) -> Vec<(&str, &str, bool)> {
    rows.iter()
        .map(|r| (r.key.as_str(), r.value.as_str(), r.enabled))
        .collect()
}

#[test]
fn collection_tree_order_and_metadata() {
    let c = collection();
    let root = &c.root;
    assert_eq!(root.meta.name, "Shop API");
    assert_eq!(root.meta.description, "Test shop");
    assert_eq!(c.request_count, 9);
    // order lists the children in file order
    let ids: Vec<_> = root
        .children
        .iter()
        .map(|n| match n {
            ImportedNode::Folder(f) => f.meta.id,
            ImportedNode::Request(r) => r.id,
        })
        .collect();
    assert_eq!(root.meta.order, ids);
    assert_eq!(root.meta.variables.len(), 2);
    assert_eq!(root.meta.variables[1].key, "old");
    assert_eq!(
        root.meta.variables[1].value,
        VarValue::Plain { value: "1".into() }
    );
    assert!(!root.meta.variables[1].enabled);
    let orders = folder(root, "Orders");
    assert_eq!(orders.meta.variables[0].key, "shop");
    assert_eq!(folder(orders, "Nested").meta.auth, Auth::Inherit);
    assert!(c.notes.iter().any(|n| n.contains("scripts")));
}

#[test]
fn request_fields() {
    let c = collection();
    let orders = folder(&c.root, "Orders");
    let r = req(orders, "Create order");
    assert_eq!(r.method, "POST");
    assert_eq!(r.url, "{{baseUrl}}/shops/:shop/orders");
    assert_eq!(
        kv(&r.query),
        [("dryRun", "true", true), ("skip", "1", false)]
    );
    assert_eq!(kv(&r.path_variables), [("shop", "{{shop}}", true)]);
    assert_eq!(
        kv(&r.headers),
        [("Accept", "application/json", true), ("X-Off", "1", false)]
    );
    assert_eq!(
        r.body,
        Body::Raw {
            language: RawLanguage::Json,
            raw: "{\"item\": 1}".into()
        }
    );
    assert_eq!(r.auth, Auth::Inherit);
    assert!(!r.settings.follow_redirects);
    assert!(!r.settings.verify_tls);
    for key in ["event", "response", "protocolProfileBehavior"] {
        assert!(r.extensions.contains_key(key), "{key}");
    }

    let public = req(orders, "Public list");
    assert_eq!(public.auth, Auth::None);
    assert_eq!(public.url, "{{baseUrl}}/orders");
    assert_eq!(kv(&public.query), [("page", "2", true)]);

    let up = req(folder(orders, "Nested"), "Upload");
    assert_eq!(up.url, "https://api.example.test:8443/v1/upload");
    assert_eq!(
        up.auth,
        Auth::ApiKey {
            key: "api_key".into(),
            value: SecretValue::Plain("k-123456".into()),
            location: ApiKeyLocation::Query
        }
    );
    let Body::FormData { rows } = &up.body else {
        panic!("expected form-data")
    };
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[1].content_type.as_deref(), Some("application/json"));
    assert_eq!(
        rows[2].part,
        FormPart::File {
            file: Some("files/a.txt".into())
        }
    );
    assert!(!rows[3].enabled);
    assert!(c.notes.iter().any(|n| n.contains("several files")));
}

#[test]
fn other_body_modes_and_auth_types() {
    let c = collection();
    let root = &c.root;
    assert_eq!(
        req(root, "Form").body,
        Body::Urlencoded {
            rows: vec![bf_core::KeyValue::new("a", "1"), {
                let mut b = bf_core::KeyValue::new("b", "2");
                b.enabled = false;
                b
            }]
        }
    );
    assert_eq!(
        req(root, "Blob").body,
        Body::Binary {
            file: Some("files/blob.bin".into())
        }
    );
    let Body::Raw { language, raw } = &req(root, "GraphQL").body else {
        panic!("expected raw")
    };
    assert_eq!(*language, RawLanguage::Json);
    let v: serde_json::Value = serde_json::from_str(raw).unwrap();
    assert_eq!(v["query"], "{ me { id } }");
    assert_eq!(v["variables"]["x"], 1);
    assert_eq!(req(root, "Digest").auth, Auth::None);
    assert!(c.notes.iter().any(|n| n.contains("`digest`")));
    let bare = req(root, "Bare");
    assert_eq!(
        (bare.method.as_str(), bare.url.as_str()),
        ("GET", "http://h/bare")
    );
    assert_eq!(req(root, "Disabled body").body, Body::None);
}

#[test]
fn only_literal_auth_values_are_secrets() {
    let mut c = collection();
    let mut found: Vec<(String, String)> = c
        .auth_secrets_mut()
        .into_iter()
        .map(|(label, v)| match v {
            SecretValue::Plain(s) => (label, s.clone()),
            SecretValue::Ref { .. } => (label, String::new()),
        })
        .collect();
    found.sort();
    // The collection's bearer is `{{token}}`: a variable, not a secret.
    assert_eq!(
        found,
        [
            (
                "Shop API / Orders / Nested / Upload auth".to_owned(),
                "k-123456".to_owned()
            ),
            ("Shop API / Orders auth".to_owned(), "s3cret-pw".to_owned()),
        ]
    );
    // The slots are writable: the caller swaps in vault references.
    for (_, v) in c.auth_secrets_mut() {
        *v = SecretValue::Ref {
            secret: "vaulted".into(),
        };
    }
    assert!(c.auth_secrets_mut().is_empty());
    assert!(!format!("{c:?}").contains("s3cret"));
}

#[test]
fn v2_0_auth_objects() {
    let json = r#"{"info": {"name": "Old", "schema": "https://schema.getpostman.com/json/collection/v2.0.0/collection.json"},
      "item": [{"name": "r", "request": {"method": "GET", "url": "http://h/",
        "auth": {"type": "basic", "basic": {"username": "u", "password": "p"}}}}]}"#;
    let PostmanFile::Collection(c) = parse_postman(json).unwrap() else {
        panic!("expected a collection")
    };
    assert_eq!(
        req(&c.root, "r").auth,
        Auth::Basic {
            username: "u".into(),
            password: SecretValue::Plain("p".into())
        }
    );
}

#[test]
fn environment_and_globals_exports() {
    let env = r#"{"id": "e1", "name": "Staging", "values": [
        {"key": "baseUrl", "value": "https://staging.test", "type": "default", "enabled": true},
        {"key": "token", "value": "t-999", "type": "secret", "enabled": true},
        {"key": "old", "value": "x", "enabled": false},
        {"key": "", "value": "ignored"}
      ], "_postman_variable_scope": "environment"}"#;
    let PostmanFile::Environment(e) = parse_postman(env).unwrap() else {
        panic!("expected an environment")
    };
    assert_eq!(e.name, "Staging");
    assert_eq!(e.variables.len(), 3);
    assert_eq!(e.secret_rows, [1]);
    assert!(!e.variables[2].enabled);
    assert!(!format!("{e:?}").contains("t-999"));

    let globals = r#"{"name": "Globals", "values": [{"key": "g", "value": "1"}], "_postman_variable_scope": "globals"}"#;
    assert!(
        matches!(parse_postman(globals).unwrap(), PostmanFile::Globals(g) if g.variables.len() == 1)
    );
}

#[test]
fn errors_do_not_echo_content() {
    let err = parse_postman("{\"token\": \"s3cret\"").unwrap_err();
    assert!(matches!(err, ImportError::Json(_)));
    assert!(!err.to_string().contains("s3cret"));
    assert_eq!(
        parse_postman(r#"{"hello": 1}"#).unwrap_err(),
        ImportError::NotPostman
    );
    assert_eq!(
        parse_postman(r#"{"info": {"schema": "https://schema.getpostman.com/json/collection/v1.0.0/collection.json"}, "item": []}"#)
            .unwrap_err(),
        ImportError::UnsupportedVersion("v1".into())
    );
}
