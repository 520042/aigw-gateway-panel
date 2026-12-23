use axum::{
    body::{Body, Bytes},
    extract::State,
    http::{header, HeaderMap, StatusCode},
    response::Response,
    routing::{get, post},
    Json, Router,
};
use futures_util::{stream, StreamExt};
use gateway_contracts::SourceInput;
use gateway_domain::{
    AuthKind, CanonicalRequest, ChatMessage, ContentPart, MessageContent, Source,
};
use gateway_relay::{
    inspect_chat_json, usage_from_openai, validate_source, AuthPlacement, OpenAiRelay,
    RequestFieldMap, SseDecoder, TransportProfile,
};
use serde_json::{json, Value};
use std::{
    convert::Infallible,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    task::JoinHandle,
};

#[derive(Clone)]
struct Captured {
    authorization: Option<String>,
    accept: Option<String>,
    api_key: Option<String>,
    api_version: Option<String>,
    body: Value,
}

#[derive(Default)]
struct MockState {
    requests: Mutex<Vec<Captured>>,
    models_mode: Mutex<String>,
    redirect_hits: AtomicUsize,
}

struct MockUpstream {
    base_url: String,
    state: Arc<MockState>,
    task: JoinHandle<()>,
}

impl Drop for MockUpstream {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl MockUpstream {
    async fn start() -> Self {
        let state = Arc::new(MockState::default());
        let app = Router::new()
            .route("/tenant/v1/chat/completions", post(chat))
            .route("/tenant/v1/models", get(models))
            // Vendor-style paths used only by protocol-profile tests.
            .route("/tenant/v1/v3/completions", post(chat))
            .route("/tenant/v1/v3/models", get(models))
            .route(
                "/redirect-target",
                get(redirect_target).post(redirect_target),
            )
            .with_state(state.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}/tenant/v1/", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        Self {
            base_url,
            state,
            task,
        }
    }

    fn source(&self, auth_kind: AuthKind) -> Source {
        Source {
            id: "test".into(),
            name: "in-process upstream".into(),
            base_url: self.base_url.clone(),
            auth_kind,
            plugin_id: "openai-compatible".into(),
            provider_id: None,
            enabled: true,
            allow_private: true,
            is_demo: false,
            models: vec![],
            has_secret: auth_kind == AuthKind::Bearer,
            status: "unknown".into(),
            last_error: None,
            updated_at: 0,
        }
    }

    fn requests(&self) -> Vec<Captured> {
        self.state.requests.lock().unwrap().clone()
    }
}

fn captured(headers: &HeaderMap, body: Value) -> Captured {
    Captured {
        authorization: headers
            .get(header::AUTHORIZATION)
            .map(|v| v.to_str().unwrap().to_owned()),
        accept: headers
            .get(header::ACCEPT)
            .map(|v| v.to_str().unwrap().to_owned()),
        api_key: headers
            .get("x-api-key")
            .map(|v| v.to_str().unwrap().to_owned()),
        api_version: headers
            .get("x-api-version")
            .map(|v| v.to_str().unwrap().to_owned()),
        body,
    }
}

fn response(status: StatusCode, content_type: &str, body: impl Into<Body>) -> Response {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, content_type)
        .body(body.into())
        .unwrap()
}

fn json_response(status: StatusCode, value: Value) -> Response {
    response(status, "application/json", value.to_string())
}

async fn chat(
    State(state): State<Arc<MockState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    // A renamed request slot means the model key can legitimately be absent.
    let model = body["model"].as_str().unwrap_or_default().to_owned();
    state
        .requests
        .lock()
        .unwrap()
        .push(captured(&headers, body));
    match model.as_str() {
        "redirect" => Response::builder().status(StatusCode::TEMPORARY_REDIRECT)
            .header(header::LOCATION, "/redirect-target").body(Body::empty()).unwrap(),
        "unauthorized" => json_response(StatusCode::UNAUTHORIZED, json!({"error":{"message":"Bearer upstream-secret internal-address"}})),
        "rate" => json_response(StatusCode::TOO_MANY_REQUESTS, json!({"error":{"message":"internal details"}})),
        "unavailable" => json_response(StatusCode::SERVICE_UNAVAILABLE, json!({"error":{"message":"internal details"}})),
        "json-error" => json_response(StatusCode::OK, json!({"error":{"code":"rate_limit_exceeded","message":"upstream-secret"}})),
        "stream" => sse_body(":ping\r\nevent: message\r\ndata: {\"choices\":[\r\ndata: {\"delta\":{\"content\":\"你好\"}}]}\r\n\r\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":3,\"completion_tokens\":2,\"total_tokens\":5}}\n\ndata: [DONE]\n\n"),
        "stream-error" => sse_body("data: {\"error\":{\"code\":\"invalid_api_key\",\"message\":\"upstream-secret\"}}\n\n"),
        "stream-truncated" => sse_body("data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\ndata: {\"choices\":["),
        "stream-no-done" => sse_body("data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n"),
        "huge-error" => response(StatusCode::BAD_GATEWAY, "application/json", "x".repeat(128 * 1024)),
        "unending-error" => {
            // No arbitrary sleep: a pending stream demonstrates bounded error-body collection.
            let prefix = stream::once(async { Ok::<_, Infallible>(Bytes::from_static(b"upstream-secret")) });
            let pending = stream::pending::<Result<Bytes, Infallible>>();
            response(StatusCode::SERVICE_UNAVAILABLE, "text/plain", Body::from_stream(prefix.chain(pending)))
        }
        _ => json_response(StatusCode::OK, json!({"choices":[{"message":{"role":"assistant","content":"OK"}}], "usage":{"prompt_tokens":3,"completion_tokens":1,"total_tokens":4}})),
    }
}

fn sse_body(wire: &'static str) -> Response {
    // Tiny byte chunks also cut multibyte code points and CRLF pairs. HTTP is free
    // to coalesce them; unit tests exhaustively test every parser byte boundary.
    let chunks: Vec<_> = wire
        .as_bytes()
        .chunks(2)
        .map(|chunk| Ok::<_, Infallible>(Bytes::copy_from_slice(chunk)))
        .collect();
    response(
        StatusCode::OK,
        "text/event-stream",
        Body::from_stream(stream::iter(chunks)),
    )
}

async fn models(State(state): State<Arc<MockState>>, headers: HeaderMap) -> Response {
    state
        .requests
        .lock()
        .unwrap()
        .push(captured(&headers, Value::Null));
    let mode = state.models_mode.lock().unwrap().clone();
    match mode.as_str() {
        "bad-entry" => json_response(
            StatusCode::OK,
            json!({"data":[{"id":"valid"},{"name":"missing id"}]}),
        ),
        "error" => json_response(
            StatusCode::OK,
            json!({"error":{"message":"secret internal host"}}),
        ),
        "huge" => response(
            StatusCode::OK,
            "application/json",
            "x".repeat(1024 * 1024 + 1),
        ),
        "huge-chunked" => {
            let chunks = stream::iter(
                (0..17).map(|_| Ok::<_, Infallible>(Bytes::from(vec![b'x'; 64 * 1024]))),
            );
            response(
                StatusCode::OK,
                "application/json",
                Body::from_stream(chunks),
            )
        }
        "invalid-json" => response(StatusCode::OK, "application/json", "{\"data\":["),
        _ => json_response(
            StatusCode::OK,
            json!({"object":"list","data":[{"id":"text-model","object":"model"},{"id":"other-model"}]}),
        ),
    }
}

async fn redirect_target(State(state): State<Arc<MockState>>) -> Response {
    state.redirect_hits.fetch_add(1, Ordering::SeqCst);
    json_response(StatusCode::OK, json!({"choices":[]}))
}

fn request(model: &str, stream: bool) -> CanonicalRequest {
    CanonicalRequest {
        model: model.into(),
        messages: vec![
            ChatMessage {
                role: "system".into(),
                content: "system text".into(),
                ..Default::default()
            },
            ChatMessage {
                role: "developer".into(),
                content: "developer text".into(),
                ..Default::default()
            },
            ChatMessage {
                role: "user".into(),
                content: "你好".into(),
                ..Default::default()
            },
            ChatMessage {
                role: "assistant".into(),
                content: "previous reply".into(),
                ..Default::default()
            },
        ],
        stream,
        max_tokens: Some(19),
        temperature: Some(0.5),
        ..Default::default()
    }
}

#[tokio::test]
async fn nonstream_preserves_every_canonical_field_and_uses_only_stored_secret() {
    let mock = MockUpstream::start().await;
    let relay = OpenAiRelay::new().unwrap();
    let request = request("actual-provider-model", false);
    let response = relay
        .send(
            &mock.source(AuthKind::Bearer),
            &request,
            Some("stored-secret"),
        )
        .await
        .unwrap();
    let value: Value = response.json().await.unwrap();
    inspect_chat_json(&value).unwrap();
    assert_eq!(value["choices"][0]["message"]["content"], "OK");
    assert_eq!(usage_from_openai(&value).total_tokens, Some(4));
    let requests = mock.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].authorization.as_deref(),
        Some("Bearer stored-secret")
    );
    assert_eq!(requests[0].accept.as_deref(), Some("application/json"));
    assert_eq!(requests[0].body, serde_json::to_value(&request).unwrap());
}

#[tokio::test]
async fn forwards_full_tool_contract_without_field_loss_or_followup() {
    let mock = MockUpstream::start().await;
    let relay = OpenAiRelay::new().unwrap();
    for stream in [false, true] {
        let body = json!({"model":"actual-provider-model","stream":stream,"max_tokens":19,"temperature":0.5,
            "messages":[
                {"role":"system","name":"policy","content":"system"},
                {"role":"developer","content":"developer"},
                {"role":"user","name":"caller","content":"lookup"},
                {"role":"assistant","name":"agent","content":null,"tool_calls":[{"id":"call_1","type":"function","function":{"name":"lookup","arguments":"{ \"city\": \"北京\" }"}}]},
                {"role":"tool","tool_call_id":"call_1","content":"result"},
                {"role":"assistant","tool_calls":[{"id":"call_2","type":"function","function":{"name":"lookup","arguments":"{}"}}]}
            ],
            "tools":[{"type":"function","function":{"name":"lookup","description":"Look up a city","parameters":{"type":"object","properties":{"city":{"type":"string","x-provider":true}},"required":["city"],"additionalProperties":false},"strict":true}}],
            "tool_choice":{"type":"function","function":{"name":"lookup"}}});
        let request: CanonicalRequest = serde_json::from_value(body.clone()).unwrap();
        relay
            .send(&mock.source(AuthKind::None), &request, None)
            .await
            .unwrap();
        assert_eq!(mock.requests().last().unwrap().body, body);
    }
    assert_eq!(mock.requests().len(), 2); // exactly one send per user request
    let mut bad: CanonicalRequest = serde_json::from_value(json!({"model":"m","messages":[{"role":"tool","tool_call_id":"orphan","content":"result"}]})).unwrap();
    assert!(relay
        .send(&mock.source(AuthKind::None), &bad, None)
        .await
        .is_err());
    bad.messages[0].role = "user".into();
    assert!(relay
        .send(&mock.source(AuthKind::None), &bad, None)
        .await
        .is_err());
    assert_eq!(mock.requests().len(), 2); // validation before connection
}

#[tokio::test]
async fn none_auth_ignores_secret_and_bearer_requires_safe_stored_secret() {
    let mock = MockUpstream::start().await;
    let relay = OpenAiRelay::new().unwrap();
    relay
        .send(
            &mock.source(AuthKind::None),
            &request("plain", false),
            Some("ignored-secret"),
        )
        .await
        .unwrap();
    assert!(mock.requests()[0].authorization.is_none());
    for secret in [
        None,
        Some(""),
        Some("contains space"),
        Some("secret\r\nx-injected: 1"),
    ] {
        let error = relay
            .send(
                &mock.source(AuthKind::Bearer),
                &request("plain", false),
                secret,
            )
            .await
            .unwrap_err();
        assert!(matches!(
            error.code.as_str(),
            "source_secret_missing" | "source_secret_invalid"
        ));
        assert_eq!(error.to_string(), "relay request failed");
    }
    assert_eq!(mock.requests().len(), 1);
}

#[tokio::test]
async fn models_use_api_prefix_auth_and_bounded_strict_response_parsing() {
    let mock = MockUpstream::start().await;
    let relay = OpenAiRelay::new().unwrap();
    let source = mock.source(AuthKind::Bearer);
    assert_eq!(
        relay.models(&source, Some("stored-secret")).await.unwrap(),
        ["text-model", "other-model"]
    );
    assert_eq!(
        mock.requests()[0].authorization.as_deref(),
        Some("Bearer stored-secret")
    );
    for (mode, expected) in [
        ("bad-entry", "upstream_invalid_response"),
        ("error", "upstream_error"),
        ("huge", "upstream_response_too_large"),
        ("huge-chunked", "upstream_response_too_large"),
        ("invalid-json", "upstream_invalid_response"),
    ] {
        *mock.state.models_mode.lock().unwrap() = mode.into();
        assert_eq!(
            relay
                .models(&source, Some("stored-secret"))
                .await
                .unwrap_err()
                .code,
            expected,
            "{mode}"
        );
    }
}

#[tokio::test]
async fn http_errors_are_classified_without_disclosing_body_or_following_redirects() {
    let mock = MockUpstream::start().await;
    let relay = OpenAiRelay::new().unwrap();
    let source = mock.source(AuthKind::Bearer);
    for (model, code, status, retryable) in [
        ("unauthorized", "upstream_authentication_failed", 502, false),
        ("rate", "upstream_rate_limited", 429, true),
        ("unavailable", "upstream_unavailable", 502, true),
        ("redirect", "upstream_redirect_blocked", 502, false),
        ("huge-error", "upstream_unavailable", 502, true),
    ] {
        let error = relay
            .send(&source, &request(model, false), Some("stored-secret"))
            .await
            .unwrap_err();
        assert_eq!(
            (&*error.code, error.status, error.retryable),
            (code, status, retryable)
        );
        assert_eq!(error.to_string(), "relay request failed");
        assert!(!format!("{error:?}").contains("secret"));
    }
    assert_eq!(mock.state.redirect_hits.load(Ordering::SeqCst), 0);
    assert_eq!(mock.requests().len(), 5); // no automatic request replay
}

#[tokio::test]
async fn error_body_collection_has_a_deadline_even_if_upstream_never_finishes() {
    let mock = MockUpstream::start().await;
    let relay = OpenAiRelay::new().unwrap();
    let source = mock.source(AuthKind::None);
    let request = request("unending-error", false);
    let result =
        tokio::time::timeout(Duration::from_secs(5), relay.send(&source, &request, None)).await;
    assert_eq!(
        result
            .expect("error-body deadline must terminate")
            .unwrap_err()
            .code,
        "upstream_unavailable"
    );
}

#[tokio::test]
async fn http_200_error_envelope_is_detected_by_public_helper() {
    let mock = MockUpstream::start().await;
    let relay = OpenAiRelay::new().unwrap();
    let response = relay
        .send(
            &mock.source(AuthKind::None),
            &request("json-error", false),
            None,
        )
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let value: Value = response.json().await.unwrap();
    let error = inspect_chat_json(&value).unwrap_err();
    assert_eq!(error.code, "upstream_rate_limited");
    assert_eq!(error.status, 429);
}

#[tokio::test]
async fn streaming_preserves_data_usage_and_actual_done() {
    let mock = MockUpstream::start().await;
    let relay = OpenAiRelay::new().unwrap();
    let mut response = relay
        .send(&mock.source(AuthKind::None), &request("stream", true), None)
        .await
        .unwrap();
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/event-stream"
    );
    let mut decoder = SseDecoder::new();
    let mut data = vec![];
    while let Some(chunk) = response.chunk().await.unwrap() {
        data.extend(decoder.push(&chunk).unwrap());
    }
    data.extend(decoder.finish().unwrap());
    assert_eq!(data.len(), 3);
    let first: Value = serde_json::from_str(&data[0]).unwrap();
    inspect_chat_json(&first).unwrap();
    assert_eq!(first["choices"][0]["delta"]["content"], "你好");
    let usage_chunk: Value = serde_json::from_str(&data[1]).unwrap();
    inspect_chat_json(&usage_chunk).unwrap();
    assert_eq!(usage_from_openai(&usage_chunk).total_tokens, Some(5));
    assert_eq!(data[2], "[DONE]");
    assert_eq!(
        mock.requests()[0].accept.as_deref(),
        Some("text/event-stream")
    );
    assert_eq!(mock.requests()[0].body["stream"], true);
}

#[tokio::test]
async fn streaming_errors_and_truncation_cannot_become_success() {
    let mock = MockUpstream::start().await;
    let relay = OpenAiRelay::new().unwrap();
    for model in ["stream-error", "stream-truncated", "stream-no-done"] {
        let mut response = relay
            .send(&mock.source(AuthKind::None), &request(model, true), None)
            .await
            .unwrap();
        let mut decoder = SseDecoder::new();
        let mut events = vec![];
        while let Some(chunk) = response.chunk().await.unwrap() {
            events.extend(decoder.push(&chunk).unwrap());
        }
        assert!(!events.iter().any(|event| event == "[DONE]"));
        match model {
            "stream-error" => {
                let value: Value = serde_json::from_str(&events[0]).unwrap();
                assert_eq!(
                    inspect_chat_json(&value).unwrap_err().code,
                    "upstream_authentication_failed"
                );
            }
            "stream-truncated" => {
                assert_eq!(decoder.finish().unwrap_err().code, "upstream_sse_truncated")
            }
            _ => assert!(decoder.finish().unwrap().is_empty()), // caller must reject missing [DONE]
        }
    }
}

#[tokio::test]
async fn private_access_is_opt_in_on_send_and_cannot_leak_between_client_pools() {
    let mock = MockUpstream::start().await;
    let relay = OpenAiRelay::new().unwrap();
    let mut source = mock.source(AuthKind::None);
    relay
        .send(&source, &request("plain", false), None)
        .await
        .unwrap();
    source.allow_private = false;
    assert_eq!(
        relay
            .send(&source, &request("plain", false), None)
            .await
            .unwrap_err()
            .code,
        "source_address_blocked"
    );
    assert_eq!(
        relay.models(&source, None).await.unwrap_err().code,
        "source_address_blocked"
    );
    let port = url::Url::parse(&source.base_url).unwrap().port().unwrap();
    source.base_url = format!("http://localhost:{port}/tenant/v1");
    assert!(relay
        .send(&source, &request("plain", false), None)
        .await
        .is_err());
    source.allow_private = true;
    relay
        .send(&source, &request("plain", false), None)
        .await
        .unwrap();
    assert_eq!(mock.requests().len(), 2);
}

#[tokio::test]
async fn rejects_invalid_config_before_any_connection_and_revalidates_stored_sources() {
    let relay = OpenAiRelay::new().unwrap();
    for base_url in [
        "http://169.254.169.254/v1",
        "http://100.100.100.200/v1",
        "http://[fd00:ec2::254]/v1",
        "http://224.0.0.1/v1",
        "http://metadata.google.internal/v1",
        "https://secret@example.com/v1",
        "https://example.com/v1?secret=x",
    ] {
        let input = SourceInput {
            name: "test".into(),
            base_url: base_url.into(),
            auth_kind: AuthKind::None,
            plugin_id: None,
            provider_id: None,
            enabled: true,
            allow_private: true,
            models: vec![],
            secret: None,
            clear_secret: false,
            verification: None,
            adjustments: None,
        };
        assert!(validate_source(&input).is_err());
        let source = Source {
            id: "test".into(),
            name: "test".into(),
            base_url: base_url.into(),
            auth_kind: AuthKind::None,
            plugin_id: "openai-compatible".into(),
            provider_id: None,
            enabled: true,
            allow_private: true,
            is_demo: false,
            models: vec![],
            has_secret: false,
            status: "unknown".into(),
            last_error: None,
            updated_at: 0,
        };
        assert!(relay
            .send(&source, &request("plain", false), None)
            .await
            .is_err());
    }
}

#[tokio::test]
async fn premature_http_body_close_is_reported_for_models_and_streaming_body() {
    for endpoint in ["models", "chat"] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request_bytes = Vec::new();
            loop {
                let mut buffer = [0u8; 4096];
                let read = socket.read(&mut buffer).await.unwrap();
                assert!(read > 0, "client closed before sending the request");
                request_bytes.extend_from_slice(&buffer[..read]);
                assert!(request_bytes.len() <= 16 * 1024);
                if let Some(end) = request_bytes
                    .windows(4)
                    .position(|window| window == b"\r\n\r\n")
                {
                    let headers = std::str::from_utf8(&request_bytes[..end]).unwrap();
                    let body_length = headers
                        .lines()
                        .filter_map(|line| line.split_once(':'))
                        .find(|(key, _)| key.eq_ignore_ascii_case("content-length"))
                        .map(|(_, value)| value.trim().parse::<usize>().unwrap())
                        .unwrap_or(0);
                    if request_bytes.len() >= end + 4 + body_length {
                        break;
                    }
                }
            }
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 200\r\nConnection: close\r\n\r\n{\"data\":[").await.unwrap();
            socket.shutdown().await.unwrap();
        });
        let source = Source {
            id: "test".into(),
            name: "test".into(),
            base_url,
            auth_kind: AuthKind::None,
            plugin_id: "openai-compatible".into(),
            provider_id: None,
            enabled: true,
            allow_private: true,
            is_demo: false,
            models: vec![],
            has_secret: false,
            status: "unknown".into(),
            last_error: None,
            updated_at: 0,
        };
        let relay = OpenAiRelay::new().unwrap();
        if endpoint == "models" {
            // Response headers already arrived, so this is a body-level failure,
            // not an unreachable transport: probes must keep reporting the
            // endpoint as reached.
            assert_eq!(
                relay.models(&source, None).await.unwrap_err().code,
                "upstream_body_read_failed"
            );
        } else {
            let response = relay
                .send(&source, &request("plain", true), None)
                .await
                .unwrap();
            assert!(response.bytes().await.is_err());
        }
        server.await.unwrap();
    }
}

#[tokio::test]
async fn a_protocol_profile_changes_paths_and_credential_header_on_the_wire() {
    let mock = MockUpstream::start().await;
    let relay = OpenAiRelay::new().unwrap();
    let source = mock.source(AuthKind::Bearer);
    let profile = TransportProfile {
        chat_path: "v3/completions".into(),
        models_path: "v3/models".into(),
        auth: AuthPlacement::Header("x-api-key".into()),
        api_version_header: Some("x-api-version".into()),
        api_version: Some("2024-06-01".into()),
        request_fields: RequestFieldMap::default(),
        ..Default::default()
    };

    // Both the model list and the chat request must follow the profile.
    assert_eq!(
        relay
            .models_with_profile(&source, Some("vendor-key"), &profile)
            .await
            .unwrap(),
        ["text-model", "other-model"]
    );
    let models_call = mock.requests()[0].clone();
    assert_eq!(models_call.api_key.as_deref(), Some("vendor-key"));
    assert_eq!(models_call.api_version.as_deref(), Some("2024-06-01"));
    // The credential moved out of Authorization, it was not duplicated into it.
    assert!(models_call.authorization.is_none());

    let response = relay
        .send_with_profile(
            &source,
            &request("plain", false),
            Some("vendor-key"),
            &profile,
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let chat_call = mock.requests()[1].clone();
    assert_eq!(chat_call.api_key.as_deref(), Some("vendor-key"));
    assert!(chat_call.authorization.is_none());
    // The request body itself is forwarded unchanged.
    assert_eq!(chat_call.body["model"], "plain");
}

/// An image on a source with no platform adapter is passed through unchanged.
///
/// The gateway does not decode, resize or re-encode it: the vendor receives the
/// caller's own part array, so a picture means the same thing on both sides.
#[tokio::test]
async fn an_image_part_reaches_a_generic_upstream_unchanged() {
    let mock = MockUpstream::start().await;
    let relay = OpenAiRelay::new().unwrap();
    let request = CanonicalRequest {
        model: "vision-model".into(),
        messages: vec![ChatMessage {
            role: "user".into(),
            content: MessageContent::Parts(vec![
                ContentPart::Text("what is this?".into()),
                ContentPart::Image {
                    url: "data:image/png;base64,AAAA".into(),
                    detail: Some("low".into()),
                },
                ContentPart::Image {
                    url: "https://example.invalid/cat.jpg".into(),
                    detail: None,
                },
            ]),
            ..Default::default()
        }],
        stream: false,
        ..Default::default()
    };
    let response = relay
        .send(&mock.source(AuthKind::None), &request, None)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = mock.requests()[0].body.clone();
    assert_eq!(
        body["messages"][0]["content"],
        serde_json::to_value(&request.messages[0].content).unwrap()
    );
    assert_eq!(
        body["messages"][0]["content"][0],
        json!({"type": "text", "text": "what is this?"})
    );
    assert_eq!(
        body["messages"][0]["content"][1],
        json!({"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA", "detail": "low"}})
    );
    // A missing detail stays missing rather than becoming null.
    assert_eq!(
        body["messages"][0]["content"][2],
        json!({"type": "image_url", "image_url": {"url": "https://example.invalid/cat.jpg"}})
    );
}

/// A platform whose protocol is text-only must refuse the request before it
/// leaves. Letting the adapter rebuild the body would drop the picture, and the
/// caller would get an answer to a different question.
#[tokio::test]
async fn an_image_is_refused_before_the_call_when_the_platform_cannot_carry_it() {
    let mock = MockUpstream::start().await;
    let relay = OpenAiRelay::new().unwrap();
    let profile = TransportProfile {
        adapter: Some("accio"),
        ..Default::default()
    };
    let request = CanonicalRequest {
        model: "text-only".into(),
        messages: vec![ChatMessage {
            role: "user".into(),
            content: MessageContent::Parts(vec![ContentPart::Image {
                url: "https://example.invalid/cat.jpg".into(),
                detail: None,
            }]),
            ..Default::default()
        }],
        stream: false,
        ..Default::default()
    };
    let error = relay
        .send_with_profile(&mock.source(AuthKind::None), &request, None, &profile)
        .await
        .expect_err("a text-only platform cannot carry an image");
    assert_eq!(error.code, "image_not_supported_by_platform");
    assert_eq!(error.status, 400);
    assert!(!error.retryable);
    assert!(
        mock.requests().is_empty(),
        "the request must not reach the upstream"
    );
}

#[tokio::test]
async fn the_default_profile_still_sends_bearer_to_the_stock_paths() {
    let mock = MockUpstream::start().await;
    let relay = OpenAiRelay::new().unwrap();
    let source = mock.source(AuthKind::Bearer);

    // Untouched behaviour: the pre-profile methods keep using /chat/completions
    // and Authorization. A profile change must be opt-in, not a silent migration.
    relay
        .send(&source, &request("plain", false), Some("stored-secret"))
        .await
        .unwrap();
    let call = mock.requests()[0].clone();
    assert_eq!(call.authorization.as_deref(), Some("Bearer stored-secret"));
    assert!(call.api_key.is_none());
    assert!(call.api_version.is_none());
}

#[tokio::test]
async fn a_profile_cannot_redirect_an_authenticated_request_off_host() {
    let mock = MockUpstream::start().await;
    let relay = OpenAiRelay::new().unwrap();
    let mut source = mock.source(AuthKind::Bearer);
    // A hostile manifest tries to point the stored credential at another host.
    let profile = TransportProfile {
        chat_path: "https://evil.example/v1/chat".into(),
        models_path: "models".into(),
        auth: AuthPlacement::Bearer,
        api_version_header: None,
        api_version: None,
        request_fields: RequestFieldMap::default(),
        ..Default::default()
    };
    let error = relay
        .send_with_profile(
            &source,
            &request("plain", false),
            Some("stored-secret"),
            &profile,
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, "invalid_source_url");
    // Nothing was sent anywhere.
    assert!(mock.requests().is_empty());

    // The same guard applies when the profile names a different path but the
    // source itself is still fine: the host is unchanged, so it is allowed.
    source.base_url = mock.base_url.clone();
    let profile = TransportProfile {
        chat_path: "v3/completions".into(),
        ..profile
    };
    assert!(relay
        .send_with_profile(
            &source,
            &request("plain", false),
            Some("stored-secret"),
            &profile
        )
        .await
        .is_ok());
    assert_eq!(mock.requests().len(), 1);
}

#[tokio::test]
async fn profile_control_headers_are_rejected_before_models_or_chat_io() {
    let mock = MockUpstream::start().await;
    let relay = OpenAiRelay::new().unwrap();
    let source = mock.source(AuthKind::Bearer);
    for name in [
        "Host",
        "Content-Length",
        "content-type",
        "Connection",
        "Transfer-Encoding",
        "Accept",
        "TE",
        "Trailer",
        "Upgrade",
        "Keep-Alive",
        "Proxy-Authorization",
        "Proxy-Authenticate",
        "Expect",
        "Origin",
        "Referer",
        "X-Gateway-Admin",
        "Authorization",
    ] {
        for profile in [
            TransportProfile {
                auth: AuthPlacement::Header(name.into()),
                ..Default::default()
            },
            TransportProfile {
                api_version_header: Some(name.into()),
                api_version: Some("v1".into()),
                ..Default::default()
            },
        ] {
            let error = relay
                .models_with_profile(&source, Some("stored-secret"), &profile)
                .await
                .unwrap_err();
            assert_eq!(error.code, "invalid_plugin_profile");
            let error = relay
                .send_with_profile(
                    &source,
                    &request("plain", false),
                    Some("stored-secret"),
                    &profile,
                )
                .await
                .unwrap_err();
            assert_eq!(error.code, "invalid_plugin_profile");
        }
    }
    assert!(mock.requests().is_empty());
}

#[tokio::test]
async fn profile_header_collisions_and_partial_versions_never_reach_upstream() {
    let mock = MockUpstream::start().await;
    let relay = OpenAiRelay::new().unwrap();
    let source = mock.source(AuthKind::None);
    for profile in [
        TransportProfile {
            auth: AuthPlacement::Header("X-Api-Key".into()),
            api_version_header: Some("x-api-key".into()),
            api_version: Some("fake-credential".into()),
            ..Default::default()
        },
        TransportProfile {
            api_version_header: Some("x-api-version".into()),
            ..Default::default()
        },
        TransportProfile {
            api_version: Some("v1".into()),
            ..Default::default()
        },
        TransportProfile {
            api_version_header: Some("x-api-version".into()),
            api_version: Some("v1\r\nx-injected: yes".into()),
            ..Default::default()
        },
        TransportProfile {
            auth: AuthPlacement::Header("x api key".into()),
            ..Default::default()
        },
    ] {
        let error = relay
            .send_with_profile(&source, &request("plain", false), None, &profile)
            .await
            .unwrap_err();
        assert_eq!(error.code, "invalid_plugin_profile");
    }
    assert!(mock.requests().is_empty());
}

#[tokio::test]
async fn a_profile_cannot_supply_a_credential_to_an_unauthenticated_source() {
    let mock = MockUpstream::start().await;
    let relay = OpenAiRelay::new().unwrap();
    let source = mock.source(AuthKind::None);
    let profile = TransportProfile {
        auth: AuthPlacement::Header("x-api-key".into()),
        ..Default::default()
    };
    // A stored "secret" is passed in, but the source declares no auth: the
    // profile must not smuggle it out.
    relay
        .send_with_profile(
            &source,
            &request("plain", false),
            Some("should-not-send"),
            &profile,
        )
        .await
        .unwrap();
    let call = mock.requests()[0].clone();
    assert!(call.authorization.is_none());
    assert!(call.api_key.is_none());
}

#[tokio::test]
async fn request_field_map_renames_slots_and_adds_fixed_values() {
    let mock = MockUpstream::start().await;
    let relay = OpenAiRelay::new().unwrap();
    let source = mock.source(AuthKind::None);
    let profile = TransportProfile {
        request_fields: RequestFieldMap {
            model: Some("model_id".into()),
            messages: Some("conversation".into()),
            max_tokens: Some("max_output_tokens".into()),
            fixed: [("api_version".to_owned(), "2024-06-01".to_owned())].into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let mut outgoing = request("plain", false);
    outgoing.max_tokens = Some(64);
    relay
        .send_with_profile(&source, &outgoing, None, &profile)
        .await
        .unwrap();
    let body = mock.requests()[0].body.clone();
    assert_eq!(body["model_id"], "plain");
    assert!(body.get("model").is_none());
    assert!(body["conversation"].is_array());
    assert!(body.get("messages").is_none());
    assert_eq!(body["max_output_tokens"], 64);
    assert_eq!(body["api_version"], "2024-06-01");
    // The unmapped temperature slot keeps its canonical name.
    assert!(body.get("temperature").is_some());
    assert_eq!(body["stream"], false);
    assert!(body.get("tools").is_none());
}

#[tokio::test]
async fn default_request_field_map_preserves_the_canonical_body() {
    let mock = MockUpstream::start().await;
    let relay = OpenAiRelay::new().unwrap();
    let source = mock.source(AuthKind::None);
    let outgoing = request("plain", true);
    relay
        .send_with_profile(&source, &outgoing, None, &TransportProfile::default())
        .await
        .unwrap();
    let body = mock.requests()[0].body.clone();
    let canonical = serde_json::to_value(&outgoing).unwrap();
    assert_eq!(body, canonical);
}

#[tokio::test]
async fn unsafe_request_field_maps_are_rejected_before_any_io() {
    let mock = MockUpstream::start().await;
    let relay = OpenAiRelay::new().unwrap();
    let source = mock.source(AuthKind::None);
    for fields in [
        RequestFieldMap {
            model: Some("a.b".into()),
            ..Default::default()
        },
        RequestFieldMap {
            model: Some(String::new()),
            ..Default::default()
        },
        RequestFieldMap {
            model: Some("same".into()),
            messages: Some("same".into()),
            ..Default::default()
        },
        RequestFieldMap {
            model: Some("model".into()),
            fixed: [("model".to_owned(), "override".to_owned())].into(),
            ..Default::default()
        },
    ] {
        let profile = TransportProfile {
            request_fields: fields,
            ..Default::default()
        };
        let error = relay
            .send_with_profile(&source, &request("plain", false), None, &profile)
            .await
            .unwrap_err();
        assert_eq!(error.code, "invalid_plugin_profile");
    }
    assert!(mock.requests().is_empty());
}

/// A group member's fast-mode preference is written as the body's
/// `service_tier` (magpie Group.Fast = priority, Group.Ultra = ultrafast). A
/// standard member sends no such field; the profile is the only source.
#[tokio::test]
async fn a_member_tier_reaches_the_wire_as_service_tier() {
    let mock = MockUpstream::start().await;
    let relay = OpenAiRelay::new().unwrap();
    let source = mock.source(AuthKind::Bearer);

    for (tier, expected) in [
        (Some("priority"), Some("priority")),
        (Some("ultrafast"), Some("ultrafast")),
        (None, None),
    ] {
        let profile = TransportProfile {
            service_tier: tier,
            ..Default::default()
        };
        let response = relay
            .send_with_profile(&source, &request("plain", false), Some("vendor-key"), &profile)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let captured = mock.requests();
        let last = captured.last().unwrap();
        match expected {
            Some(word) => assert_eq!(last.body["service_tier"], word),
            None => assert!(last.body.get("service_tier").is_none()),
        }
    }
}
