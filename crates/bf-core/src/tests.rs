use std::collections::HashMap;

use serde_json::json;
use zeroize::Zeroizing;

use crate::*;

fn secrets(pairs: &[(&str, &str)]) -> HashMap<SecretId, Zeroizing<String>> {
    pairs
        .iter()
        .map(|(id, v)| (SecretId::from(*id), Zeroizing::new((*v).to_owned())))
        .collect()
}

// ---------- serialization ----------

#[test]
fn request_file_round_trips_with_schema_example() {
    let file = json!({
        "formatVersion": 1,
        "id": "0193f0c2-0000-7000-8000-000000000001",
        "name": "Create order",
        "method": "POST",
        "url": "{{baseUrl}}/orders/:shopId",
        "pathVariables": [{ "key": "shopId", "value": "42", "enabled": true }],
        "query": [{ "key": "dryRun", "value": "false", "enabled": false }],
        "headers": [{ "key": "Content-Type", "value": "application/json", "enabled": true }],
        "body": { "mode": "raw", "language": "json", "raw": "{\n  \"sku\": \"A-1\"\n}" },
        "auth": { "type": "bearer", "token": { "secret": "s-token" } },
        "settings": { "followRedirects": true, "verifyTls": true, "timeoutMs": 30000, "autoHeaders": true },
        "x-unknown-top-level": 1
    });
    let req: Request = serde_json::from_value(file).unwrap();
    assert_eq!(req.method, "POST");
    assert_eq!(
        req.auth,
        Auth::Bearer {
            token: SecretValue::Ref {
                secret: "s-token".into()
            }
        }
    );
    assert_eq!(
        req.body,
        Body::Raw {
            language: RawLanguage::Json,
            raw: "{\n  \"sku\": \"A-1\"\n}".into()
        }
    );
    assert!(!req.query[0].enabled);

    let back = serde_json::to_value(&req).unwrap();
    let again: Request = serde_json::from_value(back.clone()).unwrap();
    assert_eq!(req, again);
    // Stable field order: formatVersion first, then id, name, method.
    let text = serde_json::to_string(&req).unwrap();
    assert!(text.starts_with(r#"{"formatVersion":1,"id":"#));
    // Empty optional fields are omitted.
    assert!(back.get("checks").is_none());
    assert!(back.get("description").is_none());
}

#[test]
fn minimal_request_file_gets_defaults() {
    let req: Request = serde_json::from_value(json!({
        "id": "0193f0c2-0000-7000-8000-000000000002",
        "name": "ping"
    }))
    .unwrap();
    assert_eq!(req.format_version, FORMAT_VERSION);
    assert_eq!(req.method, "GET");
    assert_eq!(req.auth, Auth::Inherit);
    assert_eq!(req.body, Body::None);
    assert_eq!(req.settings, Settings::default());
}

#[test]
fn body_modes_and_auth_types_serialize_as_documented() {
    let form = Body::FormData {
        rows: vec![
            FormRow {
                key: "note".into(),
                part: FormPart::Text { value: "hi".into() },
                content_type: None,
                enabled: true,
            },
            FormRow {
                key: "upload".into(),
                part: FormPart::File {
                    file: Some("files/a.png".into()),
                },
                content_type: Some("image/png".into()),
                enabled: true,
            },
        ],
    };
    assert_eq!(
        serde_json::to_value(&form).unwrap(),
        json!({ "mode": "formData", "rows": [
            { "key": "note", "kind": "text", "value": "hi", "enabled": true },
            { "key": "upload", "kind": "file", "file": "files/a.png", "contentType": "image/png", "enabled": true }
        ]})
    );
    let api = Auth::ApiKey {
        key: "X-Api-Key".into(),
        value: SecretValue::Plain("{{apiKey}}".into()),
        location: ApiKeyLocation::Query,
    };
    assert_eq!(
        serde_json::to_value(&api).unwrap(),
        json!({ "type": "apiKey", "key": "X-Api-Key", "value": "{{apiKey}}", "in": "query" })
    );
    assert_eq!(
        serde_json::to_value(Body::Urlencoded { rows: vec![] }).unwrap(),
        json!({ "mode": "urlencoded", "rows": [] })
    );
}

#[test]
fn environment_variables_store_secret_references_only() {
    let mut env = Environment::new("staging");
    env.variables
        .push(Variable::plain("baseUrl", "https://staging.example.test"));
    env.variables
        .push(Variable::secret("token", SecretId::from("s-1")));
    let v = serde_json::to_value(&env).unwrap();
    assert_eq!(
        v["variables"],
        json!([
            { "key": "baseUrl", "value": "https://staging.example.test", "enabled": true },
            { "key": "token", "secret": "s-1", "enabled": true }
        ])
    );
    let back: Environment = serde_json::from_value(v).unwrap();
    assert_eq!(back, env);
}

#[test]
fn newer_format_versions_are_rejected() {
    assert!(check_format_version(FORMAT_VERSION).is_ok());
    assert_eq!(
        check_format_version(FORMAT_VERSION + 1),
        Err(FormatTooNew {
            found: FORMAT_VERSION + 1,
            supported: FORMAT_VERSION
        })
    );
}

// ---------- variable resolution ----------

#[test]
fn narrowest_scope_wins() {
    let local = [Variable::plain("x", "local")];
    let env = [Variable::plain("x", "env"), Variable::plain("y", "env")];
    let folder_near = [Variable::plain("z", "near")];
    let folder_far = [Variable::plain("z", "far"), Variable::plain("w", "far")];
    let collection = [
        Variable::plain("w", "collection"),
        Variable::plain("c", "c"),
    ];
    let global = [Variable::plain("c", "global"), Variable::plain("g", "g")];
    let set = VariableSet::for_request(
        &local,
        Some(&env),
        &[&folder_near, &folder_far],
        &collection,
        &global,
    );
    let r = resolve("{{x}} {{y}} {{z}} {{w}} {{c}} {{g}}", &set, &NoSecrets).unwrap();
    assert_eq!(r.text, "local env near far c g");
    assert_eq!(set.lookup("y").unwrap().1, Scope::Environment);
}

#[test]
fn disabled_variables_are_skipped() {
    let env = [Variable::plain("host", "env").disabled()];
    let global = [Variable::plain("host", "global")];
    let set = VariableSet::new()
        .with(Scope::Environment, &env)
        .with(Scope::Global, &global);
    assert_eq!(
        resolve("{{host}}", &set, &NoSecrets).unwrap().text,
        "global"
    );
}

#[test]
fn nested_variables_resolve_and_whitespace_is_trimmed() {
    let env = [
        Variable::plain("host", "api.example.test"),
        Variable::plain("baseUrl", "https://{{host}}/v1"),
    ];
    let set = VariableSet::new().with(Scope::Environment, &env);
    let r = resolve("{{ baseUrl }}/orders", &set, &NoSecrets).unwrap();
    assert_eq!(r.text, "https://api.example.test/v1/orders");
    assert!(r.unresolved.is_empty());
}

#[test]
fn unknown_and_reserved_names_stay_literal() {
    let set = VariableSet::new();
    let r = resolve(
        "{{missing}}-{{$guid}}-{{missing}}-{{}}-{{open",
        &set,
        &NoSecrets,
    )
    .unwrap();
    assert_eq!(r.text, "{{missing}}-{{$guid}}-{{missing}}-{{}}-{{open");
    assert_eq!(r.unresolved, vec!["missing".to_owned()]);
}

#[test]
fn cycles_are_reported() {
    let env = [
        Variable::plain("a", "{{b}}"),
        Variable::plain("b", "x{{a}}"),
    ];
    let set = VariableSet::new().with(Scope::Environment, &env);
    assert_eq!(
        resolve("{{a}}", &set, &NoSecrets),
        Err(ResolveError::Cycle("a".into()))
    );
}

#[test]
fn self_reference_to_a_broader_scope_is_still_a_cycle() {
    // Postman-style "token = {{token}}" overrides are not supported; report them.
    let env = [Variable::plain("t", "{{t}}")];
    let set = VariableSet::new().with(Scope::Environment, &env);
    assert!(matches!(
        resolve("{{t}}", &set, &NoSecrets),
        Err(ResolveError::Cycle(_))
    ));
}

#[test]
fn secrets_are_inserted_and_flagged() {
    let env = [Variable::secret("token", SecretId::from("s-1"))];
    let set = VariableSet::new().with(Scope::Environment, &env);
    let vault = secrets(&[("s-1", "abc{{not-a-var}}")]);
    let r = resolve("Bearer {{token}}", &set, &vault).unwrap();
    // Secret contents are inserted verbatim, never expanded.
    assert_eq!(r.text, "Bearer abc{{not-a-var}}");
    assert!(r.used_secret);
    assert!(!format!("{r:?}").contains("abc"));
    assert_eq!(set.secret_ids(), vec![SecretId::from("s-1")]);
}

#[test]
fn missing_secret_is_an_error() {
    let env = [Variable::secret("token", SecretId::from("gone"))];
    let set = VariableSet::new().with(Scope::Environment, &env);
    assert_eq!(
        resolve("{{token}}", &set, &NoSecrets),
        Err(ResolveError::MissingSecret("token".into()))
    );
}

// ---------- request resolution ----------

fn sample_request() -> Request {
    let mut req = Request::new("Create order");
    req.method = "post".into();
    req.url = "{{baseUrl}}/shops/:shopId/orders".into();
    req.path_variables = vec![KeyValue::new("shopId", "{{shop}}")];
    req.query = vec![
        KeyValue::new("dryRun", "true"),
        KeyValue::new("skip", "1").disabled(),
    ];
    req.headers = vec![KeyValue::new("X-Trace", "{{trace}}")];
    req.body = Body::Raw {
        language: RawLanguage::Json,
        raw: r#"{"shop": "{{shop}}"}"#.into(),
    };
    req
}

#[test]
fn request_resolves_url_rows_body() {
    let env = [
        Variable::plain("baseUrl", "http://localhost:8080/api"),
        Variable::plain("shop", "42"),
    ];
    let set = VariableSet::new().with(Scope::Environment, &env);
    let r = resolve_request(&sample_request(), &[], &set, &NoSecrets).unwrap();
    assert_eq!(r.method, "POST");
    assert_eq!(r.url, "http://localhost:8080/api/shops/42/orders");
    assert_eq!(r.query, vec![("dryRun".into(), "true".into())]);
    assert_eq!(r.headers, vec![("X-Trace".into(), "{{trace}}".into())]);
    assert_eq!(r.unresolved, vec!["trace".to_owned()]);
    assert_eq!(
        r.body,
        ResolvedBody::Raw {
            content_type: "application/json",
            text: r#"{"shop": "42"}"#.into()
        }
    );
    assert_eq!(r.auth, ResolvedAuth::None);
    assert!(!r.has_secrets);
}

#[test]
fn auth_is_inherited_from_nearest_parent() {
    let folder = Auth::Inherit;
    let collection = Auth::Bearer {
        token: SecretValue::Ref {
            secret: "s-tok".into(),
        },
    };
    assert_eq!(
        effective_auth(&Auth::Inherit, &[&folder, &collection]),
        &collection
    );
    assert_eq!(effective_auth(&Auth::None, &[&collection]), &Auth::None);
    assert_eq!(
        effective_auth(&Auth::Inherit, &[&Auth::Inherit]),
        &Auth::None
    );

    let vault = secrets(&[("s-tok", "t0ken")]);
    let set = VariableSet::new();
    let r = resolve_request(&sample_request(), &[&folder, &collection], &set, &vault).unwrap();
    assert_eq!(
        r.auth,
        ResolvedAuth::Bearer {
            token: String::from("t0ken").into()
        }
    );
    assert!(r.has_secrets);
    let dbg = format!("{r:?} {:?}", r.auth);
    assert!(!dbg.contains("t0ken"));
}

#[test]
fn basic_auth_password_reference_must_exist() {
    let mut req = Request::new("x");
    req.auth = Auth::Basic {
        username: "{{user}}".into(),
        password: SecretValue::Ref {
            secret: "nope".into(),
        },
    };
    let err = resolve_request(&req, &[], &VariableSet::new(), &NoSecrets).unwrap_err();
    assert_eq!(
        err,
        ResolveError::MissingSecret("basic auth password".into())
    );
}

#[test]
fn path_variables_never_touch_host_port_or_unknown_segments() {
    let mut req = Request::new("x");
    req.url = "http://host:8080/:a/:b/c:d".into();
    req.path_variables = vec![KeyValue::new("a", "1"), KeyValue::new("8080", "bad")];
    let r = resolve_request(&req, &[], &VariableSet::new(), &NoSecrets).unwrap();
    assert_eq!(r.url, "http://host:8080/1/:b/c:d");
}

#[test]
fn disabled_form_rows_are_dropped() {
    let mut req = Request::new("x");
    req.body = Body::FormData {
        rows: vec![
            FormRow {
                key: "a".into(),
                part: FormPart::Text {
                    value: "{{v}}".into(),
                },
                content_type: None,
                enabled: true,
            },
            FormRow {
                key: "b".into(),
                part: FormPart::File { file: None },
                content_type: None,
                enabled: false,
            },
        ],
    };
    let env = [Variable::plain("v", "1")];
    let set = VariableSet::new().with(Scope::Environment, &env);
    let r = resolve_request(&req, &[], &set, &NoSecrets).unwrap();
    assert_eq!(
        r.body,
        ResolvedBody::FormData(vec![ResolvedFormRow {
            key: "a".into(),
            part: ResolvedFormPart::Text("1".into()),
            content_type: None
        }])
    );
}

#[test]
fn zeroize_wipes_resolved_request() {
    use zeroize::Zeroize;
    let mut req = Request::new("x");
    req.url = "http://h/p".into();
    req.headers = vec![KeyValue::new("X-Token", "s3cret")];
    req.body = Body::Raw {
        language: RawLanguage::Text,
        raw: "body".into(),
    };
    req.auth = Auth::Bearer {
        token: SecretValue::Plain("tok".into()),
    };
    let mut r = resolve_request(&req, &[], &VariableSet::new(), &NoSecrets).unwrap();
    r.zeroize();
    assert!(r.url.is_empty());
    assert!(r.headers.is_empty());
    assert_eq!(r.body, ResolvedBody::None);
    assert_eq!(r.auth, ResolvedAuth::None);
}
