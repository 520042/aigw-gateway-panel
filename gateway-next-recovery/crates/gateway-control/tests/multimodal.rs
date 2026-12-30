//! Multimodal content through both entry protocols.
//!
//! What matters here is that an image is transported, not interpreted: the
//! upstream receives the caller's own part array (or the equivalent block for a
//! protocol that shapes it differently), and a part this build cannot represent
//! is refused instead of dropped. The gateway never decodes, stores or writes an
//! image — these tests would still pass with a file:// URL, which is precisely
//! why that scheme is rejected.
use axum::{
    body::{to_bytes, Body, Bytes},
    extract::State,
    http::{Request, StatusCode},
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
use std::sync::{Arc, Mutex};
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

/// A member that records every request body it receives.
struct Capture {
    base_url: String,
    bodies: Arc<Mutex<Vec<Value>>>,
    task: JoinHandle<()>,
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Capture {
    async fn start() -> Self {
        let bodies: Arc<Mutex<Vec<Value>>> = Arc::default();
        let app = Router::new()
            .route("/v1/chat/completions", post(answer))
            .with_state(bodies.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        Self {
            base_url,
            bodies,
            task,
        }
    }

    fn bodies(&self) -> Vec<Value> {
        self.bodies.lock().unwrap().clone()
    }
}

async fn answer(State(bodies): State<Arc<Mutex<Vec<Value>>>>, body: Bytes) -> Response {
    bodies
        .lock()
        .unwrap()
        .push(serde_json::from_slice(&body).unwrap_or(Value::Null));
    Json(json!({
        "id": "chatcmpl-mock",
        "object": "chat.completion",
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": "a cat"},
            "finish_reason": "stop"
        }],
        "usage": {"prompt_tokens": 3, "completion_tokens": 2, "total_tokens": 5}
    }))
    .into_response()
}

fn seed(state: &GatewayContext, base_url: &str) {
    let connection_id = "pc_vision";
    state
        .store
        .create_provider_connection(
            &ProviderConnection {
                id: connection_id.into(),
                provider_id: "demo".into(),
                display_name: "vision".into(),
                site: None,
                implementation_kind: "first_party".into(),
                implementation_id: Some("openai-compatible".into()),
                package_name: None,
                package_version: None,
                package_sha256: None,
                execution_fingerprint: None,
                base_url: Some(base_url.into()),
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
            connection_id,
            &[ProviderConnectionModel {
                model: "vision-model".into(),
                display_name: None,
                owned_by: None,
                context_window: None,
                max_output_tokens: None,
                modalities: vec!["text".into(), "image".into()],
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

fn issue_key(state: &GatewayContext) -> String {
    state.store.create_key("multimodal-test").unwrap().1
}

async fn post_json(
    state: &GatewayContext,
    key: &str,
    uri: &str,
    body: Value,
) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("POST")
        .uri(uri)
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

#[tokio::test]
async fn an_openai_part_array_is_passed_to_the_upstream_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let member = Capture::start().await;
    seed(&state, &member.base_url);
    let key = issue_key(&state);
    let content = json!([
        {"type": "text", "text": "what is this?"},
        {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA", "detail": "low"}},
        {"type": "image_url", "image_url": {"url": "https://example.invalid/cat.jpg"}}
    ]);
    let (status, body) = post_json(
        &state,
        &key,
        "/v1/chat/completions",
        json!({"model": "vision-model", "messages": [{"role": "user", "content": content}]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let bodies = member.bodies();
    assert_eq!(bodies.len(), 1);
    // Byte-for-byte the same part array: the gateway does not decode, resize or
    // re-encode an image.
    assert_eq!(bodies[0]["messages"][0]["content"], content);
}

#[tokio::test]
async fn an_anthropic_image_block_arrives_as_a_canonical_part() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let member = Capture::start().await;
    seed(&state, &member.base_url);
    let key = issue_key(&state);
    let (status, body) = post_json(
        &state,
        &key,
        "/v1/messages",
        json!({
            "model": "vision-model",
            "max_tokens": 64,
            "messages": [{
                "role": "user",
                "content": [
                    {"type": "text", "text": "what is this?"},
                    {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AAAA"}}
                ]
            }]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let bodies = member.bodies();
    assert_eq!(bodies.len(), 1);
    assert_eq!(
        bodies[0]["messages"][0]["content"],
        json!([
            {"type": "text", "text": "what is this?"},
            {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}}
        ])
    );
    // The client asked for one message and the upstream answered JSON, so the
    // answer comes back in the Anthropic shape.
    assert_eq!(body["content"][0]["text"], "a cat");
}

#[tokio::test]
async fn a_part_kind_this_build_cannot_represent_is_refused_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let member = Capture::start().await;
    seed(&state, &member.base_url);
    let key = issue_key(&state);
    let (status, body) = post_json(
        &state,
        &key,
        "/v1/chat/completions",
        json!({"model": "vision-model", "messages": [{"role": "user", "content": [
            {"type": "text", "text": "listen"},
            {"type": "input_audio", "input_audio": {"data": "AAAA", "format": "wav"}}
        ]}]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    // The code says what is unsupported. Folding it into INVALID_CHAT_REQUEST
    // would leave the caller rewriting a request that was well-formed except for
    // one part the gateway does not model.
    assert_eq!(body["error"]["code"], "UNSUPPORTED_CONTENT_PART");
    assert!(member.bodies().is_empty(), "nothing may reach the upstream");
}

#[tokio::test]
async fn a_local_path_is_not_an_acceptable_image_reference() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let member = Capture::start().await;
    seed(&state, &member.base_url);
    let key = issue_key(&state);
    let (status, body) = post_json(
        &state,
        &key,
        "/v1/chat/completions",
        json!({"model": "vision-model", "messages": [{"role": "user", "content": [
            {"type": "image_url", "image_url": {"url": "file:///etc/passwd"}}
        ]}]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "INVALID_CHAT_REQUEST");
    assert!(member.bodies().is_empty(), "nothing may reach the upstream");
}
