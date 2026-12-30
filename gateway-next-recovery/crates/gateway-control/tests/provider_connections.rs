//! G1 registry: a connection pins the exact implementation and its approved
//! capabilities, while credentials stay as an opaque Vault reference.
use axum::{
    body::{to_bytes, Body},
    extract::State,
    http::{Request, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::{packages::InstalledPackage, Store};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tower::ServiceExt;
fn context(dir: &std::path::Path) -> GatewayContext {
    GatewayContext {
        store: Arc::new(Store::open(&dir.join("db.sqlite")).unwrap()),
        data_dir: None,
        vault: Arc::new(Vault::open(&dir.join("key")).unwrap()),
        relay: OpenAiRelay::new().unwrap(),
        plugins: Arc::new(PluginCatalog::with_builtins()),
        admin_token: None,
        allowed_hosts: Arc::new(vec!["localhost".into(), "127.0.0.1".into()]),
        trust_forwarded_host: false,
        metrics: Arc::new(gateway_control::metrics::Metrics::new()),
        lanes: Arc::new(gateway_control::lanes::LaneRegistry::default()),
        first_byte: Arc::new(gateway_control::first_byte::FirstByteTimeout::default()),
        subscription_refresh: Arc::default(),
        renew_backoff: Arc::default(),
        checkin_ledger: Arc::default(),
        auth_flows: Arc::default(),
        login_flows: Arc::default(),
        loopbacks: Arc::default(),
        providers: Arc::new(gateway_plugin_registry::providers::ProviderCatalog::default()),
        allowances: Arc::default(),
        routing_cursors: Arc::default(),
        progress: Arc::default(),
        otlp: None,
    }
}

/// The fingerprint this exact artefact derives; a connection must name it.
fn fp() -> String {
    gateway_control::execution_fingerprint_for(
        "@magpie-community/opencode-river-auth",
        "0.1.1",
        &"a".repeat(64),
    )
}

fn installed() -> InstalledPackage {
    InstalledPackage {
        id: "pkg_river".into(),
        package: "@magpie-community/opencode-river-auth".into(),
        version: "0.1.1".into(),
        integrity: "sha512-test".into(),
        sha256: "a".repeat(64),
        size_bytes: 1,
        installed_at: 1,
        active: false,
        disabled_at: None,
        manifest: "{}".into(),
        files: "[]".into(),
    }
}

async fn send(app: Router, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "localhost")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn first_party() -> Value {
    json!({
        "provider_id": "river",
        "display_name": "River",
        "site": "river.example",
        "implementation_kind": "first_party",
        "implementation_id": "river-standard",
        "base_url": "https://river.example/v1",
        "auth_kind": "api_key",
        "credential_ref": "sub_river",
        "capabilities": ["chat", "stream", "tools", "models"],
        "enabled": true
    })
}

#[tokio::test]
async fn declared_models_seed_a_connection_with_no_vendor_catalogue() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let mut input = first_party();
    input["provider_id"] = json!("cloudflare-workers-ai");
    input["display_name"] = json!("Cloudflare Workers AI");
    input["site"] = Value::Null;
    input["implementation_id"] = json!("openai-compatible");
    input["credential_ref"] = Value::Null;
    input["secret"] = json!("sk-declared-models");
    input["capabilities"] = json!(["chat", "stream", "models"]);
    input["models"] = json!([
        "@cf/meta/llama-3.3-70b-instruct-fp8-fast",
        "@cf/qwen/qwen2.5-coder-32b-instruct",
        "@cf/qwen/qwen2.5-coder-32b-instruct"
    ]);
    let (status, created) = send(
        router(state.clone()),
        "POST",
        "/api/v1/provider-connections",
        input.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = created["id"].as_str().unwrap();
    let (status, models) = send(
        router(state.clone()),
        "GET",
        &format!("/api/v1/provider-connections/{id}/models"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{models}");
    let names: Vec<&str> = models
        .as_array()
        .expect("model list")
        .iter()
        .filter_map(|row| row["model"].as_str())
        .collect();
    // Declared order, de-duplicated: the list is the catalogue, not a request.
    assert_eq!(
        names,
        vec![
            "@cf/meta/llama-3.3-70b-instruct-fp8-fast",
            "@cf/qwen/qwen2.5-coder-32b-instruct"
        ]
    );

    let mut capped = input.clone();
    capped["display_name"] = json!("Capped");
    capped["models"] = json!((0..257)
        .map(|index| format!("m{index}"))
        .collect::<Vec<_>>());
    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/provider-connections",
        capped,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "MODELS_TOO_MANY");

    let mut invalid = input;
    invalid["display_name"] = json!("Blank model");
    invalid["models"] = json!([""]);
    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/provider-connections",
        invalid,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "MODEL_NAME_INVALID");
}

#[tokio::test]
async fn registers_first_party_connection_and_refuses_unknown_capability() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/provider-connections",
        first_party(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["provider_id"], "river");
    assert_eq!(body["implementation_kind"], "first_party");
    assert_eq!(body["implementation_id"], "river-standard");
    assert_eq!(body["status"], "ready");
    assert_eq!(
        body["capabilities"],
        json!(["chat", "stream", "tools", "models"])
    );

    let (status, list) = send(
        router(state.clone()),
        "GET",
        "/api/v1/provider-connections",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list.as_array().unwrap().len(), 1);

    let unknown = json!({
        "provider_id": "other",
        "display_name": "Other",
        "implementation_kind": "first_party",
        "implementation_id": "other",
        "auth_kind": "none",
        "capabilities": ["execute-shell"]
    });
    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/provider-connections",
        unknown,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "CAPABILITY_UNKNOWN");

    // An enabled key-based connection without an account reference is visible as
    // unconfigured, not silently "ready".
    let mut unconfigured = first_party();
    unconfigured["credential_ref"] = Value::Null;
    unconfigured["site"] = json!("river-alt.example");
    unconfigured["provider_id"] = json!("river-alt");
    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/provider-connections",
        unconfigured,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["status"], "unconfigured");
}

/// A platform whose catalogue is a fixed manifest has nothing to fetch. Its
/// declared models must be seeded at create time, or the new add flow would
/// create an empty connection and then report a sync failure that is really a
/// platform property.
#[tokio::test]
async fn a_static_catalogue_is_seeded_on_connection_creation() {
    let dir = tempfile::tempdir().unwrap();
    let provider_dir = dir.path().join("providers");
    let manifest_dir = provider_dir.join("static-demo");
    std::fs::create_dir_all(&manifest_dir).unwrap();
    std::fs::write(
        manifest_dir.join("provider.toml"),
        r#"
id = "static-demo"
name = { default = "Static Demo" }
group = "official"
login = "none"
base_url = "https://static.example/v1"
plugin_id = "openai-compatible"
static_models = true
models = ["static-one", "static-two"]
"#,
    )
    .unwrap();
    let catalogue = gateway_plugin_registry::providers::load_provider_dir(&provider_dir).unwrap();
    let mut state = context(dir.path());
    state.providers = Arc::new(catalogue);

    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/provider-connections",
        json!({
            "provider_id": "static-demo",
            "display_name": "Static Demo",
            "implementation_kind": "first_party",
            "implementation_id": "openai-compatible",
            "auth_kind": "none",
            "capabilities": ["chat", "models"],
            "enabled": true
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["status"], "ready");
    assert_eq!(body["checkin_enabled"], true);
    let id = body["id"].as_str().unwrap();
    let (status, models) = send(
        router(state.clone()),
        "GET",
        &format!("/api/v1/provider-connections/{id}/models"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{models}");
    let names: Vec<&str> = models
        .as_array()
        .unwrap()
        .iter()
        .map(|model| model["model"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["static-one", "static-two"], "{models}");
}

#[tokio::test]
async fn package_connection_must_match_the_installed_artefact_and_rejects_mixed_implementations() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    state
        .store
        .insert_installed_package(&installed(), b"tarball")
        .unwrap();
    let package = json!({
        "provider_id": "qoder",
        "display_name": "Qoder",
        "site": "qoder.com",
        "implementation_kind": "package",
        "package": {
            "name": installed().package,
            "version": installed().version,
            "sha256": installed().sha256,
            "execution_fingerprint": fp()
        },
        "auth_kind": "oauth",
        "enabled": false
    });
    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/provider-connections",
        package.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["implementation_kind"], "package");
    assert_eq!(body["status"], "disabled");

    // Same provider/site, different implementation: explicit conflict.
    let mut conflicting = package.clone();
    conflicting["implementation_kind"] = json!("first_party");
    conflicting["implementation_id"] = json!("qoder-native");
    conflicting["package"] = Value::Null;
    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/provider-connections",
        conflicting,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "PROVIDER_IMPLEMENTATION_CONFLICT");

    // Wrong digest is not "an older install"; it names a different artefact.
    let mut mismatch = package.clone();
    mismatch["provider_id"] = json!("qoder-other");
    mismatch["site"] = json!("qoder.cn");
    mismatch["package"]["sha256"] = json!("b".repeat(64));
    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/provider-connections",
        mismatch,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["code"], "PACKAGE_IDENTITY_MISMATCH");

    // A fingerprint that is not this artefact's is refused: accepting any string
    // made the pin a label nobody could check.
    let mut bad_fp = package.clone();
    bad_fp["provider_id"] = json!("qoder-badfp");
    bad_fp["site"] = json!("qoder.badfp");
    bad_fp["package"]["execution_fingerprint"] = json!("host-v1+river");
    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/provider-connections",
        bad_fp,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "EXECUTION_FINGERPRINT_MISMATCH");

    // A package not installed at all is rejected before any registration.
    let mut absent = package;
    absent["package"]["name"] = json!("@magpie-community/not-installed");
    absent["provider_id"] = json!("qoder-absent");
    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/provider-connections",
        absent,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["code"], "PACKAGE_NOT_INSTALLED");
}

#[tokio::test]
async fn delete_is_scoped_and_credentials_are_only_opaque_references() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/provider-connections",
        first_party(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = body["id"].as_str().unwrap().to_owned();
    assert!(id.starts_with("pc_"));
    assert_eq!(body["credential_ref"], "sub_river");
    // The response never carries credential bytes or hashes.
    let text = body.to_string();
    assert!(!text.contains("token"));
    assert!(!text.contains("secret"));

    let (status, one) = send(
        router(state.clone()),
        "GET",
        &format!("/api/v1/provider-connections/{id}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(one["id"], id);

    let (status, _) = send(
        router(state.clone()),
        "DELETE",
        &format!("/api/v1/provider-connections/{id}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = send(
        router(state.clone()),
        "GET",
        &format!("/api/v1/provider-connections/{id}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "PROVIDER_CONNECTION_NOT_FOUND");

    let mut bad_ref = first_party();
    bad_ref["credential_ref"] = json!("has space");
    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/provider-connections",
        bad_ref,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "CREDENTIAL_REF_INVALID");
}

#[tokio::test]
async fn approval_is_explicit_and_revisioned_without_touching_identity() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let mut draft = first_party();
    draft["capabilities"] = json!([]);
    draft["enabled"] = json!(false);
    draft["credential_ref"] = Value::Null;
    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/provider-connections",
        draft,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["status"], "disabled");
    assert_eq!(body["capabilities"], json!([]));
    assert_eq!(
        body["checkin_enabled"], true,
        "automatic check-in defaults on"
    );
    let id = body["id"].as_str().unwrap().to_owned();

    let (status, body) = send(
        router(state.clone()),
        "PATCH",
        &format!("/api/v1/provider-connections/{id}"),
        json!({"capabilities": ["chat", "models"], "enabled": true, "credential_ref": "sub_river"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["capabilities"], json!(["chat", "models"]));
    assert_eq!(body["status"], "ready");
    assert_eq!(body["revision"], 2);
    // Identity is immutable: implementation fields are unchanged.
    assert_eq!(body["implementation_id"], "river-standard");

    let (status, body) = send(
        router(state.clone()),
        "PATCH",
        &format!("/api/v1/provider-connections/{id}"),
        json!({"capabilities": ["shell"]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "CAPABILITY_UNKNOWN");

    let (status, body) = send(
        router(state.clone()),
        "PATCH",
        &format!("/api/v1/provider-connections/{id}"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "EMPTY_CONNECTION_PATCH");

    // Disabling keeps the approved capability list; it only changes the state.
    let (status, body) = send(
        router(state.clone()),
        "PATCH",
        &format!("/api/v1/provider-connections/{id}"),
        json!({"enabled": false}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "disabled");
    assert_eq!(body["capabilities"], json!(["chat", "models"]));

    // A check-in-only patch changes exactly that switch; the capability set and
    // identity stay as they were.
    let (status, body) = send(
        router(state.clone()),
        "PATCH",
        &format!("/api/v1/provider-connections/{id}"),
        json!({"checkin_enabled": false}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["checkin_enabled"], false);
    assert_eq!(body["capabilities"], json!(["chat", "models"]));
    assert_eq!(body["implementation_id"], "river-standard");
}

#[tokio::test]
async fn a_checkin_patch_keeps_a_connection_holding_a_direct_key_ready() {
    // A direct API key lives in `encrypted_secret`, not in `credential_ref`.
    // Recomputing status from the reference alone demoted a working connection to
    // `unconfigured` the first time an unrelated switch was toggled.
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let mut draft = first_party();
    draft["credential_ref"] = Value::Null;
    draft["secret"] = json!("sk-runtime-generated-not-a-real-key");
    draft["capabilities"] = json!(["chat", "models", "checkin"]);
    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/provider-connections",
        draft,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["status"], "ready");
    let id = body["id"].as_str().unwrap().to_owned();

    let (status, body) = send(
        router(state.clone()),
        "PATCH",
        &format!("/api/v1/provider-connections/{id}"),
        json!({"checkin_enabled": false}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "ready", "the stored key still counts");
    assert_eq!(body["checkin_enabled"], false);
}

#[tokio::test]
async fn a_key_patched_into_an_existing_connection_becomes_ready() {
    // A connection created before its key existed is `unconfigured`; pasting the
    // key later must make it usable without recreating it (the account editor's
    // "API key" form), and must never silently compete with a bound account.
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let mut draft = first_party();
    draft["credential_ref"] = Value::Null;
    draft["capabilities"] = json!(["chat", "models"]);
    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/provider-connections",
        draft,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["status"], "unconfigured");
    let id = body["id"].as_str().unwrap().to_owned();

    let (status, body) = send(
        router(state.clone()),
        "PATCH",
        &format!("/api/v1/provider-connections/{id}"),
        json!({"secret": "   "}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "SECRET_INVALID");

    let (status, body) = send(
        router(state.clone()),
        "PATCH",
        &format!("/api/v1/provider-connections/{id}"),
        json!({"secret": "sk-runtime-generated-not-a-real-key"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "ready");
    assert!(
        state
            .store
            .provider_connection_secret(&id)
            .unwrap()
            .is_some(),
        "the key must reach the vault"
    );

    // A connection bound to an account refuses a key: the account wins at request
    // time, so accepting the key would look saved and never be used.
    let (_, bound) = send(
        router(state.clone()),
        "POST",
        "/api/v1/provider-connections",
        first_party(),
    )
    .await;
    let bound_id = bound["id"].as_str().unwrap().to_owned();
    let (status, body) = send(
        router(state.clone()),
        "PATCH",
        &format!("/api/v1/provider-connections/{bound_id}"),
        json!({"secret": "sk-runtime-generated-not-a-real-key"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "CREDENTIAL_SOURCE_CONFLICT");
}

struct ModelsFlag {
    fail: AtomicBool,
}

struct ChatSeen {
    models: std::sync::Mutex<Vec<String>>,
}

async fn routed_models(State(_seen): State<Arc<ChatSeen>>) -> axum::response::Response {
    Json(json!({
        "object": "list",
        "data": [{"id": "model-a", "owned_by": "acme", "context_length": 128000}]
    }))
    .into_response()
}

async fn chat_upstream(
    State(seen): State<Arc<ChatSeen>>,
    request: axum::extract::Request,
) -> axum::response::Response {
    let bytes = to_bytes(request.into_body(), 64 * 1024).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    seen.models
        .lock()
        .unwrap()
        .push(body["model"].as_str().unwrap_or("").to_owned());
    Json(json!({
        "id": "chatcmpl-1", "object": "chat.completion", "created": 1, "model": body["model"],
        "choices": [{"index": 0, "finish_reason": "stop",
                     "message": {"role": "assistant", "content": "ok"}}],
        "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
    }))
    .into_response()
}

async fn connection_models(State(flag): State<Arc<ModelsFlag>>) -> axum::response::Response {
    if flag.fail.load(Ordering::SeqCst) {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    Json(json!({
        "object": "list",
        "data": [
            {"id": "model-a", "owned_by": "acme", "context_length": 128000, "max_output_tokens": 4096},
            {"id": "model-b", "owned_by": "acme", "reasoning": true}
        ]
    }))
    .into_response()
}

#[tokio::test]
async fn syncs_and_serves_only_an_approved_first_party_catalogue() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let flag = Arc::new(ModelsFlag {
        fail: AtomicBool::new(false),
    });
    let app = Router::new()
        .route("/v1/models", get(connection_models))
        .with_state(flag.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let mut draft = first_party();
    draft["provider_id"] = json!("first-party-catalogue");
    draft["implementation_id"] = json!("openai-compatible");
    draft["base_url"] = json!(format!("http://127.0.0.1:{port}/v1"));
    draft["auth_kind"] = json!("none");
    draft["credential_ref"] = Value::Null;
    draft["capabilities"] = json!([]);
    draft["enabled"] = json!(false);
    draft["allow_private"] = json!(true);
    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/provider-connections",
        draft,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = body["id"].as_str().unwrap().to_owned();

    // No approval: the catalogue cannot be read, let alone refreshed.
    let (status, body) = send(
        router(state.clone()),
        "GET",
        &format!("/api/v1/provider-connections/{id}/models"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "CAPABILITY_NOT_APPROVED");

    let (status, body) = send(
        router(state.clone()),
        "PATCH",
        &format!("/api/v1/provider-connections/{id}"),
        json!({"capabilities": ["models"], "enabled": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = send(
        router(state.clone()),
        "POST",
        &format!("/api/v1/provider-connections/{id}/sync"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body.as_array().unwrap().len(), 2);
    assert_eq!(body[0]["model"], "model-a");
    assert_eq!(body[0]["context_window"], 128000);

    // A failed refresh keeps the last-good catalogue instead of publishing empty.
    flag.fail.store(true, Ordering::SeqCst);
    let (status, _) = send(
        router(state.clone()),
        "POST",
        &format!("/api/v1/provider-connections/{id}/sync"),
        json!({}),
    )
    .await;
    assert!(status.is_server_error(), "{status}");
    let (status, body) = send(
        router(state.clone()),
        "GET",
        &format!("/api/v1/provider-connections/{id}/models"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn explicit_connection_target_routes_chat_and_never_falls_back() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(ChatSeen {
        models: std::sync::Mutex::new(Vec::new()),
    });
    let app = Router::new()
        .route("/v1/models", get(routed_models))
        .route("/v1/chat/completions", post(chat_upstream))
        .with_state(seen.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let mut draft = first_party();
    draft["provider_id"] = json!("routed-one");
    draft["implementation_id"] = json!("openai-compatible");
    draft["base_url"] = json!(format!("http://127.0.0.1:{port}/v1"));
    draft["auth_kind"] = json!("none");
    draft["credential_ref"] = Value::Null;
    draft["capabilities"] = json!([]);
    draft["enabled"] = json!(false);
    draft["allow_private"] = json!(true);
    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/provider-connections",
        draft,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = body["id"].as_str().unwrap().to_owned();

    let (status, body) = send(
        router(state.clone()),
        "PATCH",
        &format!("/api/v1/provider-connections/{id}"),
        json!({"capabilities": ["chat", "models"], "enabled": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = send(
        router(state.clone()),
        "POST",
        &format!("/api/v1/provider-connections/{id}/sync"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let key = state.store.create_key("test").unwrap().1;
    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/v1/models")
                .header("host", "localhost")
                .header("authorization", format!("Bearer {key}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    let listing: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(listing["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry["id"] == format!("model-a@{id}")));

    // Alias and group both accept a connection target and dispatch to it.
    let (status, body) = send(
        router(state.clone()),
        "PUT",
        "/api/v1/routes",
        json!({"alias": "connection-alias", "source_id": id, "model": "model-a"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/chat/completions",
        json!({"model": "connection-alias", "messages": [{"role": "user", "content": "hi"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = send(
        router(state.clone()),
        "PUT",
        "/api/v1/groups",
        json!({"name": "connection-group", "members": [{"source_id": id, "model": "model-a"}]}),
    )
    .await;
    assert!(status.is_success(), "{body}");
    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/chat/completions",
        json!({"model": "connection-group", "messages": [{"role": "user", "content": "hi"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let request =
        json!({"model": format!("model-a@{id}"), "messages": [{"role": "user", "content": "hi"}]});
    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/chat/completions",
        request.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["choices"][0]["message"]["content"], "ok");
    assert_eq!(
        seen.models.lock().unwrap().last().map(String::as_str),
        Some("model-a")
    );

    // The Anthropic entry shares the same resolver, so an explicit connection
    // target must work there without a second registration path.
    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/messages")
                .header("host", "localhost")
                .header("authorization", format!("Bearer {key}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::to_vec(&json!({
                        "model": format!("model-a@{id}"),
                        "max_tokens": 16,
                        "messages": [{"role": "user", "content": "hi"}]
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    let anthropic: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(anthropic["content"][0]["text"], "ok");

    // Disabled connection: explicit target fails, it does not drop to a source.
    let (status, _) = send(
        router(state.clone()),
        "PATCH",
        &format!("/api/v1/provider-connections/{id}"),
        json!({"enabled": false}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/chat/completions",
        request.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "CONNECTION_DISABLED");

    // Unapproved chat capability is a routing refusal, not an adapter fallback.
    let (status, _) = send(
        router(state.clone()),
        "PATCH",
        &format!("/api/v1/provider-connections/{id}"),
        json!({"enabled": true, "capabilities": ["models"]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/chat/completions",
        request,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "CAPABILITY_NOT_APPROVED");

    let (status, body) = send(
        router(state.clone()),
        "POST",
        "/api/v1/chat/completions",
        json!({"model": "model-a@pc_missing", "messages": [{"role": "user", "content": "hi"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "CONNECTION_NOT_FOUND");
}
