//! Alias chains: the ordered fallback list must survive a save/read round trip
//! exactly, because the console shows that order and the gateway tries it in that
//! order. A silently reordered or truncated chain would look correct in the panel
//! and fail in production.
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_domain::{AuthKind, Source};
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
        providers: Arc::new(gateway_plugin_registry::providers::ProviderCatalog::default()),
    }
}

fn seed_source(state: &GatewayContext, id: &str, models: &[&str], enabled: bool) -> Source {
    let source = Source {
        id: id.into(),
        name: id.to_owned(),
        base_url: format!("https://{id}.example/v1"),
        auth_kind: AuthKind::None,
        plugin_id: "openai-compatible".into(),
        provider_id: None,
        enabled,
        allow_private: false,
        is_demo: false,
        models: models.iter().map(|m| (*m).to_owned()).collect(),
        has_secret: false,
        status: "ok".into(),
        last_error: None,
        updated_at: 1,
    };
    state.store.save_source(source.clone(), None).unwrap();
    source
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
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

fn aliases(value: &Value) -> Vec<(String, String)> {
    value["targets"]
        .as_array()
        .expect("targets must always be present")
        .iter()
        .map(|t| {
            (
                t["source_id"].as_str().unwrap().to_owned(),
                t["model"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_chain_round_trips_in_the_order_it_was_saved() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed_source(&state, "src_a", &["gpt-4o"], true);
    seed_source(&state, "src_b", &["gpt-4o"], true);
    seed_source(&state, "src_c", &["gpt-4o"], true);

    // Deliberately not alphabetical and not the order the sources were created
    // in, so a reader that rebuilt the list from the source table would fail.
    let (status, saved) = send(
        &state,
        "PUT",
        "/api/v1/routes",
        json!({
            "alias": "main",
            "targets": [
                {"source_id": "src_c", "model": "gpt-4o"},
                {"source_id": "src_a", "model": "gpt-4o"},
                {"source_id": "src_b", "model": "gpt-4o"}
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    // The primary fields repeat the first target, so older readers still work.
    assert_eq!(saved["source_id"], "src_c");
    assert_eq!(saved["model"], "gpt-4o");

    let (status, listed) = send(&state, "GET", "/api/v1/routes", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let routes = listed.as_array().unwrap();
    assert_eq!(routes.len(), 1);
    assert_eq!(routes[0]["alias"], "main");
    assert_eq!(
        routes[0]["source_id"], "src_c",
        "primary drifted from targets[0]"
    );
    assert_eq!(
        aliases(&routes[0]),
        vec![
            ("src_c".to_owned(), "gpt-4o".to_owned()),
            ("src_a".to_owned(), "gpt-4o".to_owned()),
            ("src_b".to_owned(), "gpt-4o".to_owned()),
        ]
    );
}

#[tokio::test]
async fn a_single_target_alias_reads_back_as_a_one_entry_chain() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed_source(&state, "src_a", &["gpt-4o"], true);
    // The single-target shape predates chains and must keep working unchanged.
    let (status, _) = send(
        &state,
        "PUT",
        "/api/v1/routes",
        json!({"alias": "solo", "source_id": "src_a", "model": "gpt-4o"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, listed) = send(&state, "GET", "/api/v1/routes", Value::Null).await;
    assert_eq!(
        aliases(&listed[0]),
        vec![("src_a".to_owned(), "gpt-4o".to_owned())],
        "a plain alias must report one target, not an empty chain"
    );
}

#[tokio::test]
async fn saving_a_chain_replaces_the_previous_one_completely() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed_source(&state, "src_a", &["gpt-4o"], true);
    seed_source(&state, "src_b", &["gpt-4o"], true);
    for targets in [
        json!([{"source_id":"src_a","model":"gpt-4o"},{"source_id":"src_b","model":"gpt-4o"}]),
        // Shorter than before: the dropped entry must be gone, not appended to.
        json!([{"source_id":"src_b","model":"gpt-4o"}]),
    ] {
        let (status, _) = send(
            &state,
            "PUT",
            "/api/v1/routes",
            json!({"alias": "main", "targets": targets}),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
    }
    let (_, listed) = send(&state, "GET", "/api/v1/routes", Value::Null).await;
    assert_eq!(
        aliases(&listed[0]),
        vec![("src_b".to_owned(), "gpt-4o".to_owned())]
    );
}

#[tokio::test]
async fn a_chain_naming_a_disabled_source_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed_source(&state, "src_a", &["gpt-4o"], true);
    seed_source(&state, "src_off", &["gpt-4o"], false);
    // A chain entry that can never be reached would advertise a fallback that
    // fails the moment it is used, so it is rejected at save time.
    let (status, body) = send(
        &state,
        "PUT",
        "/api/v1/routes",
        json!({"alias":"main","targets":[
            {"source_id":"src_a","model":"gpt-4o"},
            {"source_id":"src_off","model":"gpt-4o"}
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "INVALID_MODEL_ROUTE");
}

#[tokio::test]
async fn a_duplicate_target_in_one_chain_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed_source(&state, "src_a", &["gpt-4o"], true);
    // The second copy would be unreachable, making the chain look longer than it is.
    let (status, body) = send(
        &state,
        "PUT",
        "/api/v1/routes",
        json!({"alias":"main","targets":[
            {"source_id":"src_a","model":"gpt-4o"},
            {"source_id":"src_a","model":"gpt-4o"}
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}
