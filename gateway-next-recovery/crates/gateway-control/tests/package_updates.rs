//! Explicit package update check: npm `latest`, dist index fallback, and a
//! stable per-package error instead of inventing an update.
use axum::{
    body::{to_bytes, Body},
    extract::{Path, State},
    http::{Request, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::{packages::InstalledPackage, Store};
use serde_json::{json, Value};
use std::sync::Arc;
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

struct Fixture {
    port: u16,
}

async fn npm_latest(State(state): State<Arc<Fixture>>, Path(package): Path<String>) -> Response {
    if package == "demo-npm" || package == "demo-current" {
        return Json(json!({"name": package, "version": "2.0.0"})).into_response();
    }
    if package == "demo-dist" {
        return StatusCode::NOT_FOUND.into_response();
    }
    let _ = state.port;
    StatusCode::NOT_FOUND.into_response()
}

async fn dist_index() -> Json<Value> {
    Json(json!({
        "version": 1,
        "packages": {
            "demo-dist": {"versions": {"1.0.0": {}, "1.1.0": {}}}
        }
    }))
}

fn installed(package: &str, version: &str) -> InstalledPackage {
    InstalledPackage {
        id: format!("pkg_{package}_{version}"),
        package: package.into(),
        version: version.into(),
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

#[tokio::test]
async fn update_check_uses_npm_latest_then_dist_and_reports_errors() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = Router::new()
        .route("/npm/:package/latest", get(npm_latest))
        .route("/dist/index.json", get(dist_index))
        .with_state(Arc::new(Fixture { port }));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    std::env::set_var(
        "GATEWAY_NPM_REGISTRY",
        format!("http://127.0.0.1:{port}/npm"),
    );
    std::env::set_var(
        "GATEWAY_PLUGIN_DIST_URL",
        format!("http://127.0.0.1:{port}/dist/"),
    );

    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    for (package, version) in [
        ("demo-npm", "1.0.0"),
        ("demo-dist", "1.0.0"),
        ("demo-none", "1.0.0"),
    ] {
        let bytes = b"placeholder";
        state
            .store
            .insert_installed_package(&installed(package, version), bytes)
            .unwrap();
    }
    // The active version is the one an update compares against; an older kept
    // for rollback must not keep "update available" true.
    let mut older = installed("demo-current", "1.0.0");
    older.active = false;
    state
        .store
        .insert_installed_package(&older, b"placeholder")
        .unwrap();
    let mut current = installed("demo-current", "2.0.0");
    current.active = true;
    state
        .store
        .insert_installed_package(&current, b"placeholder")
        .unwrap();
    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/market/packages/updates")
                .header("host", "localhost")
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), 256 * 1024).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    let packages = body["packages"].as_array().unwrap();
    assert_eq!(packages.len(), 4);
    let npm = packages
        .iter()
        .find(|entry| entry["package"] == "demo-npm")
        .unwrap();
    assert_eq!(npm["latest_version"], "2.0.0");
    assert_eq!(npm["source"], "npm");
    assert_eq!(npm["update_available"], true);
    let dist = packages
        .iter()
        .find(|entry| entry["package"] == "demo-dist")
        .unwrap();
    assert_eq!(dist["latest_version"], "1.1.0");
    assert_eq!(dist["source"], "dist");
    assert_eq!(dist["update_available"], true);
    let current = packages
        .iter()
        .find(|entry| entry["package"] == "demo-current")
        .unwrap();
    assert_eq!(current["current_version"], "2.0.0");
    assert_eq!(current["update_available"], false, "{current}");
    let none = packages
        .iter()
        .find(|entry| entry["package"] == "demo-none")
        .unwrap();
    assert_eq!(none["update_available"], false);
    assert_eq!(none["error"], "PACKAGE_UPDATE_UNAVAILABLE");

    // The install form asks for one package's latest version so it can prefill
    // the exact-version field; a missing package is a stable 404, not a guess.
    for (package, expected, source) in
        [("demo-npm", "2.0.0", "npm"), ("demo-dist", "1.1.0", "dist")]
    {
        let response = router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/market/packages/latest?package={package}"))
                    .header("host", "localhost")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["version"], expected);
        assert_eq!(body["source"], source);
    }
    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/market/packages/latest?package=demo-none")
                .header("host", "localhost")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}
