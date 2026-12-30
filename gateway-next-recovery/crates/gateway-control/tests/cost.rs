//! Money: a request's cost is written once, from the price known then —
//! the catalogue's own price first, the models.dev snapshot second.
//!
//! Each property is checked from what the gateway stored, not from its own
//! opinion: the request row's `cost_usd` and the overview's totals.
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_domain::{ModelCost, ProviderConnection, ProviderConnectionModel};
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::{prices::PriceRow, Store};
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::net::TcpListener;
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

async fn mock_upstream() -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let app = Router::new().route("/v1/chat/completions", post(handle));
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (base, task)
}

async fn handle(body: axum::body::Bytes) -> Response {
    // "long" answers with a prompt past the 200k threshold, so the long-context
    // rate set is what gets charged.
    let model = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|value| value["model"].as_str().map(str::to_owned))
        .unwrap_or_default();
    let prompt = if model == "long" { 250_000 } else { 1_000 };
    Json(json!({
        "id": "cmpl-mock",
        "object": "chat.completion",
        "choices": [{"index": 0, "message": {"role": "assistant", "content": "ok"}, "finish_reason": "stop"}],
        "usage": {"prompt_tokens": prompt, "completion_tokens": 500, "total_tokens": prompt + 500}
    }))
    .into_response()
}

fn seed(state: &GatewayContext, base_url: &str, model: &str, cost: Option<ModelCost>) {
    state
        .store
        .create_provider_connection(
            &ProviderConnection {
                id: "pc_cost".into(),
                provider_id: "mock-vendor".into(),
                display_name: "cost".into(),
                site: None,
                implementation_kind: "first_party".into(),
                implementation_id: Some("openai-compatible".into()),
                package_name: None,
                package_version: None,
                package_sha256: None,
                execution_fingerprint: None,
                base_url: Some(base_url.to_owned()),
                allow_private: true,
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
            "pc_cost",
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
                cost,
                status: "available".into(),
                fetched_at: Some(1),
                first_seen_at: 1,
                last_seen_at: 1,
            }],
        )
        .unwrap();
}

async fn chat(state: &GatewayContext, model: &str) -> (StatusCode, Value) {
    let key = state.store.create_key("cost-test").unwrap().1;
    let request = Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {key}"))
        .body(Body::from(
            json!({"model": model, "messages": [{"role": "user", "content": "hi"}]}).to_string(),
        ))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn get(state: &GatewayContext, uri: &str) -> (StatusCode, Value) {
    let response = router(state.clone())
        .oneshot(
            Request::get(uri)
                .header("host", "localhost")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn recorded_cost(records: &Value) -> Value {
    records
        .as_array()
        .and_then(|rows| rows.first())
        .map(|row| row["cost_usd"].clone())
        .unwrap_or(Value::Null)
}

#[tokio::test]
async fn the_catalogue_price_wins_and_is_written_once() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (base, _task) = mock_upstream().await;
    // The catalogue says US$1 / US$2 per million tokens.
    seed(
        &state,
        &base,
        "m",
        Some(ModelCost {
            input: 1.0,
            output: Some(2.0),
            cache_read: None,
            cache_write: None,
        }),
    );
    // A conflicting public price must not override the catalogue's own word.
    state
        .store
        .replace_model_prices(&[PriceRow {
            provider: "mock-vendor".into(),
            model: "m".into(),
            cost: ModelCost {
                input: 99.0,
                output: Some(99.0),
                cache_read: None,
                cache_write: None,
            },
            over_200k: None,
            currency: "USD".into(),
            source: "test".into(),
            fetched_at: 1,
        }])
        .unwrap();

    let (status, body) = chat(&state, "m").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (.., records) = get(&state, "/api/v1/requests").await;
    // 1000 input × $1/M + 500 output × $2/M = 0.001 + 0.001.
    assert_eq!(recorded_cost(&records), json!(0.002), "{records}");

    // The console can see which half of the price rule applies to each model.
    let (status, models) = get(&state, "/api/v1/provider-connections/pc_cost/models").await;
    assert_eq!(status, StatusCode::OK, "{models}");
    assert_eq!(models[0]["price"]["source"], "catalogue");
    assert_eq!(models[0]["price"]["input"], 1.0);
}

#[tokio::test]
async fn the_public_snapshot_covers_a_model_the_catalogue_did_not_price() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (base, _task) = mock_upstream().await;
    seed(&state, &base, "m", None);
    // No provider-specific row: the provider-agnostic row is the only price, and
    // it exists only when the feed agreed with itself.
    state
        .store
        .replace_model_prices(&[PriceRow {
            provider: String::new(),
            model: "m".into(),
            cost: ModelCost {
                input: 3.0,
                output: Some(6.0),
                cache_read: None,
                cache_write: None,
            },
            over_200k: None,
            currency: "USD".into(),
            source: "models.dev".into(),
            fetched_at: 42,
        }])
        .unwrap();

    let (status, _) = chat(&state, "m").await;
    assert_eq!(status, StatusCode::OK);
    let (.., records) = get(&state, "/api/v1/requests").await;
    // 1000 × $3/M + 500 × $6/M.
    assert_eq!(recorded_cost(&records), json!(0.006), "{records}");

    let (status, models) = get(&state, "/api/v1/provider-connections/pc_cost/models").await;
    assert_eq!(status, StatusCode::OK, "{models}");
    assert_eq!(models[0]["price"]["source"], "models.dev");
    assert_eq!(models[0]["price"]["input"], 3.0);

    let (status, summary) = get(&state, "/api/v1/market/prices").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(summary["rows"], 1);
    assert_eq!(summary["fetched_at"], 42);
    assert_eq!(summary["source"], "models.dev");
}

#[tokio::test]
async fn no_price_means_unknown_not_free_and_insights_say_how_much_is_priced() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (base, _task) = mock_upstream().await;
    seed(&state, &base, "m", None);

    let (status, _) = chat(&state, "m").await;
    assert_eq!(status, StatusCode::OK);
    let (.., records) = get(&state, "/api/v1/requests").await;
    assert_eq!(recorded_cost(&records), Value::Null, "unknown is null");

    let (status, insights) = get(&state, "/api/v1/insights?window=1h").await;
    assert_eq!(status, StatusCode::OK, "{insights}");
    assert_eq!(insights["totals"]["cost_usd"], 0.0);
    assert_eq!(insights["totals"]["priced_calls"], 0, "a floor of zero");
    assert_eq!(insights["models"][0]["priced_calls"], 0);
    assert_eq!(insights["models"][0]["calls"], 1);
}

#[tokio::test]
async fn a_request_past_200k_tokens_is_charged_at_the_long_context_rate() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (base, _task) = mock_upstream().await;
    seed(&state, &base, "long", None);
    // Base $1/$2 per million; past 200k tokens the vendor charges $4/$8 on the
    // whole prompt. Charging only the excess, or the base rate, would both be
    // wrong in opposite directions.
    state
        .store
        .replace_model_prices(&[PriceRow {
            provider: String::new(),
            model: "long".into(),
            cost: ModelCost {
                input: 1.0,
                output: Some(2.0),
                cache_read: None,
                cache_write: None,
            },
            over_200k: Some(ModelCost {
                input: 4.0,
                output: Some(8.0),
                cache_read: None,
                cache_write: None,
            }),
            currency: "USD".into(),
            source: "models.dev".into(),
            fetched_at: 1,
        }])
        .unwrap();

    let (status, _) = chat(&state, "long").await;
    assert_eq!(status, StatusCode::OK);
    let (.., records) = get(&state, "/api/v1/requests").await;
    // 250,000 × $4/M + 500 × $8/M = 1.0 + 0.004.
    assert_eq!(recorded_cost(&records), json!(1.004), "{records}");
}

/// The catalogue is provider-scoped: two providers selling the same model id keep
/// their own entries, and an unknown provider is empty rather than borrowed.
#[test]
fn the_catalogue_snapshot_is_provider_scoped() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("db.sqlite")).unwrap();
    let entries = [
        ("vendor-a", "shared", r#"{"limit":{"context":10}}"#),
        ("vendor-b", "shared", r#"{"limit":{"context":20}}"#),
    ];
    let rows: Vec<gateway_storage::prices::CatalogRow> = entries
        .iter()
        .map(
            |(provider, model, entry)| gateway_storage::prices::CatalogRow {
                provider: provider.to_string(),
                model: model.to_string(),
                entry: entry.to_string(),
            },
        )
        .collect();
    store.replace_catalog_models(&rows, 7).unwrap();
    let a = store.catalog_models("vendor-a").unwrap();
    assert_eq!(a["shared"]["limit"]["context"], 10);
    let b = store.catalog_models("vendor-b").unwrap();
    assert_eq!(b["shared"]["limit"]["context"], 20);
    assert!(store.catalog_models("vendor-c").unwrap().is_empty());
}
