//! Optional first-byte watchdog: an upstream that never starts answering is
//! abandoned *before* any byte reaches the client, so the next candidate may
//! serve the call. Off by default — with no timeout configured every case here
//! behaves exactly as it did before the watchdog existed.
//!
//! The two halves that matter are pinned separately:
//!   * the timeout only wraps "request sent → response headers", so a slow
//!     *body* is never cut (the stream case below takes far longer than the
//!     configured timeout and must still complete);
//!   * the abandoned attempt releases its lane permit, which is asserted
//!     through a registry with `max_in_flight = 1`.
use axum::{
    body::{to_bytes, Body, Bytes},
    extract::State,
    http::{header, Request, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use gateway_control::{
    first_byte::FirstByteTimeout,
    lanes::{LaneRegistry, LaneSettings},
    router, GatewayContext,
};
use gateway_credentials::Vault;
use gateway_domain::{ProviderConnection, ProviderConnectionModel};
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::Store;
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{net::TcpListener, task::JoinHandle};
use tower::ServiceExt;

struct Fixture {
    _dir: tempfile::TempDir,
    state: GatewayContext,
    /// The lane registry, kept apart so the permit accounting can be read.
    lanes: Arc<LaneRegistry>,
}

fn context(dir: &std::path::Path, timeout_ms: u64, lanes: Arc<LaneRegistry>) -> GatewayContext {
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
        lanes,
        first_byte: Arc::new(FirstByteTimeout::from_millis(timeout_ms)),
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

/// How a mock member answers.
#[derive(Clone)]
enum Behaviour {
    /// Waits `delay` before sending a complete answer.
    SlowAnswer(Duration),
    /// Sends SSE headers at once, then holds each frame `between` apart.
    SlowBody { frames: usize, between: Duration },
    /// A complete answer with no delay.
    Answer,
}

struct Mock {
    base_url: String,
    hits: Arc<AtomicUsize>,
    task: JoinHandle<()>,
}

impl Drop for Mock {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Mock {
    async fn start(behaviour: Behaviour) -> Self {
        let hits = Arc::new(AtomicUsize::new(0));
        let app = Router::new()
            .route("/v1/chat/completions", post(handle))
            .with_state((hits.clone(), behaviour));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        Self {
            base_url,
            hits,
            task,
        }
    }

    fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }
}

type MockState = (Arc<AtomicUsize>, Behaviour);

async fn handle(State((hits, behaviour)): State<MockState>, _body: Bytes) -> Response {
    hits.fetch_add(1, Ordering::SeqCst);
    match behaviour {
        Behaviour::SlowAnswer(delay) => {
            tokio::time::sleep(delay).await;
            Json(json!({
                "id": "chatcmpl-slow",
                "object": "chat.completion",
                "choices": [{
                    "index": 0,
                    "message": {"role": "assistant", "content": "slow but whole"},
                    "finish_reason": "stop"
                }],
                "usage": {"prompt_tokens": 3, "completion_tokens": 4, "total_tokens": 7}
            }))
            .into_response()
        }
        Behaviour::Answer => Json(json!({
            "id": "chatcmpl-mock",
            "object": "chat.completion",
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": "from the second member"},
                "finish_reason": "stop"
            }],
            "usage": {"prompt_tokens": 3, "completion_tokens": 4, "total_tokens": 7}
        }))
        .into_response(),
        Behaviour::SlowBody { frames, between } => {
            let (tx, rx) =
                tokio::sync::mpsc::channel::<Result<String, std::convert::Infallible>>(8);
            tokio::spawn(async move {
                for index in 0..frames {
                    // The first frame goes out immediately: the watchdog must see
                    // headers inside its window and then leave the body alone.
                    let frame = format!(
                        "data: {{\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"f{index}\"}}}}]}}\n\n"
                    );
                    if tx.send(Ok(frame)).await.is_err() {
                        return;
                    }
                    tokio::time::sleep(between).await;
                }
                let _ = tx
                    .send(Ok(
                        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n"
                            .to_owned(),
                    ))
                    .await;
                let _ = tx.send(Ok("data: [DONE]\n\n".to_owned())).await;
            });
            Response::builder()
                .header(header::CONTENT_TYPE, "text/event-stream")
                .body(Body::from_stream(
                    tokio_stream::wrappers::ReceiverStream::new(rx),
                ))
                .unwrap()
        }
    }
}

fn seed(state: &GatewayContext, id: &str, base_url: &str, model: &str) {
    let now = 1;
    let connection_id = format!("pc_{id}");
    state
        .store
        .create_provider_connection(
            &ProviderConnection {
                id: connection_id.clone(),
                provider_id: "demo".into(),
                display_name: id.into(),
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

async fn group(state: &GatewayContext, name: &str, model: &str, members: &[&str]) {
    let body = json!({
        "name": name,
        "members": members
            .iter()
            .map(|id| json!({"source_id": id, "model": model}))
            .collect::<Vec<_>>(),
    });
    let request = Request::builder()
        .method("PUT")
        .uri("/api/v1/groups")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
}

fn issue_key(state: &GatewayContext) -> String {
    state.store.create_key("first-byte-test").unwrap().1
}

async fn chat(state: &GatewayContext, key: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {key}"))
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

async fn fixture(timeout_ms: u64, lanes: Arc<LaneRegistry>) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path(), timeout_ms, lanes.clone());
    Fixture {
        _dir: dir,
        state,
        lanes,
    }
}

fn bounded_lanes(in_flight: usize) -> Arc<LaneRegistry> {
    Arc::new(LaneRegistry::new(LaneSettings {
        max_in_flight: in_flight,
        queue_limit: 8,
        queue_wait: Duration::from_millis(2_000),
    }))
}

/// A member that never starts answering is abandoned at the watchdog, the call
/// moves to the next configured member, and the abandoned attempt gives its lane
/// permit back.
#[tokio::test]
async fn a_slow_header_moves_to_the_next_member_and_releases_the_permit() {
    let lanes = bounded_lanes(1);
    let fx = fixture(200, lanes.clone()).await;
    let slow = Mock::start(Behaviour::SlowAnswer(Duration::from_millis(800))).await;
    let fast = Mock::start(Behaviour::Answer).await;
    seed(&fx.state, "a", &slow.base_url, "m");
    seed(&fx.state, "b", &fast.base_url, "m");
    group(&fx.state, "auto", "m", &["pc_a", "pc_b"]).await;
    let key = issue_key(&fx.state);

    let (status, body) = chat(
        &fx.state,
        &key,
        json!({"model":"auto","messages":[{"role":"user","content":"hi"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["choices"][0]["message"]["content"],
        "from the second member"
    );
    assert_eq!(slow.hits(), 1, "the slow member was tried once");
    assert_eq!(fast.hits(), 1, "the next member served the call");
    assert_eq!(
        fx.lanes.in_flight("pc_a", "m"),
        0,
        "the abandoned attempt must not keep its lane permit"
    );
    assert_eq!(fx.lanes.in_flight("pc_b", "m"), 0);
    // The timeout happens before a Response exists. The production boundary is
    // cancellation by dropping the relay future; this test can verify the
    // observable contract (the permit is returned and the next candidate runs),
    // but deliberately does not claim that the underlying socket close was
    // synchronously awaited.
    assert_eq!(fx.lanes.queued("pc_a", "m"), 0);
    assert_eq!(fx.lanes.queued("pc_b", "m"), 0);
    assert_eq!(fx.state.metrics.first_byte_timeout.load(Ordering::Relaxed), 1);

    // The attempt ledger names the timeout, and the skip trace carries it too.
    let record = fx
        .state
        .store
        .requests()
        .unwrap()
        .into_iter()
        .find(|record| record.model == "m")
        .expect("one record for the call");
    assert_eq!(record.status, "success");
    assert_eq!(record.source_id, "pc_b");
    let attempts = fx.state.store.request_attempts(&record.id).unwrap();
    assert_eq!(attempts.len(), 2, "{attempts:?}");
    assert_eq!(
        attempts[0].error_code.as_deref(),
        Some("UPSTREAM_FIRST_BYTE_TIMEOUT")
    );
    assert_eq!(attempts[0].status_code, 504);
    assert_eq!(attempts[1].status, "success");
}

/// With no timeout configured the same slow member answers normally: the default
/// must not change what the gateway did before this watchdog existed.
#[tokio::test]
async fn the_default_off_leaves_a_slow_member_alone() {
    let fx = fixture(0, Arc::new(LaneRegistry::default())).await;
    let slow = Mock::start(Behaviour::SlowAnswer(Duration::from_millis(800))).await;
    seed(&fx.state, "a", &slow.base_url, "m");
    let key = issue_key(&fx.state);

    let (status, body) = chat(
        &fx.state,
        &key,
        json!({"model":"m","messages":[{"role":"user","content":"hi"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["choices"][0]["message"]["content"], "slow but whole");
    assert_eq!(slow.hits(), 1);
    assert_eq!(
        fx.state.metrics.first_byte_timeout.load(Ordering::Relaxed),
        0,
        "the watchdog must stay silent when it is off"
    );
}

/// The watchdog covers the wait for headers only. Headers arrive at once and the
/// body then takes far longer than the timeout; cutting it would be the bug this
/// case exists to prevent.
#[tokio::test]
async fn a_slow_body_after_quick_headers_is_never_cut() {
    let timeout_ms = 200;
    let between = Duration::from_millis(250);
    let frames = 4;
    let fx = fixture(timeout_ms, Arc::new(LaneRegistry::default())).await;
    let slow = Mock::start(Behaviour::SlowBody { frames, between }).await;
    seed(&fx.state, "a", &slow.base_url, "m");
    let key = issue_key(&fx.state);

    let request = Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {key}"))
        .body(Body::from(
            json!({"model":"m","stream":true,"messages":[{"role":"user","content":"hi"}]})
                .to_string(),
        ))
        .unwrap();
    let response = router(fx.state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let text = tokio::time::timeout(
        // Comfortably longer than the whole body, and much longer than the
        // watchdog: a body cut at the watchdog would surface as a truncated
        // stream well before this.
        Duration::from_secs(20),
        to_bytes(response.into_body(), 1 << 20),
    )
    .await
    .expect("the stream completes instead of hanging")
    .unwrap();
    let text = String::from_utf8_lossy(&text);
    for index in 0..frames {
        assert!(text.contains(&format!("f{index}")), "frame {index} missing: {text}");
    }
    assert!(
        text.contains("[DONE]"),
        "the body finished instead of being cut at the watchdog: {text}"
    );
    assert!(
        !text.contains("UPSTREAM_FIRST_BYTE_TIMEOUT"),
        "a slow body must not be reported as a missing first byte: {text}"
    );
    assert_eq!(
        fx.state.metrics.first_byte_timeout.load(Ordering::Relaxed),
        0,
        "the watchdog must not fire once headers have arrived"
    );
}
