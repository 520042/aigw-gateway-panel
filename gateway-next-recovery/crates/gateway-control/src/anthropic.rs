//! Anthropic Messages entry protocol (`POST /v1/messages`).
//!
//! One conversion pair, explicitly scoped: an Anthropic-shaped client request
//! is translated to the canonical request, forwarded over the same guarded
//! transport, plugin profile and subscription-aware credential resolution as
//! every other call, and the OpenAI-shaped upstream answer is translated back
//! (JSON body and SSE events). Unsupported client fields are rejected with a
//! clear error instead of being silently dropped. The gateway never executes
//! tools; it transports definitions and results unchanged.
use crate::aggregate::{
    AggregateError, Aggregated, StreamAggregator, INVALID_SSE, STREAM_TRUNCATED,
};
use crate::{adjust, sources, subscriptions, ApiError, GatewayContext};
use axum::{
    body::Body,
    extract::{FromRequest, State},
    http::header,
    response::{IntoResponse, Response},
    Json,
};
use bytes::Bytes;
use futures_util::StreamExt;
use gateway_domain::{
    new_id, now_ms, CanonicalRequest, ChatMessage, FunctionCall, FunctionDefinition,
    MessageContent, NamedToolChoice, RequestRecord, ToolCall, ToolChoice, ToolChoiceMode,
    ToolDefinition, ToolType, Usage,
};
use gateway_relay::{inspect_chat_completion, inspect_chat_json, validate_request, SseDecoder};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::{convert::Infallible, time::Instant};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

const BODY_LIMIT: usize = 8 * 1024 * 1024;
const READ_TIMEOUT_SECS: u64 = 60;

pub async fn messages(
    State(state): State<GatewayContext>,
    request: axum::extract::Request,
) -> Result<Response, ApiError> {
    let key_id = request
        .extensions()
        .get::<crate::attribution::ClientIdentity>()
        .map(|identity| identity.key_id.clone());
    let started = Instant::now();
    let request_id = new_id("req_");
    let Json(raw) = Json::<Value>::from_request(request, &state)
        .await
        .map_err(|_| {
            // A rejected body still happened: record it, so the console's request
            // list accounts for every call this entry point received.
            emit_entry_rejection(
                &state,
                &request_id,
                &started,
                key_id.as_deref(),
                400,
                "INVALID_CHAT_REQUEST",
            );
            ApiError::new(400, "INVALID_CHAT_REQUEST").request(&request_id)
        })?;
    let call: AnthropicCall = serde_json::from_value(raw).map_err(|_| {
        emit_entry_rejection(
            &state,
            &request_id,
            &started,
            key_id.as_deref(),
            400,
            "UNSUPPORTED_PROTOCOL_FIELD",
        );
        ApiError::new(400, "UNSUPPORTED_PROTOCOL_FIELD").request(&request_id)
    })?;
    let canonical = call.to_canonical().map_err(|error| {
        emit_entry_rejection(
            &state,
            &request_id,
            &started,
            key_id.as_deref(),
            error.status,
            &error.body.error.code,
        );
        error.request(&request_id)
    })?;
    // The client-visible model name never carries the routing suffix.
    let model = canonical
        .model
        .split('@')
        .next()
        .unwrap_or(&canonical.model)
        .to_owned();
    let stream = canonical.stream;
    let answer = forward(state.clone(), canonical, key_id, request_id).await?;
    // The response shape follows the CLIENT's request, not the upstream's: a
    // streaming-only source answers SSE, and a client that asked for one
    // message must still receive one JSON message.
    if stream {
        translate_stream(state, answer, &model).await
    } else {
        translate_blocking(state, answer, &model).await
    }
}

/// Status carried either as a bare code or as the `ApiError` type.
trait IntoStatus {
    fn into_status(self) -> u16;
}

impl IntoStatus for u16 {
    fn into_status(self) -> u16 {
        self
    }
}

impl IntoStatus for axum::http::StatusCode {
    fn into_status(self) -> u16 {
        self.as_u16()
    }
}

/// Record a request this entry point refused before any upstream attempt.
///
/// Routing, validation and credential failures happen before `forward` owns a
/// record, so without this the most confusing failures (which model? which
/// source? which key?) would leave no trace in the request list or the log.
fn emit_entry_rejection<U: IntoStatus>(
    state: &GatewayContext,
    request_id: &str,
    started: &Instant,
    key_id: Option<&str>,
    http: U,
    code: &str,
) {
    let http = http.into_status();
    let record = RequestRecord {
        id: request_id.to_owned(),
        source_id: String::new(),
        model: String::new(),
        stream: false,
        status: if http == 499 { "cancelled" } else { "error" }.into(),
        status_code: http,
        error_code: Some(code.to_owned()),
        duration_ms: started.elapsed().as_millis() as u64,
        ttfb_ms: None,
        usage: Usage::default(),
        key_id: key_id.map(str::to_owned),
        created_at: now_ms(),
    };
    if let Err(error) = state.store.record(&record) {
        eprintln!("request_record_persist_failed id={request_id} error={error}");
    }
    crate::reqlog::emit(&crate::reqlog::RequestLog {
        request_id,
        route: "/v1/messages",
        method: "POST",
        status: http,
        error_code: Some(code),
        key_id,
        source_id: None,
        model: None,
        stream: None,
        duration_ms: record.duration_ms,
    });
}

// ----------------------------------------------------------------- request --
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AnthropicCall {
    model: String,
    messages: Vec<AnthropicMessage>,
    #[serde(default)]
    system: Option<AnthropicContent>,
    max_tokens: u64,
    #[serde(default)]
    stream: bool,
    #[serde(default)]
    temperature: Option<f32>,
    #[serde(default)]
    tools: Option<Vec<AnthropicTool>>,
    #[serde(default)]
    tool_choice: Option<AnthropicToolChoice>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AnthropicMessage {
    role: String,
    content: AnthropicContent,
}

/// Anthropic content is either a plain string or a block list.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum AnthropicContent {
    Text(String),
    Blocks(Vec<AnthropicBlock>),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AnthropicBlock {
    #[serde(default)]
    r#type: String,
    // text block
    #[serde(default)]
    text: Option<String>,
    // tool_use block
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    input: Option<Value>,
    // tool_result block
    #[serde(default)]
    tool_use_id: Option<String>,
    #[serde(default)]
    content: Option<AnthropicContent>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AnthropicTool {
    name: String,
    #[serde(default)]
    description: Option<String>,
    input_schema: Value,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AnthropicToolChoice {
    #[serde(default)]
    r#type: String,
    #[serde(default)]
    name: Option<String>,
}

fn unsupported(_field: &'static str) -> ApiError {
    // The stable public code stays fixed; the offending field is intentionally
    // not echoed back (it may contain caller-controlled text).
    ApiError::new(400, "UNSUPPORTED_PROTOCOL_FIELD")
}

fn content_text(content: &AnthropicContent) -> Result<String, ApiError> {
    match content {
        AnthropicContent::Text(text) => Ok(text.clone()),
        AnthropicContent::Blocks(blocks) => {
            let mut text = String::new();
            for block in blocks {
                if block.r#type != "text" {
                    return Err(unsupported("content block type"));
                }
                text.push_str(block.text.as_deref().unwrap_or_default());
            }
            Ok(text)
        }
    }
}

fn text_message(role: &str, text: String) -> ChatMessage {
    ChatMessage {
        role: role.into(),
        content: text.into(),
        ..Default::default()
    }
}

fn schema_parameters(schema: &Value) -> Result<Option<Map<String, Value>>, ApiError> {
    match schema {
        Value::Null => Ok(None),
        Value::Object(map) => Ok(Some(map.clone())),
        _ => Err(unsupported("tools.input_schema")),
    }
}

impl AnthropicCall {
    fn to_canonical(&self) -> Result<CanonicalRequest, ApiError> {
        let mut messages: Vec<ChatMessage> = Vec::new();
        if let Some(system) = &self.system {
            let text = content_text(system)?;
            if !text.is_empty() {
                messages.push(text_message("system", text));
            }
        }
        for message in &self.messages {
            match message.role.as_str() {
                "user" => push_user_blocks(&mut messages, &message.content)?,
                "assistant" => push_assistant_blocks(&mut messages, &message.content)?,
                _ => return Err(unsupported("messages.role")),
            }
        }
        let tools = self
            .tools
            .as_ref()
            .map(|tools| {
                tools
                    .iter()
                    .map(|tool| {
                        Ok::<ToolDefinition, ApiError>(ToolDefinition {
                            r#type: ToolType::Function,
                            function: FunctionDefinition {
                                name: tool.name.clone(),
                                description: tool.description.clone(),
                                parameters: schema_parameters(&tool.input_schema)?,
                                strict: None,
                            },
                        })
                    })
                    .collect::<Result<Vec<_>, ApiError>>()
            })
            .transpose()?;
        let tool_choice = match &self.tool_choice {
            None => None,
            Some(choice) => match choice.r#type.as_str() {
                "auto" => Some(ToolChoice::Mode(ToolChoiceMode::Auto)),
                "any" => Some(ToolChoice::Mode(ToolChoiceMode::Required)),
                "tool" => Some(ToolChoice::Named(NamedToolChoice {
                    r#type: ToolType::Function,
                    function: gateway_domain::FunctionName {
                        name: choice
                            .name
                            .clone()
                            .ok_or_else(|| unsupported("tool_choice.name"))?,
                    },
                })),
                _ => return Err(unsupported("tool_choice.type")),
            },
        };
        // The explicit `model@source` suffix is kept: routing is a gateway
        // concern resolved later by the shared select_source, identically to
        // the native OpenAI entry. Stripping it here would silently drop the
        // caller's explicit source choice.
        Ok(CanonicalRequest {
            model: self.model.clone(),
            messages,
            stream: self.stream,
            max_tokens: Some(self.max_tokens.clamp(1, u32::MAX as u64) as u32),
            temperature: self.temperature,
            tools,
            tool_choice,
        })
    }
}

fn push_user_blocks(
    messages: &mut Vec<ChatMessage>,
    content: &AnthropicContent,
) -> Result<(), ApiError> {
    match content {
        AnthropicContent::Text(text) => {
            messages.push(text_message("user", text.clone()));
            Ok(())
        }
        AnthropicContent::Blocks(blocks) => {
            for block in blocks {
                match block.r#type.as_str() {
                    "text" => {
                        messages.push(text_message("user", block.text.clone().unwrap_or_default()));
                    }
                    "tool_result" => {
                        let tool_use_id = block
                            .tool_use_id
                            .clone()
                            .ok_or_else(|| unsupported("tool_result.tool_use_id"))?;
                        let text = match &block.content {
                            None => String::new(),
                            Some(content) => content_text(content)?,
                        };
                        messages.push(ChatMessage {
                            role: "tool".into(),
                            content: text.into(),
                            tool_call_id: Some(tool_use_id),
                            ..Default::default()
                        });
                    }
                    _ => return Err(unsupported("user content block type")),
                }
            }
            Ok(())
        }
    }
}

fn push_assistant_blocks(
    messages: &mut Vec<ChatMessage>,
    content: &AnthropicContent,
) -> Result<(), ApiError> {
    match content {
        AnthropicContent::Text(text) => {
            messages.push(text_message("assistant", text.clone()));
            Ok(())
        }
        AnthropicContent::Blocks(blocks) => {
            let mut tool_calls: Vec<ToolCall> = Vec::new();
            let mut text = String::new();
            for block in blocks {
                match block.r#type.as_str() {
                    "text" => text.push_str(block.text.as_deref().unwrap_or_default()),
                    "tool_use" => {
                        let input = block.input.clone().unwrap_or(Value::Null);
                        let arguments = serde_json::to_string(&input)
                            .map_err(|_| unsupported("tool_use.input"))?;
                        tool_calls.push(ToolCall {
                            id: block.id.clone().ok_or_else(|| unsupported("tool_use.id"))?,
                            r#type: ToolType::Function,
                            function: FunctionCall {
                                name: block
                                    .name
                                    .clone()
                                    .ok_or_else(|| unsupported("tool_use.name"))?,
                                arguments,
                            },
                        });
                    }
                    _ => return Err(unsupported("assistant content block type")),
                }
            }
            let message = ChatMessage {
                role: "assistant".into(),
                content: if text.is_empty() {
                    if tool_calls.is_empty() {
                        return Err(unsupported("assistant content"));
                    }
                    MessageContent::Absent
                } else {
                    text.into()
                },
                tool_calls: if tool_calls.is_empty() {
                    None
                } else {
                    Some(tool_calls)
                },
                ..Default::default()
            };
            messages.push(message);
            Ok(())
        }
    }
}

// ---------------------------------------------------------------- upstream --
struct UpstreamAnswer {
    response: reqwest::Response,
    /// True when the upstream answered with SSE (either because the client
    /// asked for a stream, or because the source is streaming-only).
    upstream_streamed: bool,
    request_id: String,
    source_id: String,
    model: String,
    key_id: Option<String>,
    started: Instant,
}

async fn forward(
    state: GatewayContext,
    mut request: CanonicalRequest,
    key_id: Option<String>,
    request_id: String,
) -> Result<UpstreamAnswer, ApiError> {
    let started = Instant::now();
    // Validation, routing and source checks happen before any upstream call. A
    // failure here is still a request the client made, so each one is recorded
    // instead of vanishing.
    if validate_request(&request).is_err() {
        emit_entry_rejection(
            &state,
            &request_id,
            &started,
            key_id.as_deref(),
            400,
            "INVALID_CHAT_REQUEST",
        );
        return Err(ApiError::new(400, "INVALID_CHAT_REQUEST").request(&request_id));
    }
    let (record, model) = match crate::routes::select_source(&state, &request.model) {
        Ok(selected) => selected,
        Err(error) => {
            emit_entry_rejection(
                &state,
                &request_id,
                &started,
                key_id.as_deref(),
                error.status,
                &error.body.error.code,
            );
            return Err(error.request(&request_id));
        }
    };
    let source = record.source.clone();
    if !source.enabled || !source.models.iter().any(|candidate| candidate == &model) {
        emit_entry_rejection(
            &state,
            &request_id,
            &started,
            key_id.as_deref(),
            409,
            "SOURCE_CHANGED",
        );
        return Err(ApiError::new(409, "SOURCE_CHANGED").request(&request_id));
    }
    request.model = model;
    // Pin the configuration revision this routing decision was made against.
    //
    // The OpenAI entry has done this since the credential-snapshot fix; this
    // entry kept calling `resolve_credential`, which re-reads the current binding
    // on every attempt. That divergence had a concrete failure: a request waiting
    // out a 401 could have its source re-pointed and rebound to a different
    // account, and the retry would then send the *new* account's token to the
    // *old* destination. It also meant the two entrypoints disagreed about
    // account pools, cooldowns and per-source request adjustments.
    let revision = state
        .store
        .probe_source(&source.id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "SOURCE_NOT_FOUND"))?
        .revision;
    if let Err(error) = sources::validate_chat(&state, &source, &request) {
        emit_entry_rejection(
            &state,
            &request_id,
            &started,
            key_id.as_deref(),
            error.status,
            &error.body.error.code,
        );
        return Err(error.request(&request_id));
    }
    let profile = match sources::transport_profile(&state, &source) {
        Ok(profile) => profile,
        Err(error) => {
            emit_entry_rejection(
                &state,
                &request_id,
                &started,
                key_id.as_deref(),
                error.status,
                &error.body.error.code,
            );
            return Err(error.request(&request_id));
        }
    };
    // A streaming-only upstream cannot answer a single-shot request. Ask it for
    // a stream and let the Anthropic translator aggregate the frames.
    let streaming_only = sources::runnable_plugin(&state, &source.plugin_id, 503)
        .map(|descriptor| descriptor.capabilities.streaming_only)
        .unwrap_or(false);
    let mut upstream_request = request.clone();
    if streaming_only {
        upstream_request.stream = true;
    }
    let mut retried_auth = false;
    // Per-source request adjustments, read once. They are configuration, so a
    // change mid-request would be a revision change and is caught above.
    let adjustments = adjust::rules_for(&state, &source.id);
    let response = loop {
        // The same snapshot-bound resolution the OpenAI entry uses: it picks from
        // the source's account pool, skips cooling accounts, and fails closed with
        // SOURCE_CHANGED if the source was reconfigured while this request was in
        // flight. `resolve_credential` re-read the live binding instead, which is
        // how a retry could carry a new account's token to the old destination.
        let bound = match subscriptions::bound_credential(&state, &source.id, revision).await {
            Ok(bound) => bound,
            Err(error) => {
                emit_entry_rejection(
                    &state,
                    &request_id,
                    &started,
                    key_id.as_deref(),
                    error.status,
                    &error.body.error.code,
                );
                return Err(error.request(&request_id));
            }
        };
        let mut attempt_adjusted: Vec<adjust::Applied> = Vec::new();
        match state
            .relay
            .send_with_profile_and_body(
                &source,
                &upstream_request,
                bound.secret.as_deref(),
                &profile,
                |body| {
                    attempt_adjusted = adjust::apply(body, &adjustments);
                },
            )
            .await
        {
            Ok(response) => {
                // One line per request that was actually modified; silent
                // rewriting would make a source impossible to explain later.
                if !attempt_adjusted.is_empty() {
                    let fields: Vec<&str> = attempt_adjusted
                        .iter()
                        .map(|applied| applied.field.as_str())
                        .collect();
                    eprintln!(
                        "request_adjusted request_id={} source={} fields={}",
                        request_id,
                        source.id,
                        fields.join(",")
                    );
                }
                break response;
            }
            Err(error) => {
                let can_retry = !retried_auth
                    && error.code == "upstream_authentication_failed"
                    && state
                        .store
                        .subscription_for_source(&source.id)
                        .map_err(ApiError::storage)?
                        .is_some();
                retried_auth = true;
                if !can_retry {
                    record_failure(
                        &state,
                        &request_id,
                        &source.id,
                        &request.model,
                        request.stream,
                        key_id.as_deref(),
                        error.status,
                        &error.code,
                        &started,
                    );
                    return Err(ApiError::from(error).request(&request_id));
                }
                if !subscriptions::refresh_from_401(&state, &source.id).await? {
                    record_failure(
                        &state,
                        &request_id,
                        &source.id,
                        &request.model,
                        request.stream,
                        key_id.as_deref(),
                        error.status,
                        &error.code,
                        &started,
                    );
                    return Err(ApiError::from(error).request(&request_id));
                }
            }
        }
    };
    Ok(UpstreamAnswer {
        response,
        upstream_streamed: upstream_request.stream,
        request_id,
        source_id: source.id,
        model: request.model,
        key_id,
        started,
    })
}

#[allow(clippy::too_many_arguments)]
fn record(
    state: &GatewayContext,
    request_id: &str,
    source_id: &str,
    model: &str,
    stream: bool,
    key_id: Option<&str>,
    status: &str,
    http: u16,
    error: Option<&str>,
    started: &Instant,
    usage: Usage,
    ttfb_ms: Option<u64>,
) {
    let record = RequestRecord {
        id: request_id.to_owned(),
        source_id: source_id.to_owned(),
        model: model.to_owned(),
        key_id: key_id.map(str::to_owned),
        status: status.into(),
        status_code: http,
        error_code: error.map(str::to_owned),
        stream,
        ttfb_ms,
        duration_ms: started.elapsed().as_millis() as u64,
        usage,
        created_at: now_ms(),
    };
    state.metrics.record_request(status);
    // Same structured line as the native entry: one per completed call, with
    // the request id the client saw and no prompt/credential content.
    crate::reqlog::emit(&crate::reqlog::RequestLog {
        request_id,
        route: "/v1/messages",
        method: "POST",
        status: http,
        error_code: error,
        key_id,
        source_id: Some(source_id),
        model: Some(model),
        stream: Some(stream),
        duration_ms: record.duration_ms,
    });
    if state.store.record(&record).is_err() {
        eprintln!("request_record_persist_failed id={request_id}");
    }
}

#[allow(clippy::too_many_arguments)]
fn record_failure(
    state: &GatewayContext,
    request_id: &str,
    source_id: &str,
    model: &str,
    stream: bool,
    key_id: Option<&str>,
    http: u16,
    code: &str,
    started: &Instant,
) {
    record(
        state,
        request_id,
        source_id,
        model,
        stream,
        key_id,
        "error",
        http,
        Some(code),
        started,
        Usage::default(),
        None,
    );
}

// ---------------------------------------------------------------- response --
fn stop_reason_from(finish_reason: Option<&str>) -> &'static str {
    match finish_reason {
        Some("length") => "max_tokens",
        Some("tool_calls") => "tool_use",
        _ => "end_turn",
    }
}

fn to_anthropic_content(message: &Value) -> (Vec<Value>, &'static str) {
    let mut blocks = Vec::new();
    if let Some(text) = message.get("content").and_then(Value::as_str) {
        if !text.is_empty() {
            blocks.push(json!({"type": "text", "text": text}));
        }
    }
    if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
        for call in calls {
            let arguments = call
                .pointer("/function/arguments")
                .and_then(Value::as_str)
                .unwrap_or("{}");
            let input: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
            blocks.push(json!({
                "type": "tool_use",
                "id": call.get("id").cloned().unwrap_or(Value::Null),
                "name": call.pointer("/function/name").cloned().unwrap_or(Value::Null),
                "input": input,
            }));
        }
    }
    if blocks.is_empty() {
        blocks.push(json!({"type": "text", "text": ""}));
    }
    let stop = if message.get("tool_calls").is_some() {
        "tool_use"
    } else {
        "end_turn"
    };
    (blocks, stop)
}

fn usage_from(value: &Value) -> (Option<u64>, Option<u64>) {
    let usage = value.get("usage");
    // Missing counters stay unknown (None) instead of being invented as 0.
    (
        usage
            .and_then(|u| u.get("prompt_tokens"))
            .and_then(Value::as_u64),
        usage
            .and_then(|u| u.get("completion_tokens"))
            .and_then(Value::as_u64),
    )
}

async fn translate_blocking(
    state: GatewayContext,
    answer: UpstreamAnswer,
    model: &str,
) -> Result<Response, ApiError> {
    let UpstreamAnswer {
        response,
        upstream_streamed,
        request_id,
        source_id,
        model: upstream_model,
        key_id,
        started,
    } = answer;
    let mime = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    // A streaming-only source answers SSE even when the caller wants a single
    // message; aggregate the frames instead of rejecting the content type.
    if mime.starts_with("text/event-stream") {
        return translate_streaming_as_blocking(
            state,
            UpstreamAnswer {
                response,
                upstream_streamed,
                request_id,
                source_id,
                model: upstream_model,
                key_id,
                started,
            },
            model,
        )
        .await;
    }
    if !mime.starts_with("application/json") {
        record_failure(
            &state,
            &request_id,
            &source_id,
            &upstream_model,
            false,
            key_id.as_deref(),
            502,
            "UNEXPECTED_CONTENT_TYPE",
            &started,
        );
        return Err(ApiError::new(502, "UNEXPECTED_CONTENT_TYPE").request(&request_id));
    }
    let body = match read_bounded(response, &request_id).await {
        Ok(body) => body,
        Err(error) => {
            let code = error.body.error.code.clone();
            record_failure(
                &state,
                &request_id,
                &source_id,
                &upstream_model,
                false,
                key_id.as_deref(),
                502,
                &code,
                &started,
            );
            return Err(error);
        }
    };
    let value: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(_) => {
            record_failure(
                &state,
                &request_id,
                &source_id,
                &upstream_model,
                false,
                key_id.as_deref(),
                502,
                "INVALID_UPSTREAM_JSON",
                &started,
            );
            return Err(ApiError::new(502, "INVALID_UPSTREAM_JSON").request(&request_id));
        }
    };
    if let Err(error) = inspect_chat_completion(&value) {
        record_failure(
            &state,
            &request_id,
            &source_id,
            &upstream_model,
            false,
            key_id.as_deref(),
            error.status,
            &error.code,
            &started,
        );
        return Err(ApiError::from(error).request(&request_id));
    }
    let (input_tokens, output_tokens) = usage_from(&value);
    record(
        &state,
        &request_id,
        &source_id,
        &upstream_model,
        false,
        key_id.as_deref(),
        "success",
        200,
        None,
        &started,
        Usage {
            input_tokens,
            output_tokens,
            total_tokens: None,
        },
        None,
    );
    let choice = value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first())
        .cloned()
        .unwrap_or(Value::Null);
    let finish_reason = choice.get("finish_reason").and_then(Value::as_str);
    let message = choice.get("message").cloned().unwrap_or(Value::Null);
    let (content_blocks, _) = to_anthropic_content(&message);
    let stop_reason = if message.get("tool_calls").is_some() {
        "tool_use"
    } else {
        stop_reason_from(finish_reason)
    };
    let payload = json!({
        "id": format!("msg_{}", request_id.trim_start_matches("req_")),
        "type": "message",
        "role": "assistant",
        "model": model,
        "content": content_blocks,
        "stop_reason": stop_reason,
        "stop_sequence": Value::Null,
        "usage": {"input_tokens": input_tokens, "output_tokens": output_tokens},
    });
    let mut response = match serde_json::to_vec(&payload) {
        Ok(bytes) => Body::from(bytes).into_response(),
        Err(_) => return Err(ApiError::new(500, "PROTOCOL_ENCODE_FAILED").request(&request_id)),
    };
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
    response
        .headers_mut()
        .insert("x-gateway-request-id", request_id.parse().unwrap());
    Ok(response)
}

async fn read_bounded(response: reqwest::Response, request_id: &str) -> Result<Vec<u8>, ApiError> {
    let mut stream = response.bytes_stream();
    let mut body = Vec::new();
    loop {
        let next = tokio::time::timeout(
            std::time::Duration::from_secs(READ_TIMEOUT_SECS),
            stream.next(),
        )
        .await;
        match next {
            Ok(Some(Ok(chunk))) => {
                if body.len() + chunk.len() > BODY_LIMIT {
                    return Err(ApiError::new(502, "RESPONSE_TOO_LARGE").request(request_id));
                }
                body.extend_from_slice(&chunk);
            }
            Ok(None) => return Ok(body),
            _ => return Err(ApiError::new(502, "UPSTREAM_READ_FAILED").request(request_id)),
        }
    }
}

/// Aggregate an SSE upstream answer into one Anthropic message.
///
/// Needed for streaming-only sources answering a caller that asked for a single
/// message: text deltas are concatenated, tool calls merged by index, the last
/// finish reason wins, and usage is taken from whichever frame reported it.
async fn translate_streaming_as_blocking(
    state: GatewayContext,
    answer: UpstreamAnswer,
    model: &str,
) -> Result<Response, ApiError> {
    let UpstreamAnswer {
        response,
        upstream_streamed: _,
        request_id,
        source_id,
        model: upstream_model,
        key_id,
        started,
    } = answer;
    let mut stream = response.bytes_stream();
    let mut decoder = SseDecoder::new();
    let mut aggregator = StreamAggregator::new();
    let read_error: Option<AggregateError> = loop {
        let next = tokio::time::timeout(
            std::time::Duration::from_secs(READ_TIMEOUT_SECS),
            stream.next(),
        )
        .await;
        let frames = match next {
            Ok(Some(Ok(chunk))) => match decoder.push(&chunk) {
                Ok(frames) => frames,
                Err(_) => break Some(INVALID_SSE),
            },
            // End of body: flush, then let the aggregator judge completeness.
            Ok(None) => {
                match decoder.finish() {
                    Ok(frames) => {
                        if let Some(error) = push_frames(&mut aggregator, &frames) {
                            break Some(error);
                        }
                    }
                    Err(_) => break Some(STREAM_TRUNCATED),
                }
                break None;
            }
            _ => {
                record_failure(
                    &state,
                    &request_id,
                    &source_id,
                    &upstream_model,
                    false,
                    key_id.as_deref(),
                    502,
                    "UPSTREAM_READ_FAILED",
                    &started,
                );
                return Err(ApiError::new(502, "UPSTREAM_READ_FAILED").request(&request_id));
            }
        };
        if let Some(error) = push_frames(&mut aggregator, &frames) {
            break Some(error);
        }
    };
    if let Some(error) = read_error {
        record_failure(
            &state,
            &request_id,
            &source_id,
            &upstream_model,
            false,
            key_id.as_deref(),
            502,
            error.0,
            &started,
        );
        return Err(ApiError::new(502, error.0).request(&request_id));
    }
    let answer = match aggregator.finish() {
        Ok(answer) => answer,
        Err(error) => {
            record_failure(
                &state,
                &request_id,
                &source_id,
                &upstream_model,
                false,
                key_id.as_deref(),
                502,
                error.0,
                &started,
            );
            return Err(ApiError::new(502, error.0).request(&request_id));
        }
    };
    let Aggregated {
        text,
        tool_calls,
        finish_reason,
        usage,
        ..
    } = answer;
    let mut blocks = Vec::new();
    if !text.is_empty() {
        blocks.push(json!({"type": "text", "text": text}));
    }
    // The aggregator already proved each call has an id, a name and parseable
    // arguments, so the translation cannot emit a half-built block.
    for call in tool_calls {
        let arguments = call
            .pointer("/function/arguments")
            .and_then(Value::as_str)
            .unwrap_or("{}");
        let input: Value = serde_json::from_str(arguments).unwrap_or_else(|_| json!({}));
        blocks.push(json!({
            "type": "tool_use",
            "id": call.get("id").cloned().unwrap_or(Value::Null),
            "name": call.pointer("/function/name").cloned().unwrap_or(Value::Null),
            "input": input,
        }));
    }
    if blocks.is_empty() {
        blocks.push(json!({"type": "text", "text": ""}));
    }
    let stop_reason = stop_reason_from(Some(finish_reason.as_str()));
    record(
        &state,
        &request_id,
        &source_id,
        &upstream_model,
        false,
        key_id.as_deref(),
        "success",
        200,
        None,
        &started,
        usage,
        None,
    );
    let payload = json!({
        "id": format!("msg_{}", request_id.trim_start_matches("req_")),
        "type": "message",
        "role": "assistant",
        "model": model,
        "content": blocks,
        "stop_reason": stop_reason,
        "stop_sequence": Value::Null,
        "usage": {
            "input_tokens": usage.input_tokens,
            "output_tokens": usage.output_tokens,
        },
    });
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
    Ok(response)
}

/// Feed already-decoded frames to the aggregator, stopping at the first refusal.
fn push_frames(aggregator: &mut StreamAggregator, frames: &[String]) -> Option<AggregateError> {
    for frame in frames {
        if let Err(error) = aggregator.push(frame) {
            return Some(error);
        }
    }
    None
}

async fn translate_stream(
    state: GatewayContext,
    answer: UpstreamAnswer,
    model: &str,
) -> Result<Response, ApiError> {
    let UpstreamAnswer {
        response,
        upstream_streamed: _,
        request_id,
        source_id,
        model: upstream_model,
        key_id,
        started,
    } = answer;
    let mime = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    if !mime.starts_with("text/event-stream") {
        record_failure(
            &state,
            &request_id,
            &source_id,
            &upstream_model,
            true,
            key_id.as_deref(),
            502,
            "UNEXPECTED_CONTENT_TYPE",
            &started,
        );
        return Err(ApiError::new(502, "UNEXPECTED_CONTENT_TYPE").request(&request_id));
    }
    let (tx, rx) = mpsc::channel::<Result<Bytes, Infallible>>(8);
    let model = model.to_owned();
    let request_id_for_task = request_id.clone();
    tokio::spawn(async move {
        let request_id = request_id_for_task;
        let mut stream = response.bytes_stream();
        let mut decoder = SseDecoder::new();
        let mut saw_completion = false;
        let mut text_open = false;
        // tool call index -> anthropic block index
        let mut tool_blocks: std::collections::BTreeMap<u64, u64> =
            std::collections::BTreeMap::new();
        let mut next_block_index = 1u64;
        // Presence is tracked separately from the value: an upstream that
        // reports 0 is different from one that reports nothing, and only the
        // latter may be persisted as "unknown".
        let mut input_tokens: Option<u64> = None;
        let mut output_tokens: Option<u64> = None;
        let mut stop_reason = "end_turn";
        let mut ttfb: Option<u64> = None;
        let message_id = format!("msg_{}", request_id.trim_start_matches("req_"));
        let _ = tx
            .send(Ok(event(
                "message_start",
                json!({"type": "message_start", "message": {"id": message_id, "type": "message", "role": "assistant", "model": model, "content": [], "stop_reason": Value::Null, "stop_sequence": Value::Null, "usage": {"input_tokens": input_tokens, "output_tokens": output_tokens}}}),
            )))
            .await;
        loop {
            let next = tokio::select! {
                _ = tx.closed() => {
                    record(&state, &request_id, &source_id, &upstream_model, true, key_id.as_deref(), "cancelled", 499, Some("CLIENT_CANCELLED"), &started, Usage::default(), ttfb);
                    return;
                }
                next = tokio::time::timeout(std::time::Duration::from_secs(READ_TIMEOUT_SECS), stream.next()) => next,
            };
            let frames = match next {
                Ok(Some(Ok(chunk))) => match decoder.push(&chunk) {
                    Ok(frames) => frames,
                    Err(_) => {
                        record_failure(
                            &state,
                            &request_id,
                            &source_id,
                            &upstream_model,
                            true,
                            key_id.as_deref(),
                            502,
                            "INVALID_SSE",
                            &started,
                        );
                        emit_error(&tx, "INVALID_SSE").await;
                        return;
                    }
                },
                Ok(None) => {
                    record_failure(
                        &state,
                        &request_id,
                        &source_id,
                        &upstream_model,
                        true,
                        key_id.as_deref(),
                        502,
                        "STREAM_TRUNCATED",
                        &started,
                    );
                    emit_error(&tx, "STREAM_TRUNCATED").await;
                    return;
                }
                _ => {
                    record_failure(
                        &state,
                        &request_id,
                        &source_id,
                        &upstream_model,
                        true,
                        key_id.as_deref(),
                        502,
                        "UPSTREAM_READ_FAILED",
                        &started,
                    );
                    emit_error(&tx, "UPSTREAM_READ_FAILED").await;
                    return;
                }
            };
            if ttfb.is_none() {
                ttfb = Some(started.elapsed().as_millis() as u64);
            }
            for frame in frames {
                if frame == "[DONE]" {
                    // A stream without a real finish reason is truncated: the
                    // client must see an error, never a normal end.
                    if !saw_completion {
                        record_failure(
                            &state,
                            &request_id,
                            &source_id,
                            &upstream_model,
                            true,
                            key_id.as_deref(),
                            502,
                            "STREAM_TRUNCATED",
                            &started,
                        );
                        emit_error(&tx, "STREAM_TRUNCATED").await;
                        return;
                    }
                    if text_open {
                        let _ = tx
                            .send(Ok(event(
                                "content_block_stop",
                                json!({"type": "content_block_stop", "index": 0}),
                            )))
                            .await;
                    }
                    for index in tool_blocks.values() {
                        let _ = tx
                            .send(Ok(event(
                                "content_block_stop",
                                json!({"type": "content_block_stop", "index": index}),
                            )))
                            .await;
                    }
                    // The closing events must actually reach the client: a
                    // send failure means the response was truncated, so this
                    // is logged as a failure instead of a success.
                    let delta_ok = tx
                        .send(Ok(event(
                            "message_delta",
                            json!({"type": "message_delta", "delta": {"stop_reason": stop_reason, "stop_sequence": Value::Null}, "usage": {"input_tokens": input_tokens, "output_tokens": output_tokens}}),
                        )))
                        .await
                        .is_ok();
                    let stop_ok = delta_ok
                        && tx
                            .send(Ok(event("message_stop", json!({"type": "message_stop"}))))
                            .await
                            .is_ok();
                    if !stop_ok {
                        record_failure(
                            &state,
                            &request_id,
                            &source_id,
                            &upstream_model,
                            true,
                            key_id.as_deref(),
                            499,
                            "CLIENT_CLOSED_EARLY",
                            &started,
                        );
                        return;
                    }
                    record(
                        &state,
                        &request_id,
                        &source_id,
                        &upstream_model,
                        true,
                        key_id.as_deref(),
                        "success",
                        200,
                        None,
                        &started,
                        Usage {
                            input_tokens,
                            output_tokens,
                            total_tokens: None,
                        },
                        ttfb,
                    );
                    return;
                }
                let value: Value = match serde_json::from_str(&frame) {
                    Ok(value) => value,
                    Err(_) => {
                        record_failure(
                            &state,
                            &request_id,
                            &source_id,
                            &upstream_model,
                            true,
                            key_id.as_deref(),
                            502,
                            "INVALID_SSE",
                            &started,
                        );
                        emit_error(&tx, "INVALID_SSE").await;
                        return;
                    }
                };
                if let Err(error) = inspect_chat_json(&value) {
                    record_failure(
                        &state,
                        &request_id,
                        &source_id,
                        &upstream_model,
                        true,
                        key_id.as_deref(),
                        error.status,
                        &error.code,
                        &started,
                    );
                    emit_error(&tx, &error.code).await;
                    return;
                }
                if let Some(usage) = value.get("usage") {
                    if let Some(tokens) = usage.get("prompt_tokens").and_then(Value::as_u64) {
                        input_tokens = Some(tokens);
                    }
                    if let Some(tokens) = usage.get("completion_tokens").and_then(Value::as_u64) {
                        output_tokens = Some(tokens);
                    }
                }
                let Some(choice) = value
                    .get("choices")
                    .and_then(Value::as_array)
                    .and_then(|choices| choices.first())
                else {
                    continue;
                };
                if let Some(delta) = choice.get("delta") {
                    if let Some(text) = delta.get("content").and_then(Value::as_str) {
                        if !text.is_empty() {
                            if !text_open {
                                text_open = true;
                                let _ = tx
                                    .send(Ok(event(
                                        "content_block_start",
                                        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
                                    )))
                                    .await;
                            }
                            let _ = tx
                                .send(Ok(event(
                                    "content_block_delta",
                                    json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}}),
                                )))
                                .await;
                        }
                    }
                    if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
                        for call in calls {
                            let index = call.get("index").and_then(Value::as_u64).unwrap_or(0);
                            let block_index = match tool_blocks.get(&index) {
                                Some(block_index) => *block_index,
                                None => {
                                    let block_index = next_block_index;
                                    next_block_index += 1;
                                    let id =
                                        call.get("id").and_then(Value::as_str).unwrap_or_default();
                                    let name = call
                                        .pointer("/function/name")
                                        .and_then(Value::as_str)
                                        .unwrap_or_default();
                                    let payload = json!({"type": "content_block_start", "index": block_index, "content_block": {"type": "tool_use", "id": id, "name": name, "input": {}}});
                                    if tx
                                        .send(Ok(event("content_block_start", payload)))
                                        .await
                                        .is_err()
                                    {
                                        return;
                                    }
                                    tool_blocks.insert(index, block_index);
                                    block_index
                                }
                            };
                            if let Some(arguments) =
                                call.pointer("/function/arguments").and_then(Value::as_str)
                            {
                                if !arguments.is_empty() {
                                    let _ = tx
                                        .send(Ok(event(
                                            "content_block_delta",
                                            json!({"type": "content_block_delta", "index": block_index, "delta": {"type": "input_json_delta", "partial_json": arguments}}),
                                        )))
                                        .await;
                                }
                            }
                        }
                    }
                }
                if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
                    saw_completion = true;
                    stop_reason = stop_reason_from(Some(reason));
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
        .insert("x-gateway-request-id", request_id.parse().unwrap());
    Ok(response)
}

fn event(name: &str, payload: Value) -> Bytes {
    Bytes::from(format!("event: {name}\ndata: {payload}\n\n"))
}

async fn emit_error(tx: &mpsc::Sender<Result<Bytes, Infallible>>, code: &str) {
    let _ = tx
        .send(Ok(event(
            "error",
            json!({"type": "error", "error": {"type": "gateway_error", "code": code}}),
        )))
        .await;
    let _ = tx
        .send(Ok(event("message_stop", json!({"type": "message_stop"}))))
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(value: Value) -> CanonicalRequest {
        let parsed: AnthropicCall =
            serde_json::from_value(value).expect("anthropic request should parse");
        parsed.to_canonical().expect("conversion should succeed")
    }

    #[test]
    fn converts_system_text_and_roles() {
        let request = call(json!({
            "model": "m@src_1",
            "system": "be brief",
            "max_tokens": 100,
            "messages": [
                {"role": "user", "content": "hello"},
                {"role": "assistant", "content": [{"type": "text", "text": "hi there"}]},
                {"role": "user", "content": "continue"}
            ]
        }));
        // The explicit source suffix survives conversion: routing happens in
        // the shared select_source, exactly like the native entry.
        assert_eq!(request.model, "m@src_1");
        assert_eq!(request.max_tokens, Some(100));
        assert_eq!(request.messages[0].role, "system");
        assert_eq!(request.messages[0].content.as_str(), Some("be brief"));
        assert_eq!(request.messages[1].role, "user");
        assert_eq!(request.messages[2].role, "assistant");
        assert_eq!(request.messages[3].role, "user");
    }

    #[test]
    fn converts_tools_and_choices() {
        let request = call(json!({
            "model": "m",
            "max_tokens": 64,
            "tool_choice": {"type": "tool", "name": "lookup"},
            "tools": [{"name": "lookup", "description": "finds", "input_schema": {"type": "object"}}],
            "messages": [{"role": "user", "content": "run it"}]
        }));
        let tools = request.tools.unwrap();
        assert_eq!(tools[0].function.name, "lookup");
        assert_eq!(
            tools[0].function.parameters.as_ref().unwrap().get("type"),
            Some(&json!("object"))
        );
        match request.tool_choice.unwrap() {
            ToolChoice::Named(named) => assert_eq!(named.function.name, "lookup"),
            _ => panic!("expected named choice"),
        }
    }

    #[test]
    fn converts_tool_use_history_and_results() {
        let request = call(json!({
            "model": "m",
            "max_tokens": 64,
            "messages": [
                {"role": "user", "content": "lookup"},
                {"role": "assistant", "content": [
                    {"type": "text", "text": "checking"},
                    {"type": "tool_use", "id": "call_1", "name": "lookup", "input": {"x": 1}}
                ]},
                {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "call_1", "content": "found it"}]}
            ]
        }));
        assert_eq!(request.messages.len(), 3);
        assert_eq!(
            request.messages[1].content,
            MessageContent::Text("checking".into())
        );
        let calls = request.messages[1].tool_calls.as_ref().unwrap();
        assert_eq!(calls[0].function.name, "lookup");
        assert_eq!(calls[0].function.arguments, r#"{"x":1}"#);
        assert_eq!(request.messages[2].role, "tool");
        assert_eq!(request.messages[2].tool_call_id.as_deref(), Some("call_1"));
        assert_eq!(request.messages[2].content.as_str(), Some("found it"));
        assert!(validate_request(&request).is_ok());
    }

    #[test]
    fn unknown_fields_and_blocks_are_rejected_not_dropped() {
        for bad in [
            json!({"model": "m", "max_tokens": 8, "top_p": 0.5, "messages": [{"role": "user", "content": "hi"}]}),
            json!({"model": "m", "max_tokens": 8, "metadata": {}, "messages": [{"role": "user", "content": "hi"}]}),
            json!({"model": "m", "max_tokens": 8, "messages": [{"role": "user", "content": [{"type": "image", "source": {}}]}]}),
            json!({"model": "m", "max_tokens": 8, "tool_choice": {"type": "none"}, "messages": [{"role": "user", "content": "hi"}]}),
        ] {
            let outcome =
                serde_json::from_value::<AnthropicCall>(bad).map(|call| call.to_canonical());
            assert!(
                matches!(outcome, Err(_) | Ok(Err(_))),
                "unsupported input must be rejected, never silently dropped"
            );
        }
    }

    #[test]
    fn openai_response_maps_to_anthropic_content_and_stop_reasons() {
        let (blocks, _) = to_anthropic_content(&json!({"role": "assistant", "content": "done"}));
        assert_eq!(blocks, vec![json!({"type": "text", "text": "done"})]);
        let (blocks, _) = to_anthropic_content(&json!({
            "role": "assistant", "content": null,
            "tool_calls": [{"id": "c1", "type": "function", "function": {"name": "f", "arguments": "{\"a\":2}"}}]
        }));
        assert_eq!(
            blocks[0],
            json!({"type": "tool_use", "id": "c1", "name": "f", "input": {"a": 2}})
        );
        assert_eq!(stop_reason_from(Some("length")), "max_tokens");
        assert_eq!(stop_reason_from(Some("tool_calls")), "tool_use");
        assert_eq!(stop_reason_from(Some("stop")), "end_turn");
    }
}
