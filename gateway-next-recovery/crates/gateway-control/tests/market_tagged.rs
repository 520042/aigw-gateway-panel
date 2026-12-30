//! GitHub tagged catalogue: fetch, trim, cache. Discovery only — no install.
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    response::IntoResponse,
    routing::get,
    Json, Router,
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::Store;
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

/// The catalogue address is a process environment variable, so tests that set it
/// must not overlap: they run in one process and would overwrite each other's
/// source, which is a flake, not a finding.
///
/// Async-aware on purpose: a `std::sync::MutexGuard` held across `.await` in a
/// multi-threaded runtime can deadlock the worker, and clippy refuses it outright.
async fn serial() -> tokio::sync::MutexGuard<'static, ()> {
    static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    LOCK.lock().await
}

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

async fn request(state: &GatewayContext) -> (StatusCode, Value) {
    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .uri("/api/v1/market/tagged")
                .header("host", "localhost")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn tagged() -> impl IntoResponse {
    Json(json!({
        "version": 1,
        "generated": "2026-12-01T00:00:00Z",
        "plugins": [
            {
                "spec": "github:owner/repo",
                "repo": "owner/repo",
                "owner": "owner",
                "stars": 42,
                "pushed": "2026-11-30T00:00:00Z",
                "license": "MIT",
                "description": "A plugin",
                "package": "@scope/tagged",
                "kind": "provider",
                "icon": "data:image/png;base64,AAAA"
            },
            {
                "spec": "plain-npm",
                "repo": "owner/other",
                "owner": "other",
                "stars": 7,
                "package": "plain-npm",
                "icon": "https://example.invalid/icon.png"
            }
        ]
    }))
}

#[tokio::test]
async fn tagged_is_trimmed_and_cached() {
    let _serial = serial().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = Router::new().route("/tagged.json", get(tagged));
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    std::env::set_var(
        "GATEWAY_MARKET_TAGGED_URL",
        format!("http://127.0.0.1:{port}/tagged.json"),
    );
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (status, body) = request(&state).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["available"], true, "{body}");
    let plugins = body["plugins"].as_array().unwrap();
    assert_eq!(plugins.len(), 2, "{body}");
    assert_eq!(plugins[0]["package"], "@scope/tagged");
    assert_eq!(plugins[0]["stars"], 42);
    assert_eq!(plugins[0]["icon"], Value::Null, "data icons are dropped");
    assert_eq!(plugins[1]["icon"], "https://example.invalid/icon.png");
    assert_eq!(
        body["error"],
        Value::Null,
        "a fresh read reports no failure"
    );
    assert_eq!(
        body["source_url"]
            .as_str()
            .map(|url| url.contains(&port.to_string())),
        Some(true),
        "the answering address is reported: {body}"
    );

    // The second answer comes from the in-memory cache; the fixture can be gone.
    task.abort();
    let (status, body) = request(&state).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["plugins"].as_array().unwrap().len(), 2);
}

/// With the 「国内镜像」 switch on, the mirror is tried first and the primary is
/// the fallback. Trying the primary first is what made a mirrored deployment wait
/// on raw.githubusercontent for 50–70 seconds.
#[tokio::test]
async fn the_mirror_is_tried_before_the_primary() {
    let _serial = serial().await;
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    state.store.set_market_mirror(true).unwrap();
    let mirror = tagged_fixture_url().await;
    std::env::set_var("GATEWAY_MARKET_TAGGED_MIRROR", &mirror);
    // A primary that would fail the request if it were asked at all.
    std::env::set_var(
        "GATEWAY_MARKET_TAGGED_URL",
        "http://127.0.0.1:1/tagged.json",
    );
    let (status, body) = request(&state).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["source_url"], mirror.as_str(), "{body}");
    assert_eq!(body["plugins"].as_array().unwrap().len(), 2);
    std::env::remove_var("GATEWAY_MARKET_TAGGED_MIRROR");
}

/// A dead mirror must not break discovery: the primary is still asked.
#[tokio::test]
async fn a_dead_mirror_falls_back_to_the_primary() {
    let _serial = serial().await;
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    state.store.set_market_mirror(true).unwrap();
    std::env::set_var(
        "GATEWAY_MARKET_TAGGED_MIRROR",
        "http://127.0.0.1:1/tagged.json",
    );
    let primary = tagged_fixture_url().await;
    std::env::set_var("GATEWAY_MARKET_TAGGED_URL", &primary);
    let (status, body) = request(&state).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["source_url"], primary.as_str(), "{body}");
    assert_eq!(
        body["error"],
        Value::Null,
        "a fallback success is not a failure"
    );
    std::env::remove_var("GATEWAY_MARKET_TAGGED_MIRROR");
}

/// A restart must not re-download 8 MB, and a source that has gone away must not
/// blank the shelf: a fresh process answers from the copy on disk and labels it.
#[tokio::test]
async fn a_restart_serves_the_copy_on_disk_when_the_source_is_gone() {
    let _serial = serial().await;
    let dir = tempfile::tempdir().unwrap();
    let first = context(dir.path());
    std::env::set_var("GATEWAY_MARKET_TAGGED_URL", tagged_fixture_url().await);
    let (status, _) = request(&first).await;
    assert_eq!(status, StatusCode::OK);

    // A second process against the same database, pointed at a dead address: the
    // in-memory cache is empty and only the disk copy can answer. Port 1 refuses
    // instantly, so this does not depend on a timeout.
    std::env::set_var(
        "GATEWAY_MARKET_TAGGED_URL",
        "http://127.0.0.1:1/tagged.json",
    );
    let restarted = context(dir.path());
    let (status, body) = request(&restarted).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["plugins"].as_array().unwrap().len(), 2, "{body}");
    assert!(
        body["error"]
            .as_str()
            .is_some_and(|error| !error.is_empty()),
        "a stale copy must be labelled, not passed off as current: {body}"
    );
}

async fn tagged_fixture_url() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = Router::new().route("/tagged.json", get(tagged));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://127.0.0.1:{port}/tagged.json")
}
