use axum::{
    body::Body,
    extract::Json,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Router,
};
use bytes::Bytes;
use futures_util::stream;
use gateway_domain::{new_id, now_ms};
use serde_json::{json, Value};
use std::{convert::Infallible, time::Duration};

pub fn router() -> Router {
    Router::new()
        .route("/v1/models", get(models))
        .route("/v1/chat/completions", post(chat))
        .route("/auth/v1/models", get(auth_models))
        .route("/auth/v1/chat/completions", post(auth_chat))
}
async fn models() -> Json<Value> {
    Json(json!({"object":"list","data":[{"id":"demo-chat","object":"model"}]}))
}
async fn auth_models(headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":{"code":"invalid_api_key"}})),
        )
            .into_response();
    }
    models().await.into_response()
}
async fn auth_chat(headers: HeaderMap, Json(value): Json<Value>) -> Response {
    if !authorized(&headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":{"code":"invalid_api_key"}})),
        )
            .into_response();
    }
    chat(Json(value)).await
}
fn authorized(headers: &HeaderMap) -> bool {
    headers.get("authorization").and_then(|v| v.to_str().ok()) == Some("Bearer mock-only-secret")
}
async fn chat(Json(value): Json<Value>) -> Response {
    let prompt = value["messages"]
        .as_array()
        .and_then(|m| m.last())
        .and_then(|m| m["content"].as_str())
        .unwrap_or("")
        .to_string();
    // Test-only fixtures for the first-byte watchdog. The markers are matched
    // anywhere in the request body so the model name can stay a registered one
    // (`demo-chat`); nothing here exists on a production path — this is the
    // in-process demo mock, and these branches only shape its reply.
    //
    // `probe-slow-body` contains `probe-slow`, so it is tested first.
    let raw_body = value.to_string();
    let wants_slow_body = raw_body.contains("probe-slow-body");
    let wants_slow_header = !wants_slow_body && raw_body.contains("probe-slow");
    if prompt == "/error429" {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({"error":{"code":"rate_limit"}})),
        )
            .into_response();
    }
    if prompt == "/error500" {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error":{"code":"internal"}})),
        )
            .into_response();
    }
    if prompt == "/business-error" {
        return Json(json!({"error":{"code":"insufficient_quota"}})).into_response();
    }
    if prompt == "/invalid-json" {
        return ([("content-type", "application/json")], "not-json").into_response();
    }
    let answer=format!("这是本地演示响应 / Local mock response: {prompt}\n真实 API 接入后，回复将来自你配置的上游。配置和凭据不会发送给演示服务以外的地址。");
    let model = value["model"].as_str().unwrap_or("demo-chat").to_string();
    if model == "probe-missing" {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error":{"code":"model_not_found"}})),
        )
            .into_response();
    }
    if model == "probe-rate" {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({"error":{"code":"rate_limit"}})),
        )
            .into_response();
    }
    if model == "probe-auth" {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":{"code":"invalid_api_key"}})),
        )
            .into_response();
    }
    if model == "probe-empty" {
        return Json(json!({"choices":[{"message":{"role":"assistant","content":""},"finish_reason":"stop"}]})).into_response();
    }
    if model == "probe-slow" {
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    if wants_slow_header {
        // Longer than a 200 ms watchdog, short enough for a hand-run check.
        // Mock-only: a real vendor's latency is not simulated here.
        tokio::time::sleep(Duration::from_millis(800)).await;
    }
    let id = new_id("chatcmpl_");
    let created = now_ms() / 1000;
    // Only a user turn selects a tool fixture. A manually supplied tool result
    // remains ordinary demo input; the mock never executes or follows up calls.
    let user_turn = value["messages"]
        .as_array()
        .and_then(|messages| messages.last())
        .is_some_and(|message| message["role"] == "user");
    let tool_mode = user_turn
        && matches!(
            prompt.as_str(),
            "/tool-json" | "/tool-mixed" | "/tool-stream" | "/tool-error" | "/tool-truncated"
        );
    let streaming = value["stream"].as_bool().unwrap_or(false);
    if streaming && wants_slow_body {
        // Headers go out at once (the first frame carries no delay), then one
        // frame every 250 ms: far slower than a 200 ms watchdog, which must not
        // cut a body whose headers already arrived. Mock-only fixture.
        let mut frames: Vec<String> = (0..4)
            .map(|index| {
                format!(
                    "data: {}\n\n",
                    json!({"id":id,"object":"chat.completion.chunk","created":created,"model":model,"choices":[{"index":0,"delta":{"content":format!("f{index}")},"finish_reason":null}]})
                )
            })
            .collect();
        frames.push(format!("data: {}\n\n",json!({"id":id,"object":"chat.completion.chunk","created":created,"model":model,"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]})));
        frames.push("data: [DONE]\n\n".into());
        return sse_response_with_delay(frames, Duration::from_millis(250));
    }
    if tool_mode && prompt == "/tool-error" && !streaming {
        return Json(json!({"error":{"code":"upstream_failure"}})).into_response();
    }
    if tool_mode {
        let content = if prompt == "/tool-mixed" {
            json!("Checking 北京 with a local demo tool.")
        } else {
            Value::Null
        };
        if !streaming {
            return Json(json!({"id":id,"object":"chat.completion","created":created,"model":model,"choices":[{"index":0,"message":{"role":"assistant","content":content,"tool_calls":[{"id":"call_mock_lookup","type":"function","function":{"name":"lookup","arguments":"{ \"city\": \"北京\" }"}}]},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":null,"completion_tokens":null,"total_tokens":null}})).into_response();
        }
        // Name and opaque argument strings must be concatenated by call index,
        // not parsed or executed independently as each SSE chunk arrives.
        let deltas = [
            json!({"role":"assistant","content":content,"tool_calls":[{"index":0,"id":"call_mock_lookup","type":"function","function":{"name":"look","arguments":""}}]}),
            json!({"tool_calls":[{"index":0,"function":{"name":"up","arguments":"{ \"city\": "}}]}),
            json!({"tool_calls":[{"index":0,"function":{"arguments":"\"北"}}]}),
            json!({"tool_calls":[{"index":0,"function":{"arguments":"京\" }"}}]}),
        ];
        let mut frames: Vec<String> = deltas
            .into_iter()
            .map(|delta| {
                format!("data: {}\n\n", json!({"id":id,"object":"chat.completion.chunk","created":created,"model":model,"choices":[{"index":0,"delta":delta,"finish_reason":null}]}))
            })
            .collect();
        if prompt == "/tool-error" || prompt == "/tool-truncated" {
            frames.truncate(2);
            if prompt == "/tool-error" {
                frames.push(format!(
                    "data: {}\n\n",
                    json!({"error":{"code":"upstream_failure"}})
                ));
            }
        } else {
            frames.push(format!("data: {}\n\n", json!({"id":id,"object":"chat.completion.chunk","created":created,"model":model,"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]})));
            frames.push("data: [DONE]\n\n".into());
        }
        return sse_response(frames);
    }
    if !streaming {
        return Json(json!({"id":id,"object":"chat.completion","created":created,"model":model,"choices":[{"index":0,"message":{"role":"assistant","content":answer},"finish_reason":"stop"}],"usage":{"prompt_tokens":null,"completion_tokens":null,"total_tokens":null}})).into_response();
    }
    let mut frames: Vec<String> = Vec::new();
    let letters: Vec<char> = answer.chars().collect();
    for text in letters.chunks(9) {
        let content: String = text.iter().collect();
        frames.push(format!("data: {}\n\n",json!({"id":id,"object":"chat.completion.chunk","created":created,"model":model,"choices":[{"index":0,"delta":{"content":content},"finish_reason":null}]})));
    }
    if prompt == "/stream-error" {
        frames.truncate(1);
        frames.push(format!(
            "data: {}\n\n",
            json!({"error":{"code":"upstream_failure"}})
        ));
    } else if prompt == "/truncated" {
        frames.truncate(1);
    } else {
        frames.push(format!("data: {}\n\n",json!({"id":id,"object":"chat.completion.chunk","created":created,"model":model,"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]})));
        frames.push("data: [DONE]\n\n".into());
    }
    if prompt == "/cancel-slow" {
        return sse_response_with_delay(frames, Duration::from_secs(5));
    }
    sse_response(frames)
}

fn sse_response(frames: Vec<String>) -> Response {
    sse_response_with_delay(frames, Duration::from_millis(100))
}

fn sse_response_with_delay(frames: Vec<String>, delay: Duration) -> Response {
    let events = stream::unfold(
        (frames.into_iter(), true),
        move |(mut frames, first)| async move {
            let next = frames.next()?;
            if !first {
                tokio::time::sleep(delay).await;
            }
            Some((Ok::<Bytes, Infallible>(Bytes::from(next)), (frames, false)))
        },
    );
    (
        [
            ("content-type", "text/event-stream"),
            ("cache-control", "no-cache"),
        ],
        Body::from_stream(events),
    )
        .into_response()
}
