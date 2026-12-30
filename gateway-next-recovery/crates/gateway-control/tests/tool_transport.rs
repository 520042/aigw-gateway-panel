use axum::{
    body::{to_bytes, Body, Bytes},
    extract::State,
    http::{Request, StatusCode},
    response::Response,
    routing::post,
    Json, Router,
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::{OpenAiRelay, SseDecoder};
use gateway_storage::Store;
use serde_json::{json, Value};
use std::{
    convert::Infallible,
    sync::{Arc, Mutex},
};
use tower::ServiceExt;

#[derive(Clone)]
struct Fixture {
    mime: &'static str,
    wire: String,
    requests: Arc<Mutex<Vec<Value>>>,
}
async fn upstream(State(fixture): State<Fixture>, Json(body): Json<Value>) -> Response {
    fixture.requests.lock().unwrap().push(body);
    // Split UTF-8 and tool argument fragments at arbitrary transport boundaries.
    let chunks: Vec<_> = fixture
        .wire
        .as_bytes()
        .chunks(3)
        .map(|chunk| Ok::<_, Infallible>(Bytes::copy_from_slice(chunk)))
        .collect();
    Response::builder()
        .header("content-type", fixture.mime)
        .body(Body::from_stream(futures_util::stream::iter(chunks)))
        .unwrap()
}
struct Harness {
    _dir: tempfile::TempDir,
    state: GatewayContext,
    fixture: Fixture,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Harness {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Harness {
    async fn new(mime: &'static str, wire: String) -> Self {
        let fixture = Fixture {
            mime,
            wire,
            requests: Default::default(),
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let app = Router::new()
            .route("/chat/completions", post(upstream))
            .with_state(fixture.clone());
        let task = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let dir = tempfile::tempdir().unwrap();
        let state = GatewayContext {
            store: Arc::new(Store::open(&dir.path().join("db.sqlite")).unwrap()),
            data_dir: None,
            vault: Arc::new(Vault::open(&dir.path().join("key")).unwrap()),
            relay: OpenAiRelay::new().unwrap(),
            plugins: Arc::new(PluginCatalog::with_builtins()),
            admin_token: None,
            allowed_hosts: Arc::new(vec!["localhost".into()]),
            // Tests exercise the direct case unless they say otherwise.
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
            // A test context has no catalogue unless the case is about one.
            providers: Arc::new(gateway_plugin_registry::providers::ProviderCatalog::default()),
            allowances: Arc::default(),
            routing_cursors: Arc::default(),
            progress: Arc::default(),
            otlp: None,
        };
        state
            .store
            .create_provider_connection(
                &gateway_domain::ProviderConnection {
                    id: "pc_local".into(),
                    provider_id: "demo".into(),
                    display_name: "local".into(),
                    site: None,
                    implementation_kind: "first_party".into(),
                    implementation_id: Some("openai-compatible".into()),
                    package_name: None,
                    package_version: None,
                    package_sha256: None,
                    execution_fingerprint: None,
                    base_url: Some(base_url),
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
                "pc_local",
                &[gateway_domain::ProviderConnectionModel {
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
        Self {
            _dir: dir,
            state,
            fixture,
            task,
        }
    }
    async fn send(&self, body: Value) -> (StatusCode, String) {
        let response = router(self.state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/chat/completions")
                    .header("host", "localhost")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 8 * 1024 * 1024)
            .await
            .unwrap();
        (status, String::from_utf8(bytes.to_vec()).unwrap())
    }
}
fn request(stream: bool) -> Value {
    json!({"model":"m@pc_local","stream":stream,"max_tokens":21,"temperature":0.5,
        "messages":[{"role":"user","name":"caller","content":"lookup 北京"}],
        "tools":[{"type":"function","function":{"name":"lookup","description":"city","strict":true,"parameters":{"type":"object","properties":{"city":{"type":"string"}},"additionalProperties":false}}}],
        "tool_choice":{"type":"function","function":{"name":"lookup"}}})
}
fn tool_call() -> Value {
    json!({"id":"call_1","type":"function","function":{"name":"lookup","arguments":"{ \"city\": \"北京\" }"},"provider_extension":17})
}

#[tokio::test]
async fn json_tool_only_and_mixed_responses_preserve_raw_bytes_and_do_not_follow_up() {
    for content in [None, Some(Value::Null), Some(json!("checking 北京"))] {
        let mut message = json!({"role":"assistant","tool_calls":[tool_call()]});
        if let Some(content) = content {
            message["content"] = content;
        }
        let value = json!({"choices":[{"message":message,"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":4,"completion_tokens":7,"total_tokens":11},"provider_extension":{"keep":true}});
        let wire = format!("  {} \n", serde_json::to_string_pretty(&value).unwrap());
        let h = Harness::new("application/json", wire.clone()).await;
        let (status, body) = h.send(request(false)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, wire);
        let mut expected = request(false);
        expected["model"] = json!("m");
        assert_eq!(*h.fixture.requests.lock().unwrap(), vec![expected]);
        let records = h.state.store.requests().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].status, "success");
        assert_eq!(records[0].usage.total_tokens, Some(11));
    }
}

#[tokio::test]
async fn malformed_completions_and_json_errors_never_become_tool_success() {
    for value in [
        json!({"choices":[{"message":{"role":"assistant","content":null}}]}),
        json!({"choices":[{"message":{"role":"assistant","tool_calls":[]}}]}),
        json!({"choices":[{"message":{"role":"assistant","tool_calls":[{"id":"c","type":"function","function":{"name":"f","arguments":{}}}]}}]}),
        json!({"choices":[{"delta":{"tool_calls":[{"index":0}]}}]}),
        json!({"error":{"code":"rate_limit_exceeded","message":"secret-provider-message"}}),
    ] {
        let h = Harness::new("application/json", value.to_string()).await;
        let (status, body) = h.send(request(false)).await;
        assert!(status.is_client_error() || status.is_server_error());
        assert!(!body.contains("secret-provider-message"));
        assert_eq!(h.state.store.requests().unwrap()[0].status, "error");
        assert_eq!(h.fixture.requests.lock().unwrap().len(), 1);
    }
}

fn tool_stream() -> Vec<String> {
    vec![
        "{ \"choices\": [{\"delta\":{\"role\":\"assistant\",\"content\":null,\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{\"name\":\"lookup\",\"arguments\":\"\"}}]},\"finish_reason\":null}], \"provider\": 1.00 }".into(),
        json!({"choices":[{"delta":{"content":"checking","tool_calls":[{"index":0,"function":{"arguments":"{\"city\":"}}]}}]}).to_string(),
        json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"北京\"}"}}]}}]}).to_string(),
        json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}).to_string(),
        json!({"choices":[],"usage":{"prompt_tokens":2,"completion_tokens":3,"total_tokens":5}}).to_string(),
    ]
}
fn wire(frames: &[String]) -> String {
    frames
        .iter()
        .map(|frame| format!("data: {frame}\n\n"))
        .collect()
}

#[tokio::test]
async fn tool_deltas_finish_usage_and_only_actual_done_are_forwarded() {
    let mut frames = tool_stream();
    frames.push("[DONE]".into());
    let h = Harness::new("text/event-stream", wire(&frames)).await;
    let (status, body) = h.send(request(true)).await;
    assert_eq!(status, StatusCode::OK);
    let mut decoder = SseDecoder::new();
    assert_eq!(decoder.push(body.as_bytes()).unwrap(), frames);
    assert!(decoder.finish().unwrap().is_empty());
    let records = h.state.store.requests().unwrap();
    assert_eq!(records[0].status, "success");
    assert_eq!(records[0].usage.total_tokens, Some(5));
    assert_eq!(h.fixture.requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn done_or_finish_alone_completes_the_stream() {
    // Both terminal signals are valid on their own: an upstream may omit
    // finish_reason, or may stop the body after a non-empty finish_reason.
    // Both paths must agree or the same upstream is judged complete in one
    // mode and truncated in the other.
    let start = tool_stream()[0].clone();
    for frames in [
        tool_stream(),                // non-empty finish_reason, no sentinel
        vec![start, "[DONE]".into()], // sentinel, no finish_reason
    ] {
        let h = Harness::new("text/event-stream", wire(&frames)).await;
        let (status, body) = h.send(request(true)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(!body.contains("\"error\""), "{}", body);
        assert!(body.contains("[DONE]"), "{}", body);
        assert_eq!(h.state.store.requests().unwrap()[0].status, "success");
        assert_eq!(h.fixture.requests.lock().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn truncation_malformed_and_error_sse_are_errors_without_synthetic_done() {
    let start = tool_stream()[0].clone();
    for frames in [
        vec![start.clone()], // clean body end with neither sentinel nor finish
        vec![start.clone(), "{broken".into()],
        vec![
            start.clone(),
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":{}}}]}}]})
                .to_string(),
        ],
        vec![
            start,
            json!({"error":{"code":"invalid_api_key","message":"secret-provider-message"}})
                .to_string(),
            "[DONE]".into(),
        ],
    ] {
        let h = Harness::new("text/event-stream", wire(&frames)).await;
        let (status, body) = h.send(request(true)).await;
        assert_eq!(status, StatusCode::OK); // SSE headers already sent
        assert!(body.contains("\"error\""));
        assert!(!body.contains("[DONE]"));
        assert!(!body.contains("secret-provider-message"));
        assert_eq!(h.state.store.requests().unwrap()[0].status, "error");
        assert_eq!(h.fixture.requests.lock().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn invalid_request_contracts_fail_before_routing_or_upstream_io() {
    let h = Harness::new("application/json", "{}".into()).await;
    let mut cases = vec![];
    for (field, value) in [
        ("functions", json!([])),
        ("function_call", json!("auto")),
        ("parallel_tool_calls", json!(true)),
        ("response_format", json!({})),
        ("unknown", json!(1)),
    ] {
        let mut body = request(false);
        body[field] = value;
        cases.push(body);
    }
    let mut body = request(false);
    body["tool_choice"]["function"]["name"] = json!("missing");
    cases.push(body);
    let mut body = request(false);
    body["tools"][0]["function"]["unknown"] = json!(true);
    cases.push(body);
    let mut body = request(false);
    body["messages"][0]["content"] = json!([{"type":"image_url","image_url":{"url":"x"}}]);
    cases.push(body);
    let mut body = request(false);
    body["messages"] = json!([{"role":"tool","tool_call_id":"orphan","content":"result"}]);
    cases.push(body);
    for body in cases {
        let (status, response) = h.send(body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(response.contains("INVALID_CHAT_REQUEST"));
    }
    assert!(h.fixture.requests.lock().unwrap().is_empty());
    assert!(h.state.store.requests().unwrap().is_empty());
}
