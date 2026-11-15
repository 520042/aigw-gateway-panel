use crate::{sources, subscriptions, ApiError, GatewayContext};
use axum::extract::FromRequest;
use axum::{
    body::Body,
    extract::{rejection::JsonRejection, State},
    http::header,
    response::{IntoResponse, Response},
    Json,
};
use bytes::Bytes;
use futures_util::StreamExt;
use gateway_domain::{new_id, now_ms, CanonicalRequest, RequestRecord, SourceRecord, Usage};
use gateway_relay::{
    inspect_chat_completion, inspect_chat_json, usage_from_openai, validate_request, SseDecoder,
};
use serde_json::{json, Value};
use std::{
    convert::Infallible,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

const BODY_LIMIT: usize = 8 * 1024 * 1024;

pub async fn chat(
    State(state): State<GatewayContext>,
    request: axum::extract::Request,
) -> Result<Response, ApiError> {
    let started = crate::reqlog::Stopwatch::start();
    // Read the attribution recorded by the client-key layer, then hand the
    // untouched request to the JSON extractor.
    let key_id = request
        .extensions()
        .get::<crate::attribution::ClientIdentity>()
        .map(|identity| identity.key_id.clone());
    let body: Result<Json<CanonicalRequest>, JsonRejection> =
        Json::<CanonicalRequest>::from_request(request, &state).await;
    let request = match body {
        Ok(Json(request)) => request,
        Err(_) => {
            let error = ApiError::new(400, "INVALID_CHAT_REQUEST");
            crate::reqlog::emit_rejected(
                &error.body.error.request_id,
                "/v1/chat/completions",
                "POST",
                &error,
                started.elapsed_ms(),
                key_id.as_deref(),
                None,
            );
            return Err(error);
        }
    };
    let requested_model = request.model.clone();
    match execute_attributed(state, request, key_id).await {
        Ok(response) => Ok(response),
        Err(error) => {
            // Rejections before a Journal (routing, validation, credential
            // resolution) would otherwise leave no correlated log line.
            crate::reqlog::emit_rejected(
                &error.body.error.request_id,
                "/v1/chat/completions",
                "POST",
                &error,
                started.elapsed_ms(),
                None,
                Some(&requested_model),
            );
            Err(error)
        }
    }
}

struct Journal {
    state: GatewayContext,
    source_snapshot: SourceRecord,
    record: RequestRecord,
    start: Instant,
    finished: bool,
}
impl Journal {
    fn finish(&mut self, status: &str, http_status: u16, error: Option<&str>) {
        self.record.status = status.into();
        self.record.status_code = http_status;
        self.record.error_code = error.map(String::from);
        self.record.duration_ms = self.start.elapsed().as_millis() as u64;
        self.state.metrics.record_request(status);
        // One structured line per completed call, carrying the same request id
        // the client saw. Only allowlisted fields are emitted.
        crate::reqlog::emit(&crate::reqlog::RequestLog {
            request_id: &self.record.id,
            route: "/v1/chat/completions",
            method: "POST",
            status: http_status,
            error_code: error,
            key_id: self.record.key_id.as_deref(),
            source_id: Some(&self.record.source_id),
            model: Some(&self.record.model),
            stream: Some(self.record.stream),
            duration_ms: self.record.duration_ms,
        });
        if self.state.store.record(&self.record).is_err() {
            eprintln!("request_record_persist_failed id={}", self.record.id);
        }
        if status == "success" {
            let _ = self.state.store.set_source_status_if_current(
                &self.source_snapshot,
                "verified",
                None,
            );
        } else if status == "error" {
            let code = error.unwrap_or("UPSTREAM_ERROR");
            let health = if http_status == 401 || http_status == 403 {
                "auth_error"
            } else {
                "error"
            };
            let _ = self.state.store.set_source_status_if_current(
                &self.source_snapshot,
                health,
                Some(code),
            );
        }
        self.finished = true;
    }
}
impl Drop for Journal {
    fn drop(&mut self) {
        if !self.finished {
            self.finish("cancelled", 499, Some("CLIENT_CANCELLED"));
        }
    }
}

async fn execute_attributed(
    state: GatewayContext,
    mut request: CanonicalRequest,
    key_id: Option<String>,
) -> Result<Response, ApiError> {
    validate_request(&request).map_err(|_| ApiError::new(400, "INVALID_CHAT_REQUEST"))?;
    // One shared resolver for both entry protocols: explicit `model@source`,
    // unambiguous direct match, or an explicit alias route. Ambiguity is an
    // error, never an automatic pick.
    let (record, model) = crate::routes::select_source(&state, &request.model)?;
    // Destination, auth and credential must come from one atomic store snapshot.
    let source = record.source.clone();
    if !source.enabled || !source.models.iter().any(|candidate| candidate == &model) {
        return Err(ApiError::new(409, "SOURCE_CHANGED"));
    }
    // Pin the configuration revision the routing decision was made against:
    // a later credential resolution must prove it is still the same config.
    let revision = state
        .store
        .probe_source(&source.id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "SOURCE_NOT_FOUND"))?
        .revision;
    // A source bound to an adapter this build no longer ships must not be
    // forwarded through a different adapter just because one is available.
    request.model = model;
    sources::validate_chat(&state, &source, &request)?;
    let profile = sources::transport_profile(&state, &source)?;
    // A streaming-only upstream cannot answer a single-shot request. Send it a
    // streaming request and aggregate the frames into the non-streaming shape
    // the client asked for; the client's contract does not change.
    let aggregate = !request.stream
        && sources::runnable_plugin(&state, &source.plugin_id, 503)
            .map(|descriptor| descriptor.capabilities.streaming_only)
            .unwrap_or(false);
    let mut upstream_request = request.clone();
    if aggregate {
        upstream_request.stream = true;
    }
    let request_id = new_id("req_");
    let mut journal = Journal {
        state: state.clone(),
        source_snapshot: SourceRecord {
            source: record.source.clone(),
            encrypted_secret: record.encrypted_secret.clone(),
        },
        start: Instant::now(),
        finished: false,
        record: RequestRecord {
            id: request_id.clone(),
            source_id: source.id.clone(),
            model: request.model.clone(),
            key_id: key_id.clone(),
            status: "running".into(),
            status_code: 200,
            error_code: None,
            stream: request.stream,
            ttfb_ms: None,
            duration_ms: 0,
            usage: Usage::default(),
            created_at: now_ms(),
        },
    };
    // At most one authenticated retry, and only for sources backed by a
    // subscription account whose token expired mid-flight: a 401 proves the
    // upstream did not execute the request (no double billing), and nothing
    // has been sent to the client yet (nothing to replay).
    //
    // The credential is re-resolved through `bound_credential`, which fails
    // closed if the source configuration changed while the first attempt was
    // in flight — otherwise a new account's token could be sent to the old
    // destination.
    let mut retried_auth = false;
    let upstream = loop {
        let bound = subscriptions::bound_credential(&state, &source.id, revision).await?;
        match state
            .relay
            .send_with_profile(
                &source,
                &upstream_request,
                bound.secret.as_deref(),
                &profile,
            )
            .await
        {
            Ok(response) => break response,
            Err(error) => {
                let can_retry = !retried_auth
                    && error.code == "upstream_authentication_failed"
                    && bound.account_id.is_some();
                retried_auth = true;
                if !can_retry {
                    journal.finish("error", error.status, Some(&error.code));
                    return Err(ApiError::from(error).request(&request_id));
                }
                // Re-check the configuration before any second attempt: a
                // changed source means the first request's premise is gone.
                let current = state
                    .store
                    .probe_source(&source.id)
                    .map_err(ApiError::storage)?
                    .ok_or_else(|| ApiError::new(409, "SOURCE_CHANGED"))?;
                if current.revision != revision {
                    journal.finish("error", 409, Some("SOURCE_CHANGED"));
                    return Err(ApiError::new(409, "SOURCE_CHANGED").request(&request_id));
                }
                if !subscriptions::refresh_from_401(&state, &source.id).await? {
                    journal.finish("error", error.status, Some(&error.code));
                    return Err(ApiError::from(error).request(&request_id));
                }
            }
        }
    };
    let mime = upstream
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|s| s.to_str().ok())
        .unwrap_or("")
        .to_string();
    // Judge the actual exchange, not the client's original wish: an aggregating
    // source answered with SSE even though the client asked for one response.
    let upstream_is_sse = mime.starts_with("text/event-stream");
    if upstream_request.stream && !upstream_is_sse
        || !upstream_request.stream && !mime.starts_with("application/json")
    {
        journal.finish("error", 502, Some("UNEXPECTED_CONTENT_TYPE"));
        return Err(ApiError::new(502, "UNEXPECTED_CONTENT_TYPE").request(&request_id));
    }
    if aggregate {
        return aggregate_stream(state, journal, upstream, request_id).await;
    }
    if !upstream_request.stream {
        let mut stream = upstream.bytes_stream();
        let mut body = Vec::new();
        loop {
            let next = tokio::time::timeout(Duration::from_secs(60), stream.next()).await;
            match next {
                Ok(Some(Ok(chunk))) => {
                    journal
                        .record
                        .ttfb_ms
                        .get_or_insert(journal.start.elapsed().as_millis() as u64);
                    if body.len() + chunk.len() > BODY_LIMIT {
                        journal.finish("error", 502, Some("RESPONSE_TOO_LARGE"));
                        return Err(ApiError::new(502, "RESPONSE_TOO_LARGE").request(&request_id));
                    }
                    body.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                _ => {
                    journal.finish("error", 502, Some("UPSTREAM_READ_FAILED"));
                    return Err(ApiError::new(502, "UPSTREAM_READ_FAILED").request(&request_id));
                }
            }
        }
        let value: Value = match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(_) => {
                journal.finish("error", 502, Some("INVALID_UPSTREAM_JSON"));
                return Err(ApiError::new(502, "INVALID_UPSTREAM_JSON").request(&request_id));
            }
        };
        if let Err(error) = inspect_chat_completion(&value) {
            journal.finish("error", error.status, Some(&error.code));
            return Err(ApiError::from(error).request(&request_id));
        }
        journal.record.usage = usage_from_openai(&value);
        journal.finish("success", 200, None);
        // Return original bytes, including provider extensions and exact numeric
        // values/formatting; inspection is not a response transformation.
        let mut response = Body::from(body).into_response();
        response
            .headers_mut()
            .insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
        response
            .headers_mut()
            .insert("x-gateway-request-id", request_id.parse().unwrap());
        return Ok(response);
    }
    let (tx, rx) = mpsc::channel::<Result<Bytes, Infallible>>(8);
    tokio::spawn(async move {
        let mut stream = upstream.bytes_stream();
        let mut decoder = SseDecoder::new();
        let mut saw_completion = false;
        loop {
            let next = tokio::select! {
                _ = tx.closed() => {
                    journal.finish("cancelled", 499, Some("CLIENT_CANCELLED"));
                    return;
                },
                next = tokio::time::timeout(Duration::from_secs(60), stream.next()) => next,
            };
            let frames = match next {
                Ok(Some(Ok(chunk))) => {
                    journal
                        .record
                        .ttfb_ms
                        .get_or_insert(journal.start.elapsed().as_millis() as u64);
                    match decoder.push(&chunk) {
                        Ok(frames) => frames,
                        Err(_) => {
                            fail_stream(&tx, &mut journal, "INVALID_SSE").await;
                            return;
                        }
                    }
                }
                Ok(None) => {
                    fail_stream(&tx, &mut journal, "STREAM_TRUNCATED").await;
                    return;
                }
                _ => {
                    fail_stream(&tx, &mut journal, "UPSTREAM_READ_FAILED").await;
                    return;
                }
            };
            for frame in frames {
                if frame == "[DONE]" {
                    if !saw_completion {
                        fail_stream(&tx, &mut journal, "STREAM_TRUNCATED").await;
                        return;
                    }
                    if tx
                        .send(Ok(Bytes::from_static(b"data: [DONE]\n\n")))
                        .await
                        .is_ok()
                    {
                        journal.finish("success", 200, None);
                    }
                    return;
                }
                let value: Value = match serde_json::from_str(&frame) {
                    Ok(value) => value,
                    Err(_) => {
                        fail_stream(&tx, &mut journal, "INVALID_SSE").await;
                        return;
                    }
                };
                if let Err(error) = inspect_chat_json(&value) {
                    fail_stream(&tx, &mut journal, &error.code).await;
                    return;
                }
                saw_completion |=
                    value
                        .get("choices")
                        .and_then(Value::as_array)
                        .is_some_and(|choices| {
                            choices.iter().any(|choice| {
                                choice.get("finish_reason").is_some_and(Value::is_string)
                            })
                        });
                let usage = usage_from_openai(&value);
                if usage.input_tokens.is_some() || usage.output_tokens.is_some() {
                    journal.record.usage = usage;
                }
                if tx
                    .send(Ok(Bytes::from(format!(
                        "data: {}\n\n",
                        frame.replace('\n', "\ndata: ")
                    ))))
                    .await
                    .is_err()
                {
                    return;
                }
            }
        }
    });
    let mut response = Body::from_stream(ReceiverStream::new(rx)).into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, "text/event-stream".parse().unwrap());
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        "no-cache, no-transform".parse().unwrap(),
    );
    response
        .headers_mut()
        .insert("x-accel-buffering", "no".parse().unwrap());
    response
        .headers_mut()
        .insert("x-gateway-request-id", request_id.parse().unwrap());
    Ok(response)
}

async fn fail_stream(
    tx: &mpsc::Sender<Result<Bytes, Infallible>>,
    journal: &mut Journal,
    code: &str,
) {
    journal.finish("error", 502, Some(code));
    let error = json!({"error":{"code":code,"message":code,"request_id":journal.record.id,"retryable":false}});
    let _ = tx.send(Ok(Bytes::from(format!("data: {error}\n\n")))).await;
}

/// Collect a streaming upstream answer into one non-streaming response.
///
/// Used only for sources that declare `streaming_only`: the client asked for a
/// single response (or cannot consume SSE) and the upstream refuses
/// non-streaming requests. Text deltas are concatenated, tool calls are merged
/// by index, the last finish_reason wins, and usage is taken from whichever
/// frame reported it. Anything malformed fails closed instead of returning a
/// partial answer as success.
async fn aggregate_stream(
    state: GatewayContext,
    mut journal: Journal,
    upstream: reqwest::Response,
    request_id: String,
) -> Result<Response, ApiError> {
    let mut stream = upstream.bytes_stream();
    let mut decoder = SseDecoder::new();
    let mut text = String::new();
    let mut tool_calls: Vec<Value> = Vec::new();
    let mut finish_reason: Option<String> = None;
    let mut usage = Usage::default();
    let mut model = String::new();
    let mut id = String::new();
    let mut created = 0u64;
    let mut saw_frame = false;
    loop {
        let next = tokio::time::timeout(Duration::from_secs(60), stream.next()).await;
        let frames = match next {
            Ok(Some(Ok(chunk))) => {
                journal
                    .record
                    .ttfb_ms
                    .get_or_insert(journal.start.elapsed().as_millis() as u64);
                match decoder.push(&chunk) {
                    Ok(frames) => frames,
                    Err(_) => {
                        journal.finish("error", 502, Some("INVALID_SSE"));
                        return Err(ApiError::new(502, "INVALID_SSE").request(&request_id));
                    }
                }
            }
            Ok(None) => break,
            _ => {
                journal.finish("error", 502, Some("UPSTREAM_READ_FAILED"));
                return Err(ApiError::new(502, "UPSTREAM_READ_FAILED").request(&request_id));
            }
        };
        for frame in frames {
            if frame == "[DONE]" {
                continue;
            }
            let Ok(value) = serde_json::from_str::<Value>(&frame) else {
                journal.finish("error", 502, Some("INVALID_SSE"));
                return Err(ApiError::new(502, "INVALID_SSE").request(&request_id));
            };
            if let Err(error) = inspect_chat_json(&value) {
                journal.finish("error", error.status, Some(&error.code));
                return Err(ApiError::from(error).request(&request_id));
            }
            saw_frame = true;
            if let Some(v) = value.get("model").and_then(Value::as_str) {
                if model.is_empty() {
                    model = v.to_owned();
                }
            }
            if let Some(v) = value.get("id").and_then(Value::as_str) {
                if id.is_empty() {
                    id = v.to_owned();
                }
            }
            if let Some(v) = value.get("created").and_then(Value::as_u64) {
                created = v;
            }
            let frame_usage = usage_from_openai(&value);
            if frame_usage.input_tokens.is_some() || frame_usage.output_tokens.is_some() {
                usage = frame_usage;
            }
            let Some(choices) = value.get("choices").and_then(Value::as_array) else {
                continue;
            };
            for choice in choices {
                if let Some(delta) = choice.get("delta") {
                    if let Some(part) = delta.get("content").and_then(Value::as_str) {
                        text.push_str(part);
                    }
                    if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
                        for call in calls {
                            let index = call
                                .get("index")
                                .and_then(Value::as_u64)
                                .unwrap_or(tool_calls.len() as u64)
                                as usize;
                            if tool_calls.len() <= index {
                                tool_calls.resize(index + 1, Value::Null);
                            }
                            merge_tool_call(&mut tool_calls[index], call);
                        }
                    }
                }
                if let Some(reason) = choice
                    .get("finish_reason")
                    .and_then(Value::as_str)
                    .filter(|r| !r.is_empty())
                {
                    finish_reason = Some(reason.to_owned());
                }
            }
        }
    }
    if !saw_frame {
        journal.finish("error", 502, Some("STREAM_TRUNCATED"));
        return Err(ApiError::new(502, "STREAM_TRUNCATED").request(&request_id));
    }
    let calls: Vec<Value> = tool_calls
        .into_iter()
        .filter(|call| !call.is_null())
        .collect();
    let message = if calls.is_empty() {
        json!({"role": "assistant", "content": text})
    } else {
        json!({"role": "assistant", "content": if text.is_empty() { Value::Null } else { Value::String(text) }, "tool_calls": calls})
    };
    let payload = json!({
        "id": if id.is_empty() { format!("chatcmpl-{}", &request_id[4..]) } else { id },
        "object": "chat.completion",
        "created": created,
        "model": if model.is_empty() { journal.record.model.clone() } else { model },
        "choices": [{
            "index": 0,
            "message": message,
            "finish_reason": finish_reason.unwrap_or_else(|| "stop".into()),
        }],
        "usage": if usage.input_tokens.is_some() || usage.output_tokens.is_some() {
            json!({"prompt_tokens": usage.input_tokens, "completion_tokens": usage.output_tokens, "total_tokens": usage.total_tokens})
        } else {
            Value::Null
        },
    });
    journal.record.usage = usage;
    journal.finish("success", 200, None);
    let mut response = Body::from(
        serde_json::to_vec(&payload)
            .map_err(|_| ApiError::new(500, "PROTOCOL_ENCODE_FAILED").request(&request_id))?,
    )
    .into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
    response
        .headers_mut()
        .insert("x-gateway-request-id", request_id.parse().unwrap());
    let _ = state;
    Ok(response)
}

/// Merge one streaming tool-call delta into an accumulating call.
fn merge_tool_call(slot: &mut Value, delta: &Value) {
    if slot.is_null() {
        *slot = json!({"type": "function", "function": {"name": "", "arguments": ""}});
    }
    if let Some(id) = delta.get("id").and_then(Value::as_str) {
        if !id.is_empty() {
            slot["id"] = json!(id);
        }
    }
    if let Some(kind) = delta.get("type").and_then(Value::as_str) {
        if !kind.is_empty() {
            slot["type"] = json!(kind);
        }
    }
    if let Some(function) = delta.get("function") {
        if let Some(name) = function.get("name").and_then(Value::as_str) {
            if !name.is_empty() {
                slot["function"]["name"] = json!(name);
            }
        }
        if let Some(args) = function.get("arguments").and_then(Value::as_str) {
            if !args.is_empty() {
                let existing = slot["function"]["arguments"].as_str().unwrap_or("");
                slot["function"]["arguments"] = json!(format!("{existing}{args}"));
            }
        }
    }
}
