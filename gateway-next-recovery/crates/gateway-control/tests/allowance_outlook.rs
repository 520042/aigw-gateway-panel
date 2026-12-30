//! The allowance outlook: what the trend says, and which connections are about
//! to waste what they have left.
//!
//! Every assertion here is about a distinction an operator would act on, so the
//! boundaries matter more than the happy path: 24% versus 25%, 49% versus 50%,
//! "no deadline reported" versus "no deadline ever", and "not enough history"
//! versus "not falling".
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

/// One enabled connection, with no allowance reader of its own.
fn seed(state: &GatewayContext, id: &str) -> String {
    let connection_id = format!("pc_{id}");
    let now = 1;
    state
        .store
        .create_provider_connection(
            &ProviderConnection {
                id: connection_id.clone(),
                provider_id: format!("prov-{id}"),
                display_name: format!("Connection {id}"),
                site: None,
                implementation_kind: "first_party".into(),
                implementation_id: Some("openai-compatible".into()),
                package_name: None,
                package_version: None,
                package_sha256: None,
                execution_fingerprint: None,
                base_url: Some("http://127.0.0.1:1/v1".into()),
                allow_private: true,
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
            &connection_id,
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
                fetched_at: Some(now),
                first_seen_at: now,
                last_seen_at: now,
            }],
        )
        .unwrap();
    connection_id
}

async fn get(state: &GatewayContext, uri: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("GET")
        .uri(uri)
        .header("host", "localhost")
        .body(Body::empty())
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// The outlook row for one connection.
async fn outlook_row(state: &GatewayContext, connection_id: &str) -> Value {
    let (status, body) = get(state, "/api/v1/allowances").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["connection_id"] == connection_id)
        .unwrap_or_else(|| panic!("no row for {connection_id} in {body}"))
        .clone()
}

/// Put a reading into the live cache the way a successful refresh would.
fn put_reading(state: &GatewayContext, connection_id: &str, used: f64, expires_at: Option<u64>) {
    let window = match expires_at {
        Some(at) => json!([{ "name": "week", "used": used, "resetsAt": at }]),
        None => json!([{ "name": "week", "used": used }]),
    };
    let reading = gateway_control::allowance::parse_usage(
        &json!({ "windows": window }),
        "package",
        gateway_domain::now_ms(),
    );
    state.allowances.put(connection_id, reading);
}

/// Seed `count` hourly trend points ending now, at `share_at(index)`.
fn seed_history(
    state: &GatewayContext,
    connection_id: &str,
    count: u64,
    share_at: impl Fn(u64) -> f64,
) {
    let now_hour = gateway_control::allowance::hour_of(gateway_domain::now_ms());
    for step in 0..count {
        let hour = now_hour.saturating_sub(count - 1 - step);
        state
            .store
            .save_allowance_hour(
                connection_id,
                hour,
                hour * 3_600_000,
                Some(share_at(step)),
                None,
                false,
                None,
            )
            .unwrap();
    }
}

#[tokio::test]
async fn a_connection_with_no_reader_is_listed_as_unknown_not_as_healthy() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let id = seed(&state, "a");
    let row = outlook_row(&state, &id).await;
    assert_eq!(row["known"], false, "{row}");
    assert_eq!(row["provenance"], "none", "{row}");
    assert_eq!(row["warning"], Value::Null, "{row}");
    // It is still listed: "we cannot read this" is information the panel must
    // show, not an entry to hide.
    assert_eq!(row["left_share"], Value::Null, "{row}");
}

#[tokio::test]
async fn a_full_allowance_expiring_in_three_days_is_flagged_as_waste() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let id = seed(&state, "a");
    put_reading(
        &state,
        &id,
        10.0,
        Some(gateway_domain::now_ms() + 3 * 86_400_000),
    );
    let row = outlook_row(&state, &id).await;
    assert_eq!(row["warning"], "unused_before_expiry", "{row}");
    assert_eq!(row["left_share"], 0.9, "{row}");
    let hours = row["hours_to_expiry"].as_f64().unwrap();
    assert!((hours - 72.0).abs() < 1.0, "{hours}");
}

#[tokio::test]
async fn the_waste_threshold_sits_exactly_at_fifty_percent() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let at_half = seed(&state, "half");
    put_reading(
        &state,
        &at_half,
        50.0,
        Some(gateway_domain::now_ms() + 86_400_000),
    );
    assert_eq!(
        outlook_row(&state, &at_half).await["warning"],
        "unused_before_expiry"
    );

    let below = seed(&state, "below");
    put_reading(
        &state,
        &below,
        51.0,
        Some(gateway_domain::now_ms() + 86_400_000),
    );
    assert_eq!(
        outlook_row(&state, &below).await["warning"],
        "expiring_soon"
    );
}

#[tokio::test]
async fn the_attention_floor_sits_exactly_at_twenty_five_percent() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let at_floor = seed(&state, "floor");
    put_reading(
        &state,
        &at_floor,
        75.0,
        Some(gateway_domain::now_ms() + 86_400_000),
    );
    assert_eq!(
        outlook_row(&state, &at_floor).await["warning"],
        "expiring_soon"
    );

    let under = seed(&state, "under");
    put_reading(
        &state,
        &under,
        76.0,
        Some(gateway_domain::now_ms() + 86_400_000),
    );
    assert_eq!(outlook_row(&state, &under).await["warning"], Value::Null);
}

#[tokio::test]
async fn a_spent_account_is_not_warned_about() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let id = seed(&state, "a");
    put_reading(
        &state,
        &id,
        100.0,
        Some(gateway_domain::now_ms() + 86_400_000),
    );
    let row = outlook_row(&state, &id).await;
    assert_eq!(row["spent"], true, "{row}");
    // There is nothing left to waste, so a deadline is not news.
    assert_eq!(row["warning"], Value::Null, "{row}");
}

#[tokio::test]
async fn a_connection_with_no_reported_deadline_gets_no_warning() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let id = seed(&state, "a");
    put_reading(&state, &id, 10.0, None);
    let row = outlook_row(&state, &id).await;
    // Not "expires never": the vendor said nothing, so there is no deadline to
    // warn about and none to assume.
    assert_eq!(row["expires_at"], Value::Null, "{row}");
    assert_eq!(row["hours_to_expiry"], Value::Null, "{row}");
    assert_eq!(row["warning"], Value::Null, "{row}");
}

#[tokio::test]
async fn a_falling_trend_produces_a_runway_and_a_flat_one_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let falling = seed(&state, "falling");
    seed_history(&state, &falling, 10, |step| 0.9 - step as f64 * 0.02);
    put_reading(&state, &falling, 72.0, None);
    let row = outlook_row(&state, &falling).await;
    let burn = &row["burn"];
    assert!(burn.is_object(), "{row}");
    assert_eq!(burn["samples"], 10, "{row}");
    assert!(
        (burn["rate_per_hour"].as_f64().unwrap() - 0.02).abs() < 1e-9,
        "{row}"
    );

    let flat = seed(&state, "flat");
    seed_history(&state, &flat, 10, |_| 0.5);
    put_reading(&state, &flat, 50.0, None);
    let flat_row = outlook_row(&state, &flat).await;
    assert_eq!(
        flat_row["burn"],
        Value::Null,
        "a flat line has no runway: {flat_row}"
    );
}

#[tokio::test]
async fn too_little_history_yields_no_estimate() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let id = seed(&state, "a");
    seed_history(&state, &id, 4, |step| 0.9 - step as f64 * 0.02);
    put_reading(&state, &id, 84.0, None);
    let row = outlook_row(&state, &id).await;
    assert_eq!(row["burn"], Value::Null, "{row}");
    assert_eq!(row["history"].as_array().unwrap().len(), 4, "{row}");
}

#[tokio::test]
async fn a_reset_stops_the_estimate_instead_of_reporting_growth() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let id = seed(&state, "a");
    // Eight hours falling, then a reset to full and two hours of light use.
    let now_hour = gateway_control::allowance::hour_of(gateway_domain::now_ms());
    for step in 0..8u64 {
        let hour = now_hour.saturating_sub(9 - step);
        let share = 0.6 - step as f64 * 0.02;
        state
            .store
            .save_allowance_hour(&id, hour, hour * 3_600_000, Some(share), None, false, None)
            .unwrap();
    }
    for step in 0..2u64 {
        let hour = now_hour.saturating_sub(1 - step);
        let share = 0.99 - step as f64 * 0.01;
        state
            .store
            .save_allowance_hour(&id, hour, hour * 3_600_000, Some(share), None, false, None)
            .unwrap();
    }
    put_reading(&state, &id, 2.0, None);
    let row = outlook_row(&state, &id).await;
    // Only two points since the reset: not enough, and crucially not the
    // negative rate that averaging across the reset would produce.
    assert_eq!(row["burn"], Value::Null, "{row}");
}

#[tokio::test]
async fn one_hour_holds_one_row_and_the_last_write_wins() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let id = seed(&state, "a");
    state
        .store
        .save_allowance_hour(&id, 100, 100 * 3_600_000, Some(0.9), None, false, None)
        .unwrap();
    state
        .store
        .save_allowance_hour(
            &id,
            100,
            100 * 3_600_000 + 300_000,
            Some(0.8),
            None,
            false,
            None,
        )
        .unwrap();
    let history = state.store.allowance_history(100).unwrap();
    let points = history.get(&id).unwrap();
    assert_eq!(points.len(), 1, "{points:?}");
    assert_eq!(points[0].left_share, Some(0.8));
    assert_eq!(points[0].read_at, 100 * 3_600_000 + 300_000);
}

#[tokio::test]
async fn the_prune_drops_old_points_and_keeps_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let id = seed(&state, "a");
    for hour in [10u64, 20, 30] {
        state
            .store
            .save_allowance_hour(&id, hour, hour * 3_600_000, Some(0.5), None, false, None)
            .unwrap();
    }
    let removed = state.store.prune_allowance_history(20).unwrap();
    assert_eq!(removed, 1);
    let history = state.store.allowance_history(0).unwrap();
    let hours: Vec<u64> = history.get(&id).unwrap().iter().map(|p| p.hour).collect();
    assert_eq!(hours, vec![20, 30]);
}

#[tokio::test]
async fn a_window_longer_than_retention_is_refused_not_clamped() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    for query in ["hours=0", "hours=337"] {
        let (status, body) = get(&state, &format!("/api/v1/allowances?{query}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}: {body}");
        assert_eq!(body["error"]["code"], "INVALID_HOURS", "{body}");
    }
    let (status, body) = get(&state, "/api/v1/allowances?hours=336").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["window_hours"], 336, "{body}");
    assert_eq!(body["retention_hours"], 336, "{body}");
}

#[tokio::test]
async fn connections_that_need_attention_come_first_soonest_deadline_first() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let now = gateway_domain::now_ms();
    let later = seed(&state, "later");
    put_reading(&state, &later, 10.0, Some(now + 6 * 86_400_000));
    let sooner = seed(&state, "sooner");
    put_reading(&state, &sooner, 10.0, Some(now + 2 * 86_400_000));
    let quiet = seed(&state, "quiet");
    put_reading(&state, &quiet, 10.0, Some(now + 60 * 86_400_000));
    let (status, body) = get(&state, "/api/v1/allowances").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let order: Vec<&str> = body["connections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["connection_id"].as_str().unwrap())
        .collect();
    assert_eq!(order, vec![sooner.as_str(), later.as_str(), quiet.as_str()]);
}
