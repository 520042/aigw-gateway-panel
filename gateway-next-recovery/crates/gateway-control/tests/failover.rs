//! Failover: an attempt that fails before a byte reached the client moves on.
//!
//! The properties pinned here are the ones an operator relies on:
//!
//!   * a member that answers 503 or 401 is passed over and the next configured
//!     member serves the call, with one request record and one attempt sequence;
//!   * a failure that is about the *request* — a refused body — does not fan out
//!     to every member and does not hide the real error;
//!   * once bytes have reached the client, nothing is replayed. The last test
//!     sends a stream that dies mid-answer and proves the second member was never
//!     called (constraint 9: an output that has started is never replayed).
use axum::{
    body::{to_bytes, Body, Bytes},
    extract::State,
    http::{header, Request, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use gateway_control::{router, GatewayContext};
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

/// How a mock member answers.
#[derive(Clone)]
enum Behaviour {
    /// A complete non-streaming answer.
    Answer,
    /// A JSON refusal with this status.
    Refuse(u16),
    /// One SSE delta, then end-of-body without `[DONE]`.
    TruncatedStream,
    /// A refusal with this status and this exact body, for body-shaped
    /// classifications (a model-level 401 against a credential-level one).
    RefuseBody(u16, &'static str),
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

async fn handle(
    State((hits, behaviour)): State<(Arc<AtomicUsize>, Behaviour)>,
    _body: Bytes,
) -> Response {
    hits.fetch_add(1, Ordering::SeqCst);
    match behaviour {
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
        Behaviour::Refuse(status) => (
            StatusCode::from_u16(status).unwrap(),
            Json(json!({"error": {"message": "refused by the mock", "type": "mock"}})),
        )
            .into_response(),
        Behaviour::RefuseBody(status, body) => (
            StatusCode::from_u16(status).unwrap(),
            [(header::CONTENT_TYPE, "application/json")],
            body,
        )
            .into_response(),
        Behaviour::TruncatedStream => Response::builder()
            .header(header::CONTENT_TYPE, "text/event-stream")
            .body(Body::from(
                "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial\"}}]}\n\n",
            ))
            .unwrap(),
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

async fn send(state: &GatewayContext, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
    send_as(state, None, method, uri, body).await
}

/// The chat entries are the public surface: they need a client key, unlike the
/// console's `/api/` routes which are authorised by the admin token (absent in a
/// test). Sending a key everywhere is harmless and keeps one helper.
async fn send_as(
    state: &GatewayContext,
    key: Option<&str>,
    method: &str,
    uri: &str,
    body: Value,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "localhost")
        .header("content-type", "application/json");
    if let Some(key) = key {
        builder = builder.header("authorization", format!("Bearer {key}"));
    }
    let request = builder.body(Body::from(body.to_string())).unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// A client key, because `/v1/...` is the public surface.
fn issue_key(state: &GatewayContext) -> String {
    state.store.create_key("failover-test").unwrap().1
}

/// One chat call whose headers matter (the body is drained so the handler
/// finishes, but the assertions are about headers).
async fn drain(
    state: &GatewayContext,
    key: &str,
    body: Value,
) -> (StatusCode, axum::http::HeaderMap) {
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
    let headers = response.headers().clone();
    // Draining the body lets the handler finish; the assertions are about the
    // head, which is captured before the body is consumed.
    let _ = to_bytes(response.into_body(), 1 << 20).await;
    (status, headers)
}

/// Save a two-member group, in order: the failing member first.
async fn group(state: &GatewayContext, model: &str) {
    let (status, body) = send(
        state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"auto","members":[
            {"source_id":"pc_a","model":model},
            {"source_id":"pc_b","model":model}
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
}

#[tokio::test]
async fn a_model_name_that_starts_with_at_is_not_an_explicit_target() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let upstream = Mock::start(Behaviour::Answer).await;
    // Cloudflare serves ids like `@cf/meta/...`; the `@` is part of the model,
    // not a `model@connection` destination.
    seed(
        &state,
        "cf",
        &upstream.base_url,
        "@cf/meta/llama-3.1-8b-instruct",
    );
    let key = issue_key(&state);
    let (status, body) = send_as(
        &state,
        Some(&key),
        "POST",
        "/v1/chat/completions",
        json!({"model":"@cf/meta/llama-3.1-8b-instruct","messages":[{"role":"user","content":"hi"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(upstream.hits(), 1, "the model reaches its own connection");
}

#[tokio::test]
async fn an_upstream_outage_moves_to_the_next_member() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let first = Mock::start(Behaviour::Refuse(503)).await;
    let second = Mock::start(Behaviour::Answer).await;
    seed(&state, "a", &first.base_url, "m");
    seed(&state, "b", &second.base_url, "m");
    group(&state, "m").await;

    let key = issue_key(&state);
    let (status, body) = send_as(
        &state,
        Some(&key),
        "POST",
        "/v1/chat/completions",
        json!({"model":"auto","messages":[{"role":"user","content":"hi"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["choices"][0]["message"]["content"],
        "from the second member"
    );
    // Both members were tried, in order, exactly once each.
    assert_eq!(first.hits(), 1, "the failing member is tried once");
    assert_eq!(second.hits(), 1, "the next member serves the call");

    // One request record, naming the member that finally served it.
    let records = state.store.requests().unwrap();
    let record = records
        .iter()
        .find(|record| record.model == "m")
        .expect("one record for the call");
    assert_eq!(record.status, "success");
    assert_eq!(record.source_id, "pc_b");
    // The attempt ledger is one sequence per request: 0 = the 503, 1 = success.
    let attempts = state.store.request_attempts(&record.id).unwrap();
    assert_eq!(attempts.len(), 2, "{attempts:?}");
    assert_eq!(attempts[0].position, 0);
    assert_eq!(attempts[0].source_id, "pc_a");
    assert_eq!(
        attempts[0].error_code.as_deref(),
        Some("upstream_unavailable")
    );
    assert_eq!(attempts[1].position, 1);
    assert_eq!(attempts[1].source_id, "pc_b");
    assert_eq!(attempts[1].status, "success");
    // The passed-over member is in the skip trace, with the reason it gave.
    let skips = state.store.request_skips(&record.id).unwrap();
    assert_eq!(skips.len(), 1, "{skips:?}");
    assert_eq!(skips[0].source_id, "pc_a");
    assert_eq!(skips[0].reason, "upstream_unavailable");
}

#[tokio::test]
async fn a_rejected_credential_moves_to_the_next_member() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    // A 401 on an anonymous lane has nothing to refresh, so the only way to serve
    // the call is the next configured member.
    let first = Mock::start(Behaviour::Refuse(401)).await;
    let second = Mock::start(Behaviour::Answer).await;
    seed(&state, "a", &first.base_url, "m");
    seed(&state, "b", &second.base_url, "m");
    group(&state, "m").await;

    let key = issue_key(&state);
    let (status, body) = send_as(
        &state,
        Some(&key),
        "POST",
        "/v1/chat/completions",
        json!({"model":"auto","messages":[{"role":"user","content":"hi"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(second.hits(), 1);
    let record = state
        .store
        .requests()
        .unwrap()
        .into_iter()
        .find(|record| record.model == "m")
        .unwrap();
    assert_eq!(record.source_id, "pc_b");
    assert_eq!(record.status, "success");
}

/// A 401 that names the model, not the credential, must not tell the client to
/// sign in again: magpie's `X-Magpie-Sign-In: kept`.
#[tokio::test]
async fn a_model_level_401_keeps_the_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let member = Mock::start(Behaviour::RefuseBody(
        401,
        r#"{"error":{"message":"The model is not available to you","type":"model_unserved"}}"#,
    ))
    .await;
    seed(&state, "a", &member.base_url, "m");
    let key = issue_key(&state);
    let (status, headers) = drain(
        &state,
        &key,
        json!({"model":"m","messages":[{"role":"user","content":"hi"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(
        headers
            .get("x-magpie-sign-in")
            .map(|value| value.to_str().unwrap()),
        Some("kept")
    );
}

/// A refused credential does: `X-Magpie-Sign-In: expired`.
#[tokio::test]
async fn a_refused_credential_expires_the_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let member = Mock::start(Behaviour::RefuseBody(
        401,
        r#"{"error":{"message":"Invalid API key provided","type":"authentication_error"}}"#,
    ))
    .await;
    seed(&state, "a", &member.base_url, "m");
    let key = issue_key(&state);
    let (status, headers) = drain(
        &state,
        &key,
        json!({"model":"m","messages":[{"role":"user","content":"hi"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(
        headers
            .get("x-magpie-sign-in")
            .map(|value| value.to_str().unwrap()),
        Some("expired")
    );
}

/// Nothing the gateway cannot classify gets a sign-in verdict.
#[tokio::test]
async fn a_transport_failure_carries_no_sign_in_header() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let member = Mock::start(Behaviour::Refuse(503)).await;
    seed(&state, "a", &member.base_url, "m");
    let key = issue_key(&state);
    let (_, headers) = drain(
        &state,
        &key,
        json!({"model":"m","messages":[{"role":"user","content":"hi"}]}),
    )
    .await;
    assert!(headers.get("x-magpie-sign-in").is_none());
}

#[tokio::test]
async fn a_rejected_request_does_not_fan_out() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    // A 400 describes the request, not the member: every other member would
    // answer the same way, so trying them only multiplies the rejection.
    let first = Mock::start(Behaviour::Refuse(400)).await;
    let second = Mock::start(Behaviour::Answer).await;
    seed(&state, "a", &first.base_url, "m");
    seed(&state, "b", &second.base_url, "m");
    group(&state, "m").await;

    let key = issue_key(&state);
    let (status, body) = send_as(
        &state,
        Some(&key),
        "POST",
        "/v1/chat/completions",
        json!({"model":"auto","messages":[{"role":"user","content":"hi"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(first.hits(), 1);
    assert_eq!(second.hits(), 0, "a refused body is not replayed: {body}");
    let record = state
        .store
        .requests()
        .unwrap()
        .into_iter()
        .find(|record| record.model == "m")
        .unwrap();
    assert_eq!(record.status, "error");
    assert_eq!(record.source_id, "pc_a");
}

#[tokio::test]
async fn a_disabled_member_is_never_used_and_never_takes_the_call_back() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let first = Mock::start(Behaviour::Answer).await;
    let second = Mock::start(Behaviour::Answer).await;
    seed(&state, "a", &first.base_url, "m");
    seed(&state, "b", &second.base_url, "m");
    // Turn member B off before the call, the way an operator disables it: the
    // plan must not offer it, and the retry policy must not resurrect it.
    state
        .store
        .update_provider_connection(
            "pc_b",
            &["chat".into(), "models".into()],
            false,
            None,
            Some(&second.base_url),
            true,
            "disabled",
            2,
        )
        .unwrap();
    // A group naming the disabled member: the plan drops it rather than sending
    // to it (a disabled connection is not a failover candidate either).
    let (status, saved) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"auto","members":[
            {"source_id":"pc_a","model":"m"},
            {"source_id":"pc_b","model":"m"}
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    let key = issue_key(&state);
    let (status, body) = send_as(
        &state,
        Some(&key),
        "POST",
        "/v1/chat/completions",
        json!({"model":"auto","messages":[{"role":"user","content":"hi"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(first.hits(), 1, "the enabled member served the call");
    assert_eq!(second.hits(), 0, "the disabled member was never called");
}

#[tokio::test]
async fn a_stream_that_dies_mid_answer_is_never_retried() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let first = Mock::start(Behaviour::TruncatedStream).await;
    let second = Mock::start(Behaviour::Answer).await;
    seed(&state, "a", &first.base_url, "m");
    seed(&state, "b", &second.base_url, "m");
    group(&state, "m").await;

    // The body is drained before asserting: the gateway reports a truncated
    // stream as an error *inside* the stream, after the client has seen bytes.
    let key = issue_key(&state);
    let request = Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {key}"))
        .body(Body::from(
            json!({"model":"auto","stream":true,"messages":[{"role":"user","content":"hi"}]})
                .to_string(),
        ))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = tokio::time::timeout(
        Duration::from_secs(10),
        to_bytes(response.into_body(), 1 << 20),
    )
    .await
    .expect("the stream ends instead of hanging")
    .unwrap();
    let text = String::from_utf8_lossy(&bytes);
    assert!(
        text.contains("partial"),
        "the first frame reached the client: {text}"
    );
    assert!(
        text.contains("STREAM_TRUNCATED") || text.contains("stream_truncated"),
        "a truncated answer is reported, not passed off as complete: {text}"
    );
    assert_eq!(first.hits(), 1);
    // The invariant: bytes already sent are never replayed against another member.
    assert_eq!(second.hits(), 0, "a started stream is never retried");
}
