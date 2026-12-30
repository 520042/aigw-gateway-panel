//! The OpenAI Responses entry (`POST /v1/responses`).
//!
//! Scope pinned here: text and function tools, streamed and non-streamed, and an
//! honest refusal for everything the gateway cannot represent (stored responses,
//! non-function tools). The upstream is a real local HTTP server, so these tests
//! observe what actually went on the wire, not what a mock of our own code
//! believes.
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
use std::sync::{Arc, Mutex};
use tokio::{net::TcpListener, task::JoinHandle};
use tower::ServiceExt;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Json,
    Stream,
    TruncatedStream,
    ToolCall,
}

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

struct Mock {
    base_url: String,
    bodies: Arc<Mutex<Vec<Value>>>,
    task: JoinHandle<()>,
}

impl Drop for Mock {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Mock {
    async fn start(mode: Mode) -> Self {
        let bodies: Arc<Mutex<Vec<Value>>> = Arc::default();
        let app = Router::new()
            .route("/v1/chat/completions", post(answer))
            .with_state((bodies.clone(), mode));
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

async fn answer(
    State((bodies, mode)): State<(Arc<Mutex<Vec<Value>>>, Mode)>,
    body: Bytes,
) -> Response {
    bodies
        .lock()
        .unwrap()
        .push(serde_json::from_slice(&body).unwrap_or(Value::Null));
    match mode {
        Mode::Json => Json(json!({
            "id": "chatcmpl-mock",
            "object": "chat.completion",
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": "hello world"},
                "finish_reason": "stop"
            }],
            "usage": {"prompt_tokens": 3, "completion_tokens": 2, "total_tokens": 5}
        }))
        .into_response(),
        Mode::Stream => Response::builder()
            .header(header::CONTENT_TYPE, "text/event-stream")
            .body(Body::from(
                "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hello\"},\"finish_reason\":null}]}\n\n\
                 data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\" world\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":3,\"completion_tokens\":2,\"total_tokens\":5}}\n\n\
                 data: [DONE]\n\n",
            ))
            .unwrap(),
        Mode::TruncatedStream => Response::builder()
            .header(header::CONTENT_TYPE, "text/event-stream")
            .body(Body::from(
                "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial\"}}]}\n\n",
            ))
            .unwrap(),
        Mode::ToolCall => Json(json!({
            "id": "chatcmpl-mock",
            "object": "chat.completion",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "id": "call_1",
                        "type": "function",
                        "function": {"name": "lookup", "arguments": "{\"city\":\"Paris\"}"}
                    }]
                },
                "finish_reason": "tool_calls"
            }],
            "usage": {"prompt_tokens": 4, "completion_tokens": 5, "total_tokens": 9}
        }))
        .into_response(),
    }
}

fn seed(state: &GatewayContext, base_url: &str) {
    state
        .store
        .create_provider_connection(
            &ProviderConnection {
                id: "pc_resp".into(),
                provider_id: "demo".into(),
                display_name: "responses".into(),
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
            "pc_resp",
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

async fn call(state: &GatewayContext, body: Value) -> (StatusCode, Value) {
    let key = state.store.create_key("responses-test").unwrap().1;
    let request = Request::builder()
        .method("POST")
        .uri("/v1/responses")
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

async fn call_stream(state: &GatewayContext, body: Value) -> String {
    let key = state.store.create_key("responses-test").unwrap().1;
    let request = Request::builder()
        .method("POST")
        .uri("/v1/responses")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {key}"))
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let request_id = response.headers()["x-gateway-request-id"]
        .to_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        response.headers().get(header::CONTENT_TYPE).unwrap(),
        "text/event-stream"
    );
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    let history = state.store.requests().unwrap();
    assert!(history.iter().any(|record| record.id == request_id));
    String::from_utf8_lossy(&bytes).into_owned()
}

#[tokio::test]
async fn a_text_answer_comes_back_as_a_responses_object() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let member = Mock::start(Mode::Json).await;
    seed(&state, &member.base_url);

    let (status, body) = call(
        &state,
        json!({"model": "m", "instructions": "be brief", "input": "say hello"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["object"], "response");
    assert_eq!(body["status"], "completed");
    assert_eq!(body["model"], "m");
    assert!(body["id"].as_str().unwrap().starts_with("resp_"));
    assert_eq!(body["output"][0]["type"], "message");
    assert_eq!(body["output"][0]["role"], "assistant");
    assert_eq!(body["output"][0]["content"][0]["type"], "output_text");
    assert_eq!(body["output"][0]["content"][0]["text"], "hello world");
    // The convenience field the SDKs read.
    assert_eq!(body["output_text"], "hello world");
    assert_eq!(body["usage"]["input_tokens"], 3);
    assert_eq!(body["usage"]["total_tokens"], 5);

    // On the wire it was an ordinary chat request: instructions became a system
    // turn, so the upstream sees the same prompt the other two entries send.
    let bodies = member.bodies();
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0]["model"], "m");
    assert_eq!(bodies[0]["messages"][0]["role"], "system");
    assert_eq!(bodies[0]["messages"][0]["content"], "be brief");
    assert_eq!(bodies[0]["messages"][1]["role"], "user");
    assert_eq!(bodies[0]["messages"][1]["content"], "say hello");
}

#[tokio::test]
async fn flat_function_tools_are_translated_to_the_chat_shape() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let member = Mock::start(Mode::Json).await;
    seed(&state, &member.base_url);
    let (status, body) = call(
        &state,
        json!({
            "model": "m",
            "input": [
                {"role": "user", "content": [{"type": "input_text", "text": "look it up"}]}
            ],
            "tools": [{"type": "function", "name": "lookup", "description": "finds", "parameters": {"type": "object"}}],
            "tool_choice": "auto"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let bodies = member.bodies();
    assert_eq!(
        bodies[0]["tools"],
        json!([{"type": "function", "function": {"name": "lookup", "description": "finds", "parameters": {"type": "object"}}}])
    );
    assert_eq!(bodies[0]["tool_choice"], "auto");
    assert_eq!(
        bodies[0]["messages"][0]["content"],
        json!([{"type": "text", "text": "look it up"}])
    );
}

#[tokio::test]
async fn a_tool_call_becomes_a_function_call_output_item() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let member = Mock::start(Mode::ToolCall).await;
    seed(&state, &member.base_url);
    let (status, body) = call(&state, json!({"model": "m", "input": "weather?"})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let call = &body["output"][0];
    assert_eq!(call["type"], "function_call");
    assert_eq!(call["call_id"], "call_1");
    assert_eq!(call["name"], "lookup");
    assert_eq!(call["arguments"], "{\"city\":\"Paris\"}");
    assert_eq!(body["output_text"], "");
}

#[tokio::test]
async fn replaying_a_function_call_in_the_input_is_transported() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let member = Mock::start(Mode::Json).await;
    seed(&state, &member.base_url);
    let (status, body) = call(
        &state,
        json!({
            "model": "m",
            "input": [
                {"role": "user", "content": "weather?"},
                {"type": "function_call", "call_id": "call_1", "name": "lookup", "arguments": "{\"city\":\"Paris\"}"},
                {"type": "function_call_output", "call_id": "call_1", "output": "18C"}
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let sent = &member.bodies()[0]["messages"];
    assert_eq!(sent[1]["role"], "assistant");
    assert_eq!(sent[1]["tool_calls"][0]["id"], "call_1");
    assert_eq!(sent[1]["tool_calls"][0]["function"]["name"], "lookup");
    assert_eq!(sent[2]["role"], "tool");
    assert_eq!(sent[2]["tool_call_id"], "call_1");
    assert_eq!(sent[2]["content"], "18C");
}

#[tokio::test]
async fn a_stream_emits_the_documented_events_and_no_done_sentinel() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let member = Mock::start(Mode::Stream).await;
    seed(&state, &member.base_url);
    let text = call_stream(&state, json!({"model": "m", "input": "hi", "stream": true})).await;
    let events: Vec<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix("event: "))
        .collect();
    assert_eq!(
        events,
        vec![
            "response.created",
            "response.output_item.added",
            "response.content_part.added",
            "response.output_text.delta",
            "response.output_text.delta",
            "response.output_text.done",
            "response.content_part.done",
            "response.output_item.done",
            "response.completed",
        ],
        "{text}"
    );
    assert!(
        !text.contains("[DONE]"),
        "the Responses protocol has no done sentinel: {text}"
    );
    // Deltas carry only what the model produced; the completed object carries the
    // whole answer and the usage.
    let last = text
        .lines()
        .rev()
        .find(|line| line.starts_with("data: "))
        .unwrap();
    let completed: Value = serde_json::from_str(last.trim_start_matches("data: ")).unwrap();
    assert_eq!(completed["type"], "response.completed");
    assert_eq!(completed["response"]["output_text"], "hello world");
    assert_eq!(completed["response"]["usage"]["total_tokens"], 5);
}

#[tokio::test]
async fn a_partial_stream_reports_failure_instead_of_completion() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let member = Mock::start(Mode::TruncatedStream).await;
    seed(&state, &member.base_url);

    let text = call_stream(&state, json!({"model": "m", "input": "hi", "stream": true})).await;
    assert!(text.contains("event: response.output_text.delta"), "{text}");
    assert!(text.contains("partial"), "{text}");
    assert!(text.contains("event: response.failed"), "{text}");
    assert!(text.contains("STREAM_TRUNCATED"), "{text}");
    assert!(!text.contains("event: response.completed"), "{text}");
    let records = state.store.requests().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].status, "error");
    assert_eq!(records[0].error_code.as_deref(), Some("STREAM_TRUNCATED"));
    assert_eq!(member.bodies().len(), 1);
}

#[tokio::test]
async fn response_state_the_gateway_does_not_keep_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let member = Mock::start(Mode::Json).await;
    seed(&state, &member.base_url);
    for body in [
        json!({"model": "m", "input": "hi", "previous_response_id": "resp_123"}),
        json!({"model": "m", "input": "hi", "store": true}),
    ] {
        let (status, error) = call(&state, body.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body} -> {error}");
        assert_eq!(error["error"]["code"], "UNSUPPORTED_PROTOCOL_FIELD");
    }
    assert!(
        member.bodies().is_empty(),
        "a refused request must not reach the upstream"
    );
}

#[tokio::test]
async fn a_tool_kind_with_no_canonical_form_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let member = Mock::start(Mode::Json).await;
    seed(&state, &member.base_url);
    let (status, error) = call(
        &state,
        json!({"model": "m", "input": "search", "tools": [{"type": "web_search"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["error"]["code"], "UNSUPPORTED_PROTOCOL_FIELD");
    assert!(member.bodies().is_empty());
}

#[tokio::test]
async fn an_unknown_request_field_is_refused_rather_than_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let member = Mock::start(Mode::Json).await;
    seed(&state, &member.base_url);
    let (status, error) = call(
        &state,
        json!({"model": "m", "input": "hi", "reasoning": {"effort": "high"}}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["error"]["code"], "UNSUPPORTED_PROTOCOL_FIELD");
    assert!(member.bodies().is_empty());
}
