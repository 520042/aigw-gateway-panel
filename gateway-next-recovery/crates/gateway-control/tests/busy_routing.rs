//! "Busy models last": a vendor-reported load pushes a member behind the ready
//! ones in the group plan, and a cleared report puts it back.
//!
//! The report reaches the gateway through a plugin (`input.magpie.load`) and the
//! host plumbing is covered in `package_chat.rs`; this test pins the routing
//! half: the plan the console shows is the order a request would try.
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

fn seed(state: &GatewayContext, id: &str, model: &str) {
    let now = 1;
    state
        .store
        .create_provider_connection(
            &ProviderConnection {
                id: format!("pc_{id}"),
                provider_id: "demo".into(),
                display_name: id.into(),
                site: None,
                implementation_kind: "first_party".into(),
                implementation_id: Some("openai-compatible".into()),
                package_name: None,
                package_version: None,
                package_sha256: None,
                execution_fingerprint: None,
                base_url: Some(format!("https://{id}.example/v1")),
                allow_private: false,
                auth_kind: "none".into(),
                credential_ref: None,
                capabilities: vec!["chat".into(), "models".into()],
                enabled: true,
                status: "ready".into(),
                last_error: None,
                revision: 1,
                created_at: now,
                updated_at: now,
                checkin_enabled: true,
            },
            None,
        )
        .unwrap();
    state
        .store
        .replace_provider_connection_models(
            &format!("pc_{id}"),
            &[ProviderConnectionModel {
                model: model.into(),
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
                fetched_at: Some(now),
                first_seen_at: now,
                last_seen_at: now,
            }],
        )
        .unwrap();
}

async fn send(state: &GatewayContext, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "localhost")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn order(body: &Value) -> Vec<String> {
    body["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| member["source_id"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn a_reported_busy_model_goes_last_and_a_cleared_report_puts_it_back() {
    // The threshold is process-wide, so this test owns it and the file has no
    // other test that plans a group.
    std::env::remove_var("GATEWAY_BUSY_LOAD_PERCENT");
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "a", "m-a");
    seed(&state, "b", "m-b");
    let (status, saved) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"auto","members":[
            {"source_id":"pc_a","model":"m-a"},
            {"source_id":"pc_b","model":"m-b"}
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");

    // No report: the listed order, and nothing claims a load.
    let (status, planned) = send(&state, "GET", "/api/v1/groups/auto/plan", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{planned}");
    assert_eq!(order(&planned), ["pc_a", "pc_b"]);
    assert_eq!(planned["members"][0]["load"], Value::Null);
    assert_eq!(planned["members"][0]["busy"], false);

    // A fresh report above the threshold demotes only that member.
    std::env::set_var("GATEWAY_BUSY_LOAD_PERCENT", "80");
    state.metrics.report_load("m-a", 90);
    let (_, planned) = send(&state, "GET", "/api/v1/groups/auto/plan", Value::Null).await;
    assert_eq!(order(&planned), ["pc_b", "pc_a"], "{planned}");
    let busy = &planned["members"][1];
    assert_eq!(busy["source_id"], "pc_a");
    assert_eq!(busy["busy"], true);
    assert_eq!(busy["load"], 90);
    // The ready member reports no load rather than a zero one.
    assert_eq!(planned["members"][0]["load"], Value::Null);

    // A load at or below the threshold is not busy: 80 is the line, not past it.
    state.metrics.report_load("m-a", 80);
    let (_, planned) = send(&state, "GET", "/api/v1/groups/auto/plan", Value::Null).await;
    assert_eq!(order(&planned), ["pc_a", "pc_b"], "{planned}");
    assert_eq!(planned["members"][0]["busy"], false);

    // The vendor says it is unknown again.
    state.metrics.report_load("m-a", 95);
    state.metrics.clear_load("m-a");
    let (_, planned) = send(&state, "GET", "/api/v1/groups/auto/plan", Value::Null).await;
    assert_eq!(order(&planned), ["pc_a", "pc_b"]);

    // Threshold off means the report is shown but never reorders.
    std::env::remove_var("GATEWAY_BUSY_LOAD_PERCENT");
    state.metrics.report_load("m-a", 99);
    let (_, planned) = send(&state, "GET", "/api/v1/groups/auto/plan", Value::Null).await;
    assert_eq!(order(&planned), ["pc_a", "pc_b"]);
    assert_eq!(planned["members"][0]["busy"], false);
    assert_eq!(planned["members"][0]["load"], 99);
}
