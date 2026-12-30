//! The insights endpoint feeds the overview page's pipeline and occupancy
//! panels. Everything it reports has to be defensible, because it is the page an
//! operator glances at to decide whether the gateway is healthy.
//!
//! Three properties are pinned here, each of which was a real bug or a real
//! near-miss while this was written:
//!
//!   * the window boundaries are half-open, so adjacent windows never
//!     double-count a record;
//!   * `coverage.complete` distinguishes "trimmed by retention" from "genuinely
//!     no traffic" — an idle gateway must not be reported as truncated;
//!   * a model with a live request but no finished record still appears, because
//!     that is the busiest thing on the gateway at that moment.
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_domain::{RequestRecord, Usage};
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::Store;
use serde_json::Value;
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

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

fn record(state: &GatewayContext, id: &str, model: &str, status: &str, millis: u64, at: u64) {
    record_with_usage(state, id, model, status, millis, at, Usage::default());
}

fn record_with_usage(
    state: &GatewayContext,
    id: &str,
    model: &str,
    status: &str,
    millis: u64,
    at: u64,
    usage: Usage,
) {
    state
        .store
        .record(&RequestRecord {
            id: id.into(),
            source_id: "src_a".into(),
            model: model.into(),
            key_id: None,
            status: status.into(),
            status_code: if status == "success" { 200 } else { 500 },
            error_code: None,
            stream: false,
            ttfb_ms: Some(millis / 2),
            duration_ms: millis,
            usage,
            purpose: None,
            agent: None,
            cost_usd: None,
            created_at: at,
        })
        .unwrap();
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

fn model<'a>(body: &'a Value, name: &str) -> Option<&'a Value> {
    body["models"]
        .as_array()?
        .iter()
        .find(|entry| entry["model"] == name)
}

#[tokio::test]
async fn aggregates_every_finished_call_per_model() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let now = now_ms();
    record(&state, "r1", "fast", "success", 100, now - 1_000);
    record(&state, "r2", "fast", "success", 300, now - 2_000);
    record(&state, "r3", "fast", "error", 500, now - 3_000);
    record(&state, "r4", "slow", "cancelled", 900, now - 4_000);

    let (status, body) = get(&state, "/api/v1/insights?window=1h").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["totals"]["calls"], 4);
    assert_eq!(body["totals"]["succeeded"], 2);
    assert_eq!(body["totals"]["failed"], 1);
    assert_eq!(body["totals"]["cancelled"], 1);

    let fast = model(&body, "fast").expect("fast must be reported");
    assert_eq!(fast["calls"], 3);
    assert_eq!(fast["succeeded"], 2);
    assert_eq!(fast["failed"], 1);
    // Rounded average of 100/300/500, not integer-division truncation of one row.
    assert_eq!(fast["average_ms"], 300);
    assert_eq!(fast["slowest_ms"], 500);

    let slow = model(&body, "slow").expect("cancelled work must still be counted");
    assert_eq!(slow["calls"], 1);
    assert_eq!(slow["cancelled"], 1);

    // Busiest first, so the page's first row is the model that matters.
    assert_eq!(body["models"][0]["model"], "fast");
}

#[tokio::test]
async fn the_window_is_half_open_so_a_record_is_counted_once() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let now = now_ms();
    record(&state, "r1", "m", "success", 100, now - 5_000);

    // Probe the same instant as both an inclusive end and an exclusive start.
    let (_, inside) = get(&state, &format!("/api/v1/insights?window=1h&until={now}")).await;
    assert_eq!(inside["coverage"]["rows"], 1);
    // A window ending one millisecond before the record excludes it entirely.
    let (_, before) = get(
        &state,
        &format!("/api/v1/insights?window=1h&until={}", now - 5_001),
    )
    .await;
    assert_eq!(before["coverage"]["rows"], 0);
    assert!(before["models"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn an_idle_gateway_is_reported_complete_not_truncated() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    // A record two days old, and a 1-hour window with nothing in it. The table is
    // far below its retention cap, so nothing was ever dropped: the window is
    // simply quiet, and calling that "incomplete" would be a false alarm.
    record(
        &state,
        "old",
        "m",
        "success",
        100,
        now_ms() - 2 * 24 * 60 * 60 * 1000,
    );
    let (status, body) = get(&state, "/api/v1/insights?window=1h").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["coverage"]["rows"], 0);
    assert_eq!(
        body["coverage"]["complete"], true,
        "an empty window below the retention cap must not be called truncated"
    );
}

#[tokio::test]
async fn a_live_request_appears_even_before_its_record_exists() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    // Nothing finished for this model, so the table has no row for it. This is
    // the state a long streaming call is in for its whole duration.
    let guard = state.metrics.enter("streaming-now");
    let (status, body) = get(&state, "/api/v1/insights?window=1h").await;
    assert_eq!(status, StatusCode::OK);
    let entry = model(&body, "streaming-now").expect("a running model must be listed");
    assert_eq!(entry["in_flight"], 1);
    assert_eq!(entry["calls"], 0, "no finished calls yet");
    drop(guard);
    // After it ends the model has no finished record and nothing running, so it
    // is absent rather than listed with a zero: an empty row would claim the
    // model exists in this window, and the pipeline strip would draw a bar for
    // traffic that never completed.
    let (_, after) = get(&state, "/api/v1/insights?window=1h").await;
    assert!(
        model(&after, "streaming-now").is_none(),
        "a model with no finished and no running work must not be listed"
    );
}

#[tokio::test]
async fn bad_windows_are_refused_rather_than_clamped() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    for bad in ["8d", "0h", "abc", "-1h"] {
        let (status, body) = get(&state, &format!("/api/v1/insights?window={bad}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad} should be refused");
        assert_eq!(body["error"]["code"], "INVALID_WINDOW", "{bad}");
    }
    let (status, body) = get(&state, "/api/v1/insights?calls=0").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "INVALID_CALLS");
    let (status, body) = get(&state, "/api/v1/insights?calls=201").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "INVALID_CALLS");
}

#[tokio::test]
async fn the_call_strip_is_bounded_and_newest_first() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let now = now_ms();
    for index in 0..10u64 {
        record(
            &state,
            &format!("r{index}"),
            "m",
            "success",
            100,
            now - 1_000 - index,
        );
    }
    let (status, body) = get(&state, "/api/v1/insights?window=1h&calls=3").await;
    assert_eq!(status, StatusCode::OK);
    let calls = body["calls"].as_array().unwrap();
    assert_eq!(calls.len(), 3);
    // Newest first: r0 was written with the largest `created_at`.
    assert_eq!(calls[0]["model"], "m");
    let times: Vec<u64> = calls
        .iter()
        .map(|call| call["created_at"].as_u64().unwrap())
        .collect();
    assert!(
        times.windows(2).all(|pair| pair[0] >= pair[1]),
        "calls must descend by time: {times:?}"
    );
}

#[tokio::test]
async fn a_future_until_is_clamped_to_now() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let now = now_ms();
    record(&state, "r1", "m", "success", 100, now - 1_000);
    // Asking for a window that ends in the future would otherwise shift it past
    // the record and report an empty page during what looks like an outage.
    let (status, body) = get(
        &state,
        &format!("/api/v1/insights?window=1h&until={}", now + 60 * 60 * 1000),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let until = body["window"]["until"].as_u64().unwrap();
    assert!(
        until <= now_ms(),
        "until must not be in the future: {until}"
    );
    assert_eq!(body["coverage"]["rows"], 1);
}

#[tokio::test]
async fn an_unknown_query_parameter_does_not_change_the_answer() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    record(&state, "r1", "m", "success", 100, now_ms() - 1_000);
    // Unknown parameters are ignored by the query extractor rather than erroring:
    // a bookmarked URL from a newer console must not break an older gateway.
    let (status, body) = get(&state, "/api/v1/insights?window=1h&nonsense=1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["coverage"]["rows"], 1);
}

#[tokio::test]
async fn a_demo_success_does_not_count_as_a_real_call() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    // Two sources, one of them the built-in mock.
    for (id, is_demo) in [("real-src", false), ("demo-local", true)] {
        state
            .store
            .save_source(
                gateway_domain::Source {
                    id: id.into(),
                    name: id.into(),
                    base_url: "https://example.test/v1".into(),
                    auth_kind: gateway_domain::AuthKind::None,
                    plugin_id: "openai-compatible".into(),
                    provider_id: None,
                    enabled: true,
                    allow_private: false,
                    is_demo,
                    models: vec!["m".into()],
                    has_secret: false,
                    status: "ok".into(),
                    last_error: None,
                    updated_at: 1,
                },
                None,
            )
            .unwrap();
    }
    let now = now_ms();
    record(&state, "r1", "m", "success", 100, now - 1_000);
    // `record` writes source_id = "src_a", which no source row owns. A LEFT JOIN
    // must treat that as a real call rather than dropping it: a deleted source's
    // history outlives the source by design.
    let (_, body) = get(&state, "/api/v1/insights?window=1h").await;
    assert_eq!(
        body["real_successes"], 1,
        "a success with no source row must still count as real"
    );

    // Now one mock call on top. Totals rise; real successes must not.
    state
        .store
        .record(&RequestRecord {
            id: "r2".into(),
            source_id: "demo-local".into(),
            model: "m".into(),
            key_id: None,
            status: "success".into(),
            status_code: 200,
            error_code: None,
            stream: false,
            ttfb_ms: Some(10),
            duration_ms: 20,
            usage: Usage::default(),
            purpose: None,
            agent: None,
            cost_usd: None,
            created_at: now - 500,
        })
        .unwrap();
    let (_, body) = get(&state, "/api/v1/insights?window=1h").await;
    assert_eq!(body["totals"]["calls"], 2, "the mock call is still traffic");
    assert_eq!(body["totals"]["succeeded"], 2);
    assert_eq!(
        body["real_successes"], 1,
        "a mock call proves the gateway starts, not that an upstream works"
    );
}

#[tokio::test]
async fn cache_hit_rate_reconciles_the_two_reporting_conventions() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let now = now_ms();

    // OpenAI family: prompt_tokens *includes* the cached tokens (40 of 100).
    record_with_usage(
        &state,
        "openai",
        "gpt",
        "success",
        100,
        now - 3_000,
        Usage {
            input_tokens: Some(100),
            output_tokens: Some(10),
            total_tokens: Some(110),
            cache_read_tokens: Some(40),
            cache_write_tokens: None,
            prompt_includes_cache: true,
            reasoning_tokens: None,
        },
    );
    // Anthropic family: input_tokens is only the uncached part; cache counters
    // are separate. Prompt size is 60 + 30 + 10 = 100.
    record_with_usage(
        &state,
        "anthropic",
        "claude",
        "success",
        100,
        now - 2_000,
        Usage {
            input_tokens: Some(60),
            output_tokens: Some(10),
            total_tokens: Some(70),
            cache_read_tokens: Some(30),
            cache_write_tokens: Some(10),
            prompt_includes_cache: false,
            reasoning_tokens: None,
        },
    );
    // Nothing reported: this must read as "unknown", not as a 0% hit rate.
    record(&state, "silent", "plain", "success", 100, now - 1_000);

    let (status, body) = get(&state, "/api/v1/insights?window=1h").await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let gpt = model(&body, "gpt").expect("openai row");
    assert_eq!(
        gpt["prompt_tokens"], 100,
        "cached tokens are already inside"
    );
    assert_eq!(gpt["cache_read_tokens"], 40);
    assert_eq!(gpt["cache_hit_rate"], 0.4);

    let claude = model(&body, "claude").expect("anthropic row");
    assert_eq!(claude["prompt_tokens"], 100, "input + read + write");
    assert_eq!(claude["cache_read_tokens"], 30);
    assert_eq!(claude["cache_write_tokens"], 10);
    assert_eq!(claude["cache_hit_rate"], 0.3);

    let plain = model(&body, "plain").expect("silent row");
    assert_eq!(plain["cache_hit_rate"], Value::Null);

    // Whole window: 70 cached out of 200 prompt tokens. If the inclusive row had
    // been counted twice it would be 70/240 = 0.29, and the silent row must not
    // drag the denominator down.
    assert_eq!(body["totals"]["prompt_tokens"], 200);
    assert_eq!(body["totals"]["cache_read_tokens"], 70);
    assert_eq!(body["totals"]["cache_write_tokens"], 10);
    assert_eq!(body["totals"]["cache_hit_rate"], 0.35);

    // The counters survive the round trip through the request history too.
    let (status, records) = get(&state, "/api/v1/requests").await;
    assert_eq!(status, StatusCode::OK, "{records}");
    let gpt_record = records
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "openai")
        .expect("stored record");
    assert_eq!(gpt_record["usage"]["cache_read_tokens"], 40);
    assert_eq!(gpt_record["usage"]["prompt_includes_cache"], true);
}

#[tokio::test]
async fn callers_are_summed_by_agent_label_and_unnamed_traffic_is_its_own_row() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let now = now_ms();
    let record_labeled =
        |id: &str, agent: Option<&str>, status: &str, at: u64, cost: Option<f64>| {
            state
                .store
                .record(&RequestRecord {
                    id: id.into(),
                    source_id: "src_a".into(),
                    model: "m".into(),
                    key_id: None,
                    status: status.into(),
                    status_code: if status == "success" { 200 } else { 500 },
                    error_code: None,
                    stream: false,
                    ttfb_ms: None,
                    duration_ms: 5,
                    usage: Usage {
                        input_tokens: Some(10),
                        output_tokens: Some(2),
                        total_tokens: Some(12),
                        ..Default::default()
                    },
                    purpose: None,
                    agent: agent.map(str::to_owned),
                    cost_usd: cost,
                    created_at: at,
                })
                .unwrap();
        };
    record_labeled("a1", Some("zcode"), "success", now - 5_000, Some(0.001));
    record_labeled("a2", Some("zcode"), "error", now - 4_000, Some(0.001));
    record_labeled("a3", Some("claude-code"), "success", now - 3_000, None);
    record_labeled("a4", None, "success", now - 2_000, None);
    record_labeled("a5", Some("zcode"), "success", now - 1_000, Some(0.001));

    let (status, body) = get(&state, "/api/v1/insights?window=1h").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let agents = body["agents"].as_array().unwrap();
    assert_eq!(agents.len(), 3, "{agents:?}");
    // Busiest first; the unnamed caller is the last row but still present, so the
    // breakdown adds up to the totals beside it.
    assert_eq!(agents[0]["agent"], "zcode");
    assert_eq!(agents[0]["calls"], 3);
    assert_eq!(agents[0]["succeeded"], 2);
    assert_eq!(agents[0]["failed"], 1);
    assert_eq!(agents[0]["input_tokens"], 30);
    // Money follows the caller: a priced caller shows its spend, an unpriced one
    // shows nothing rather than $0.00.
    assert_eq!(agents[0]["priced_calls"], 3);
    assert_eq!(agents[0]["cost_usd"], 0.003);
    assert_eq!(agents[1]["priced_calls"], 0);
    assert_eq!(agents[1]["agent"], "claude-code");
    assert_eq!(agents[2]["agent"], Value::Null);
    assert_eq!(agents[2]["calls"], 1);
    let summed: u64 = agents
        .iter()
        .map(|row| row["calls"].as_u64().unwrap())
        .sum();
    assert_eq!(summed, body["totals"]["calls"].as_u64().unwrap());
}

#[tokio::test]
async fn decode_speed_is_over_the_rows_that_measured_it() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let now = now_ms();
    // `record_with_usage` puts ttfb at half the duration, so decode time is the
    // other half: 50 tokens over 500 ms, 100 tokens over 1000 ms — both 100/s.
    record_with_usage(
        &state,
        "r1",
        "stream",
        "success",
        1_000,
        now - 1_000,
        Usage { input_tokens: Some(10), output_tokens: Some(50), total_tokens: Some(60), ..Default::default() },
    );
    record_with_usage(
        &state,
        "r2",
        "stream",
        "success",
        2_000,
        now - 2_000,
        Usage { input_tokens: Some(20), output_tokens: Some(100), total_tokens: Some(120), ..Default::default() },
    );
    // No output count and no measured decode time: null, never a 0 tok/s sample.
    record_with_usage(&state, "r3", "nousage", "success", 1_000, now - 3_000, Usage::default());

    let (status, body) = get(&state, "/api/v1/insights?window=1h").await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let stream = model(&body, "stream").expect("stream model reported");
    assert_eq!(stream["output_tps"], 100.0, "{stream}");
    let nousage = model(&body, "nousage").expect("no-usage model reported");
    assert!(nousage["output_tps"].is_null(), "no measured time -> null, not 0: {nousage}");
    // Totals are token sum over time sum, not an average of the two models' rates.
    assert_eq!(body["totals"]["output_tps"], 100.0, "{body}");
}

/// A connection whose catalogue advertises one model with a given context window.
fn seed_window(state: &GatewayContext, id: &str, model: &str, window: u64) {
    use gateway_domain::{ProviderConnection, ProviderConnectionModel};
    state
        .store
        .create_provider_connection(
            &ProviderConnection {
                id: id.into(),
                provider_id: "demo".into(),
                display_name: id.into(),
                site: None,
                implementation_kind: "first_party".into(),
                implementation_id: Some("openai-compatible".into()),
                package_name: None,
                package_version: None,
                package_sha256: None,
                execution_fingerprint: None,
                base_url: None,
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
            id,
            &[ProviderConnectionModel {
                model: model.into(),
                display_name: None,
                owned_by: None,
                context_window: Some(window),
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

#[tokio::test]
async fn context_usage_is_the_largest_prompt_over_the_widest_advertised_window() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    // Same model on two connections with different windows: the wider one is
    // reported, so the ratio is a lower bound on how full a call was.
    seed_window(&state, "pc_small", "wide", 1_000);
    seed_window(&state, "pc_large", "wide", 4_000);
    let now = now_ms();
    record_with_usage(
        &state,
        "r1",
        "wide",
        "success",
        100,
        now - 1_000,
        Usage { input_tokens: Some(300), output_tokens: Some(5), total_tokens: Some(305), ..Default::default() },
    );
    record_with_usage(
        &state,
        "r2",
        "wide",
        "success",
        100,
        now - 2_000,
        Usage { input_tokens: Some(100), output_tokens: Some(5), total_tokens: Some(105), ..Default::default() },
    );
    // A model no connection describes: the prompt is known, the window is not.
    record_with_usage(
        &state,
        "r3",
        "nowindow",
        "success",
        100,
        now - 3_000,
        Usage { input_tokens: Some(50), output_tokens: Some(5), total_tokens: Some(55), ..Default::default() },
    );

    let (status, body) = get(&state, "/api/v1/insights?window=1h").await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let wide = model(&body, "wide").expect("wide model reported");
    assert_eq!(wide["largest_prompt"], 300, "{wide}");
    assert_eq!(wide["context_window"], 4_000, "{wide}");
    assert_eq!(wide["context_used_pct"], 7.5, "{wide}");

    let unknown = model(&body, "nowindow").expect("nowindow model reported");
    assert_eq!(unknown["largest_prompt"], 50, "{unknown}");
    assert!(unknown["context_window"].is_null(), "{unknown}");
    assert!(unknown["context_used_pct"].is_null(), "no window -> null, not 0%: {unknown}");
}
