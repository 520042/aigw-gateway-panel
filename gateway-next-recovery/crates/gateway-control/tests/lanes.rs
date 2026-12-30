//! Admission: one bounded lane in front of the upstream, observed from the wire.
//!
//! The lane is keyed by `(connection, model)` and its rules come from the
//! registry the context was built with — never from the process environment, so
//! these tests can run in parallel with everything else.
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    response::IntoResponse,
    routing::post,
    Json, Router,
};
use gateway_control::{
    lanes::{LaneRegistry, LaneSettings},
    router, GatewayContext,
};
use gateway_credentials::Vault;
use gateway_domain::{ProviderConnection, ProviderConnectionModel};
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::Store;
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::Duration;
use tokio::net::TcpListener;
use tower::ServiceExt;

fn settings(limit: usize, queue: usize, wait_ms: u64) -> LaneSettings {
    LaneSettings {
        max_in_flight: limit,
        queue_limit: queue,
        queue_wait: Duration::from_millis(wait_ms),
    }
}

fn context(dir: &std::path::Path, lanes: LaneSettings) -> GatewayContext {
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
        lanes: Arc::new(LaneRegistry::new(lanes)),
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

fn seed(state: &GatewayContext, base_url: &str) -> String {
    let connection_id = "pc_lane".to_owned();
    state
        .store
        .create_provider_connection(
            &ProviderConnection {
                id: connection_id.clone(),
                provider_id: "lane-vendor".into(),
                display_name: "lane".into(),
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
                fetched_at: Some(1),
                first_seen_at: 1,
                last_seen_at: 1,
            }],
        )
        .unwrap();
    connection_id
}

/// An upstream that reports how many calls were inside it at once.
struct Slow {
    base_url: String,
    peak: Arc<AtomicUsize>,
    calls: Arc<AtomicUsize>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Slow {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Slow {
    async fn start(delay: Duration) -> Self {
        let inside = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let handler_inside = inside.clone();
        let handler_peak = peak.clone();
        let handler_calls = calls.clone();
        let app = Router::new().route(
            "/v1/chat/completions",
            post(move || {
                let inside = handler_inside.clone();
                let peak = handler_peak.clone();
                let calls = handler_calls.clone();
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    let now = inside.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(now, Ordering::SeqCst);
                    tokio::time::sleep(delay).await;
                    inside.fetch_sub(1, Ordering::SeqCst);
                    Json(json!({
                        "id": "cmpl-lane", "object": "chat.completion", "created": 0,
                        "choices": [{"index": 0,
                            "message": {"role": "assistant", "content": "ok"},
                            "finish_reason": "stop"}],
                        "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
                    }))
                    .into_response()
                }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        Self {
            base_url,
            peak,
            calls,
            task,
        }
    }

    fn peak(&self) -> usize {
        self.peak.load(Ordering::SeqCst)
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

async fn ask(state: &GatewayContext) -> (StatusCode, Option<u64>, Value) {
    let key = state.store.create_key("lane-test").unwrap().1;
    let request = Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {key}"))
        .body(Body::from(
            json!({"model": "m", "messages": [{"role": "user", "content": "hi"}]}).to_string(),
        ))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let retry_after = response
        .headers()
        .get("retry-after")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (
        status,
        retry_after,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// With no bound configured, eight concurrent calls must all be upstream at the
/// same time: this is the "the default changes nothing" evidence.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn an_unbounded_lane_admits_eight_calls_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path(), settings(0, 32, 10_000));
    let upstream = Slow::start(Duration::from_millis(200)).await;
    seed(&state, &upstream.base_url);

    let mut tasks = Vec::new();
    for _ in 0..8 {
        let state = state.clone();
        tasks.push(tokio::spawn(async move { ask(&state).await }));
    }
    for task in tasks {
        let (status, _, body) = task.await.unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    assert_eq!(upstream.calls(), 8);
    assert_eq!(
        upstream.peak(),
        8,
        "an unbounded lane must not serialise the calls"
    );
    assert_eq!(state.lanes.total_in_flight(), 0, "every slot came back");
    assert_eq!(state.lanes.rejected(), 0);
}

/// With a bound of one, the second call waits; the upstream never sees two.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_bounded_lane_keeps_the_upstream_at_one_call() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path(), settings(1, 4, 5_000));
    let upstream = Slow::start(Duration::from_millis(150)).await;
    seed(&state, &upstream.base_url);

    let first = {
        let state = state.clone();
        tokio::spawn(async move { ask(&state).await })
    };
    tokio::time::sleep(Duration::from_millis(40)).await;
    let second = {
        let state = state.clone();
        tokio::spawn(async move { ask(&state).await })
    };
    let (first_status, _, first_body) = first.await.unwrap();
    let (second_status, _, second_body) = second.await.unwrap();
    assert_eq!(first_status, StatusCode::OK, "{first_body}");
    assert_eq!(second_status, StatusCode::OK, "{second_body}");
    assert_eq!(
        upstream.peak(),
        1,
        "a bound of one means the mock never sees two calls"
    );
    assert_eq!(upstream.calls(), 2);
    assert_eq!(state.lanes.total_in_flight(), 0);
}

/// A full queue refuses at once, with the code and the retry hint a client can
/// act on, and leaves nothing behind.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_full_queue_is_refused_with_a_retry_after() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path(), settings(1, 0, 10_000));
    let upstream = Slow::start(Duration::from_millis(400)).await;
    seed(&state, &upstream.base_url);

    let first = {
        let state = state.clone();
        tokio::spawn(async move { ask(&state).await })
    };
    tokio::time::sleep(Duration::from_millis(60)).await;

    let (status, retry_after, body) = ask(&state).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    assert_eq!(body["error"]["code"], "UPSTREAM_CONCURRENCY_EXHAUSTED");
    assert_eq!(retry_after, Some(1), "a 429 must say when to come back");
    assert_eq!(state.lanes.rejected(), 1);
    assert_eq!(state.lanes.queued("pc_lane", "m"), 0, "a refusal is not a waiter");

    let (first_status, _, first_body) = first.await.unwrap();
    assert_eq!(first_status, StatusCode::OK, "{first_body}");
    assert_eq!(upstream.calls(), 1, "the refused call never left");
    assert_eq!(state.lanes.total_in_flight(), 0, "the gauge came back to zero");
}

/// Waiting longer than allowed is also a 429, with its own code.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_wait_that_expires_reports_the_queue_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path(), settings(1, 4, 60));
    let upstream = Slow::start(Duration::from_millis(500)).await;
    seed(&state, &upstream.base_url);

    let first = {
        let state = state.clone();
        tokio::spawn(async move { ask(&state).await })
    };
    tokio::time::sleep(Duration::from_millis(40)).await;

    let (status, retry_after, body) = ask(&state).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    assert_eq!(body["error"]["code"], "UPSTREAM_QUEUE_TIMEOUT");
    assert_eq!(retry_after, Some(1));
    assert_eq!(state.lanes.rejected(), 1);

    let (first_status, _, _) = first.await.unwrap();
    assert_eq!(first_status, StatusCode::OK);
    assert_eq!(state.lanes.total_in_flight(), 0);
}

/// The failing upstream, so the first call ends in an error rather than a reply.
struct Failing {
    base_url: String,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Failing {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Failing {
    async fn start() -> Self {
        let app = Router::new().route(
            "/v1/chat/completions",
            post(|| async {
                (
                    axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({"error": {"message": "boom", "type": "server_error"}})),
                )
                    .into_response()
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        Self { base_url, task }
    }
}

/// A slot is released by a *failure* too: the next call gets in.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_call_gives_its_slot_back() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path(), settings(1, 0, 1_000));
    let failing = Failing::start().await;
    seed(&state, &failing.base_url);

    let (status, _, body) = ask(&state).await;
    assert!(
        status.is_server_error() || status == StatusCode::BAD_GATEWAY,
        "unexpected {status}: {body}"
    );
    assert_eq!(
        state.lanes.total_in_flight(),
        0,
        "an error path must still release the slot"
    );

    // With the slot back, the very next call is admitted rather than refused.
    let (second, _, second_body) = ask(&state).await;
    assert_ne!(
        second_body["error"]["code"], "UPSTREAM_CONCURRENCY_EXHAUSTED",
        "{second_body}"
    );
    assert!(
        second.is_server_error() || second == StatusCode::BAD_GATEWAY,
        "the second call reached the upstream too: {second}"
    );
}
