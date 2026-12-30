//! Community registry: discovery, cache and offline behaviour.
//!
//! Nothing here downloads or runs a package. The test only proves the catalogue
//! is parsed and cached, unsupported types are marked, and an offline refresh
//! keeps the last valid payload.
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
        providers: Arc::new(
            gateway_plugin_registry::providers::load_provider_dir(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/providers"),
            )
            .unwrap(),
        ),
        allowances: Arc::default(),
        routing_cursors: Arc::default(),
        progress: Arc::default(),
        otlp: None,
    }
}

async fn request(state: &GatewayContext, method: &str, uri: &str) -> (StatusCode, Value) {
    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("host", "localhost")
                .header("content-type", "application/json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 256 * 1024).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn registry() -> impl IntoResponse {
    Json(json!({
        "version": 1,
        "plugins": [
            {"package": "@magpie-community/opencode-demo-auth", "name": "Demo", "providers": ["apk-qoder"], "replaces": "qoder", "summary": {"en": "Demo provider", "zh": "演示接入源"}},
            {"package": "@magpie-community/agent-demo", "name": "Agent Demo", "kind": "agent", "summary": {"en": "An agent", "zh": "一个 Agent"}},
            {"package": "@magpie-community/page-demo", "name": "Page Demo", "kind": "page", "summary": {"en": "A page", "zh": "一个页面"}}
        ]
    }))
}

#[tokio::test]
async fn the_registry_is_discovered_cached_and_browsable_offline() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = Router::new().route("/registry.json", get(registry));
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    std::env::set_var(
        "GATEWAY_MARKET_URL",
        format!("http://127.0.0.1:{port}/registry.json"),
    );
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (status, body) = request(&state, "GET", "/api/v1/market").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["never_fetched"], true);
    assert_eq!(body["entries"], json!([]));

    let (status, body) = request(&state, "POST", "/api/v1/market/refresh").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["never_fetched"], false);
    assert_eq!(body["entries"].as_array().unwrap().len(), 3);
    let provider = body["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["package"] == "@magpie-community/opencode-demo-auth")
        .unwrap();
    assert_eq!(provider["category"], "provider");
    assert_eq!(provider["supported"], true);
    // `runnable` is a fact about the host binary, not about this registry row.
    assert_eq!(
        provider["runnable"],
        json!(gateway_control::host_available())
    );
    assert_eq!(provider["known_provider_ids"], json!(["apk-qoder"]));
    assert_eq!(provider["replaces"], json!(["qoder"]));
    let agent = body["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["category"] == "agent")
        .unwrap();
    // Every magpie kind is installable now; a non-provider is registered but not
    // routed as a model (its capability runs in the isolated host).
    assert_eq!(agent["supported"], true);
    // An agent package is listed but its runtime is not executed, and that is
    // stated as the reason instead of the old catch-all "non-provider
    // capability". (A page package does run now, so it is no longer grouped
    // with agent here.)
    assert_eq!(agent["blocked_reason"], "PLUGIN_AGENT_RUNTIME_NOT_EXECUTED");
    assert_eq!(agent["runnable"], false);

    let page = body["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["category"] == "page")
        .expect("the fixture lists a page package");
    assert_eq!(page["runnable"], true, "a package page runs: {page}");
    assert_eq!(page["blocked_reason"], "NONE", "{page}");

    // The catalogue survives a failed refresh: the source is gone, the cache stays.
    task.abort();
    let (status, _) = request(&state, "POST", "/api/v1/market/refresh").await;
    assert!(status.is_server_error(), "{status}");
    let (status, body) = request(&state, "GET", "/api/v1/market").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["entries"].as_array().unwrap().len(), 3);

    // A cache older than the freshness window is reported stale, still browsable.
    state
        .store
        .save_market_cache(
            &serde_json::to_string(&json!({"version": 1, "plugins": []})).unwrap(),
            "http://127.0.0.1/registry.json",
            1,
        )
        .unwrap();
    let (_, body) = request(&state, "GET", "/api/v1/market").await;
    assert_eq!(body["stale"], true);
}

/// npm's search index is the only stats source: one query per keyword, filtered
/// to the catalogue, never one request per package.
#[tokio::test]
async fn market_stats_read_npm_search_and_filter_to_the_catalogue() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = Router::new().route(
        "/search",
        get(|axum::extract::Query(query): axum::extract::Query<std::collections::HashMap<String, String>>| async move {
            let _ = query;
            Json(json!({
                "objects": [
                    {"package": {"name": "@magpie-community/opencode-demo-auth", "version": "1.2.3", "publisher": {"username": "yetone"}, "links": {"repository": "https://github.com/x/y"}, "date": "2026-12-01T00:00:00Z"}, "downloads": {"weekly": 1234, "monthly": 5000}},
                    {"package": {"name": "unrelated-package", "version": "9.9.9"}, "downloads": {"weekly": 99}},
                ]
            }))
        }),
    );
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    std::env::set_var(
        "GATEWAY_NPM_SEARCH_URL",
        format!("http://127.0.0.1:{port}/search"),
    );
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    state
        .store
        .save_market_cache(
            &serde_json::to_string(&json!({
                "version": 1,
                "plugins": [
                    {"package": "@magpie-community/opencode-demo-auth", "name": "Demo", "providers": ["apk-qoder"]},
                    {"package": "@magpie-community/agent-demo", "name": "Agent Demo", "kind": "agent"},
                ]
            }))
            .unwrap(),
            "http://127.0.0.1/registry.json",
            gateway_domain::now_ms(),
        )
        .unwrap();

    let (status, body) = request(&state, "GET", "/api/v1/market/stats").await;
    task.abort();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["available"], true, "{body}");
    let stats = &body["packages"]["@magpie-community/opencode-demo-auth"];
    assert_eq!(stats["weekly_downloads"], 1234, "{body}");
    assert_eq!(stats["version"], "1.2.3", "{body}");
    assert_eq!(stats["publisher"], "yetone", "{body}");
    assert!(body["packages"]["unrelated-package"].is_null(), "{body}");
}
