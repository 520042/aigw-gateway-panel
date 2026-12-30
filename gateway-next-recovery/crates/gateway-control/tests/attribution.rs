//! Caller labels: `X-Magpie-Agent` and `X-Magpie-Purpose` reach the request
//! record, and a value that is not a label is dropped rather than stored.
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_domain::{ProviderConnection, ProviderConnectionModel};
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

fn seed(state: &GatewayContext) {
    state
        .store
        .create_provider_connection(
            &ProviderConnection {
                id: "pc_attr".into(),
                provider_id: "demo".into(),
                display_name: "attr".into(),
                site: None,
                implementation_kind: "first_party".into(),
                implementation_id: Some("openai-compatible".into()),
                package_name: None,
                package_version: None,
                package_sha256: None,
                execution_fingerprint: None,
                base_url: Some("https://attr.invalid/v1".into()),
                allow_private: false,
                auth_kind: "none".into(),
                credential_ref: None,
                capabilities: vec!["chat".into(), "models".into()],
                enabled: true,
                status: "ready".into(),
                last_error: None,
                revision: 1,
                created_at: 1,
                updated_at: 1,
                checkin_enabled: true,
            },
            None,
        )
        .unwrap();
    state
        .store
        .replace_provider_connection_models(
            "pc_attr",
            &[ProviderConnectionModel {
                model: "m".into(),
                display_name: None,
                owned_by: None,
                context_window: None,
                max_output_tokens: None,
                modalities: vec!["text".into()],
                reasoning: false,
                free: false,
                rate: 0.0,
                cost: None,
                status: "available".into(),
                fetched_at: Some(1),
                first_seen_at: 1,
                last_seen_at: 1,
            }],
        )
        .unwrap();
}

async fn chat(state: &GatewayContext, agent: &str, purpose: &str) -> StatusCode {
    let key = state.store.create_key("attr-test").unwrap().1;
    let request = Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {key}"))
        .header("x-magpie-agent", agent)
        .header("x-magpie-purpose", purpose)
        .body(Body::from(
            json!({"model":"m","messages":[{"role":"user","content":"hi"}]}).to_string(),
        ))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    // The body is drained so the request finishes and its record is written.
    let _ = to_bytes(response.into_body(), 1 << 20).await;
    status
}

async fn requests(state: &GatewayContext) -> Vec<Value> {
    let request = Request::builder()
        .method("GET")
        .uri("/api/v1/requests")
        .header("host", "localhost")
        .body(Body::empty())
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    serde_json::from_slice::<Vec<Value>>(&bytes).unwrap_or_default()
}

#[tokio::test]
async fn caller_labels_reach_the_request_record_and_bad_ones_are_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state);

    // The upstream does not resolve, so the call fails — but it still finishes
    // and is recorded.
    assert_eq!(chat(&state, "zcode", "cache_keepalive").await, 502);
    // 80 bytes is not a label. (A control character cannot reach this check at
    // all: the HTTP layer refuses such a header value before the gateway sees
    // it, which is why the bound and the character filter are defence in depth.)
    let too_long = "a".repeat(80);
    assert_eq!(chat(&state, &too_long, "probe").await, 502);

    let rows = requests(&state).await;
    assert_eq!(rows.len(), 2, "{rows:?}");
    // `requests()` is newest first.
    assert_eq!(rows[0]["agent"], Value::Null, "{rows:?}");
    assert_eq!(rows[0]["purpose"], "probe", "{rows:?}");
    assert_eq!(rows[1]["agent"], "zcode", "{rows:?}");
    assert_eq!(rows[1]["purpose"], "cache_keepalive", "{rows:?}");
}
