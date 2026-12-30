//! Persisted 「国内镜像」 switch: the same handlers must ask the primary
//! registry while off and the mirror registry while on, and the choice must
//! survive a reopened database.
use axum::{
    body::{to_bytes, Body},
    extract::Path,
    http::{Request, StatusCode},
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

async fn request(
    state: &GatewayContext,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "localhost");
    let request = match body {
        Some(body) => builder
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn registry_route(version: &'static str) -> Router {
    Router::new().route(
        "/npm/:package/latest",
        get(move |Path(_package): Path<String>| async move {
            Json(json!({ "name": "demo-mirror", "version": version }))
        }),
    )
}

#[tokio::test]
async fn mirror_switch_selects_the_registry_and_persists() {
    let primary_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let primary_port = primary_listener.local_addr().unwrap().port();
    let primary = tokio::spawn(async move {
        axum::serve(primary_listener, registry_route("1.0.0"))
            .await
            .unwrap()
    });
    let mirror_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mirror_port = mirror_listener.local_addr().unwrap().port();
    let mirror = tokio::spawn(async move {
        axum::serve(mirror_listener, registry_route("2.0.0"))
            .await
            .unwrap()
    });
    std::env::set_var(
        "GATEWAY_NPM_REGISTRY",
        format!("http://127.0.0.1:{primary_port}/npm"),
    );
    std::env::set_var(
        "GATEWAY_NPM_MIRROR",
        format!("http://127.0.0.1:{mirror_port}/npm"),
    );
    std::env::set_var(
        "GATEWAY_PLUGIN_DIST_URL",
        format!("http://127.0.0.1:{primary_port}/dist/"),
    );
    std::env::set_var(
        "GATEWAY_PLUGIN_DIST_MIRROR",
        format!("http://127.0.0.1:{mirror_port}/dist/"),
    );

    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());

    let (status, body) = request(&state, "GET", "/api/v1/market/mirror", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["on"], false, "{body}");

    let (status, body) = request(
        &state,
        "GET",
        "/api/v1/market/packages/latest?package=demo-mirror",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["version"], "1.0.0", "{body}");

    let (status, body) = request(
        &state,
        "POST",
        "/api/v1/market/mirror",
        Some(json!({ "on": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["on"], true, "{body}");
    assert_eq!(body["source"], "mirror", "{body}");
    assert!(
        body["npm_registry"]
            .as_str()
            .unwrap_or_default()
            .contains(&mirror_port.to_string()),
        "{body}"
    );

    let (status, body) = request(
        &state,
        "GET",
        "/api/v1/market/packages/latest?package=demo-mirror",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["version"], "2.0.0", "{body}");

    // The setting is in the database, not process memory.
    drop(state);
    let reopened = context(dir.path());
    let (status, body) = request(&reopened, "GET", "/api/v1/market/mirror", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["on"], true, "{body}");

    primary.abort();
    mirror.abort();
}
