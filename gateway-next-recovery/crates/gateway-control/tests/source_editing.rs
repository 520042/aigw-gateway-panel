//! Source editing must not destroy evidence it cannot recreate.
//!
//! Health status and the verification checks are the only record that an
//! upstream was ever actually working. They are expensive to reproduce (a real
//! call, sometimes a paid one), so an edit that cannot possibly have affected
//! connectivity must leave them alone — while an edit that does affect it must
//! invalidate them. These tests pin both directions, because the failure mode is
//! silent: nothing errors, the operator's evidence just quietly disappears.
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_domain::{AuthKind, RequestRecord, Source, Usage};
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::Store;
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

fn context(dir: &std::path::Path) -> GatewayContext {
    GatewayContext {
        store: Arc::new(Store::open(&dir.join("db.sqlite")).unwrap()),
        vault: Arc::new(Vault::open(&dir.join("key")).unwrap()),
        relay: OpenAiRelay::new().unwrap(),
        plugins: Arc::new(PluginCatalog::with_builtins()),
        admin_token: None,
        allowed_hosts: Arc::new(vec!["localhost".into(), "127.0.0.1".into()]),
        trust_forwarded_host: false,
        metrics: Arc::new(gateway_control::metrics::Metrics::new()),
        subscription_refresh: Arc::default(),
        auth_flows: Arc::default(),
        login_flows: Arc::default(),
        // A test context has no catalogue unless the case is about one.
        providers: Arc::new(gateway_plugin_registry::providers::ProviderCatalog::default()),
    }
}

fn seed_source(state: &GatewayContext, status: &str) -> Source {
    let source = Source {
        id: "src_edit".into(),
        name: "Alpha".into(),
        base_url: "https://alpha.example/v1".into(),
        auth_kind: AuthKind::None,
        plugin_id: "openai-compatible".into(),
        provider_id: None,
        enabled: true,
        allow_private: false,
        is_demo: false,
        models: vec!["model-a".into()],
        has_secret: false,
        status: status.into(),
        last_error: None,
        updated_at: 1,
    };
    state.store.save_source(source.clone(), None).unwrap();
    source
}

async fn put_source(state: &GatewayContext, body: Value) -> (StatusCode, Value) {
    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri("/api/v1/sources/src_edit")
                .header("host", "localhost:8830")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&body).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn body(name: &str, base_url: &str, models: &[&str]) -> Value {
    json!({
        "name": name,
        "base_url": base_url,
        "auth_kind": "none",
        "enabled": true,
        "allow_private": false,
        "models": models,
        "clear_secret": false,
    })
}

#[tokio::test]
async fn renaming_a_source_preserves_its_health_status() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed_source(&state, "verified");
    // Only the display name changes: connectivity cannot have changed, so the
    // verified result must survive.
    let (status, saved) = put_source(
        &state,
        body("Alpha renamed", "https://alpha.example/v1", &["model-a"]),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["name"], "Alpha renamed");
    assert_eq!(
        saved["status"], "verified",
        "a rename must not discard a verified result"
    );
}

#[tokio::test]
async fn changing_connectivity_invalidates_the_health_status() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed_source(&state, "verified");
    // A different host can fail in ways the old result says nothing about.
    let (status, saved) = put_source(
        &state,
        body("Alpha", "https://beta.example/v1", &["model-a"]),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(
        saved["status"], "untested",
        "a new destination must not inherit the old verdict"
    );

    // Same for the model list: a newly added model has never been proven.
    let (status, saved) = put_source(
        &state,
        body("Alpha", "https://beta.example/v1", &["model-a", "model-b"]),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["status"], "untested");

    // And disabling the source is also a connectivity change.
    seed_source(&state, "verified");
    let mut disabled = body("Alpha", "https://alpha.example/v1", &["model-a"]);
    disabled["enabled"] = json!(false);
    let (status, saved) = put_source(&state, disabled).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["status"], "untested");
}

#[tokio::test]
async fn an_error_status_survives_a_rename_too() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let mut source = seed_source(&state, "error");
    source.last_error = Some("upstream_rate_limited".into());
    state.store.save_source(source, None).unwrap();
    let (status, saved) = put_source(
        &state,
        body("Alpha renamed", "https://alpha.example/v1", &["model-a"]),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    // Both halves of the evidence: what went wrong, and that it went wrong.
    assert_eq!(saved["status"], "error");
    assert_eq!(saved["last_error"], "upstream_rate_limited");
}

#[tokio::test]
async fn request_history_is_trimmed_so_the_table_cannot_grow_forever() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    // The console reads at most 200 rows; the storage bound is what stops the
    // database (and every backup) growing for the life of the deployment.
    let retained = gateway_storage::requests::RETAINED_REQUESTS;
    for index in 0..(retained + 25) {
        state
            .store
            .record(&RequestRecord {
                id: format!("req_{index:06}"),
                source_id: "src_edit".into(),
                model: "model-a".into(),
                key_id: None,
                status: "success".into(),
                status_code: 200,
                error_code: None,
                stream: false,
                ttfb_ms: None,
                duration_ms: 1,
                usage: Usage::default(),
                created_at: index as u64,
            })
            .unwrap();
    }
    let rows = state.store.requests().unwrap();
    assert_eq!(
        rows.len(),
        200,
        "the console still sees its 200 most recent"
    );
    // The newest row must be present and the oldest must be gone.
    assert_eq!(
        rows.first().unwrap().id,
        format!("req_{:06}", retained + 24)
    );
    assert!(state.store.count_requests().unwrap() <= retained);
}
