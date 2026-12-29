//! OpenAI Responses entry protocol (`POST /v1/responses`).
//!
//! Scope is deliberate: **text and function tools**, streamed and non-streamed.
//! The Responses object model (a response made of output items, each made of
//! content parts) is translated onto the same canonical request the Chat and
//! Messages entries use, so routing, failover, credentials, cooldowns and the
//! attempt ledger behave identically whichever endpoint the client called.
//!
//! What this entry refuses instead of pretending:
//!
//!   * `previous_response_id` / `store: true` — the gateway keeps no response
//!     state, so accepting them would silently start a new conversation;
//!   * any tool kind other than `function` (web search, file search, computer
//!     use, image generation) — there is no canonical representation and the
//!     gateway must not claim the vendor ran one;
//!   * response items of an unknown type, and content parts it cannot model.
//!
//! Streaming emits the documented event sequence it can actually produce
//! (`response.created`, item/content/delta events, `response.completed`) and a
//! `response.failed` event when the upstream answer is a gateway error. It does
//! not invent sequence numbers for events it never sends.
use crate::{ApiError, GatewayContext};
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
    new_id, now_ms, CanonicalRequest, ChatMessage, ContentPart, FunctionCall, FunctionDefinition,
    MessageContent, NamedToolChoice, ToolCall, ToolChoice, ToolChoiceMode, ToolDefinition,
    ToolType, Usage,
};
use gateway_relay::{usage_from_openai, SseDecoder};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{convert::Infallible, time::Duration};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

const BODY_LIMIT: usize = 8 * 1024 * 1024;
const READ_TIMEOUT_SECS: u64 = 60;
const ROUTE: &str = "/v1/responses";

pub async fn create(
    State(state): State<GatewayContext>,
    request: axum::extract::Request,
) -> Result<Response, ApiError> {
    let started = crate::reqlog::Stopwatch::start();
    let identity = request
        .extensions()
        .get::<crate::attribution::ClientIdentity>()
        .cloned();
    let key_id = identity.as_ref().map(|identity| identity.key_id.clone());
    let key_name = identity.as_ref().map(|identity| identity.key_name.clone());
    let pinned_account = crate::magpie::AccountPin::read(request.headers())?;
    let labels = crate::attribution::RequestLabels::from_headers(request.headers());
    let hints = crate::plan_context::HeaderHints::read(request.headers());
    let Json(mut raw) = Json::<Value>::from_request(request, &state)
        .await
        .map_err(|_| {
            let error = ApiError::new(400, "INVALID_CHAT_REQUEST");
            crate::reqlog::emit_rejected(
                &error.body.error.request_id,
                ROUTE,
                "POST",
                &error,
                started.elapsed_ms(),
                key_id.as_deref(),
                None,
            );
            error
        })?;
    // Keep the Responses entry's original object for both hook layers. Hooks are
    // protocol-aware, so they see `responses` and the caller's fields rather than
    // an invented Chat-shaped body. Middleware changes happen before typed
    // conversion and therefore can still reroute by changing `model`.
    let hook_ctx = crate::hooks::request_context(
        "responses",
        ROUTE,
        &raw,
        key_id.as_deref(),
        key_name.as_deref(),
        labels.agent.as_deref(),
    );
    let hook_failed = crate::hooks::on_request(&state, &hook_ctx, &mut raw).failed;
    let middleware_ctx = crate::hooks::request_context(
        "responses",
        ROUTE,
        &raw,
        key_id.as_deref(),
        key_name.as_deref(),
        labels.agent.as_deref(),
    );
    if let Some((status, message)) =
        crate::middleware::on_request(&state, &middleware_ctx, &mut raw).rejected
    {
        let error = ApiError::new(status, "MIDDLEWARE_REJECTED").detail(&message);
        crate::reqlog::emit_rejected(
            &error.body.error.request_id,
            ROUTE,
            "POST",
            &error,
            started.elapsed_ms(),
            key_id.as_deref(),
            None,
        );
        return Err(error);
    }
    let raw_for_plan = raw.clone();
    let call: ResponsesRequest = serde_json::from_value(raw).map_err(|_| {
        let error = ApiError::new(400, "UNSUPPORTED_PROTOCOL_FIELD");
        crate::reqlog::emit_rejected(
            &error.body.error.request_id,
            ROUTE,
            "POST",
            &error,
            started.elapsed_ms(),
            key_id.as_deref(),
            None,
        );
        error
    })?;
    let model = call
        .model
        .split('@')
        .next()
        .unwrap_or(&call.model)
        .to_owned();
    let stream = call.stream;
    let canonical = call.to_canonical().inspect_err(|error| {
        crate::reqlog::emit_rejected(
            &error.body.error.request_id,
            ROUTE,
            "POST",
            error,
            started.elapsed_ms(),
            key_id.as_deref(),
            None,
        );
    })?;
    let plan = crate::plan_context::build(key_id.clone(), hints, &canonical, Some(&raw_for_plan));
    let answer = match crate::chat::execute_attributed(
        state.clone(),
        canonical,
        key_id,
        pinned_account,
        crate::chat::EntryContext {
            route: ROUTE,
            // The request hooks above saw the caller's Responses object and may
            // have changed its model before canonical translation.
            hook_failed,
            labels,
            plan,
        },
    )
    .await
    {
        Ok(answer) => answer,
        Err(error) => {
            // Rejections that happened before a journal (routing, validation,
            // credential resolution) still need a correlated log line.
            crate::reqlog::emit_rejected(
                &error.body.error.request_id,
                ROUTE,
                "POST",
                &error,
                started.elapsed_ms(),
                None,
                Some(&model),
            );
            return Ok(error.with_sign_in());
        }
    };
    if stream {
        Ok(translate_stream(answer, &model))
    } else {
        translate_blocking(answer, &model).await
    }
}

// ---------------------------------------------------------------- request ---

/// Flat function tool, the Responses shape (unlike Chat's nested `function`).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResponsesTool {
    #[serde(default)]
    r#type: Option<String>,
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    parameters: Option<serde_json::Map<String, Value>>,
    #[serde(default)]
    strict: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum ResponsesToolChoice {
    Mode(String),
    Named {
        #[serde(default)]
        r#type: Option<String>,
        name: String,
    },
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum ResponsesInput {
    Text(String),
    Items(Vec<ResponsesItem>),
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum ResponsesContent {
    Text(String),
    Parts(Vec<ResponsesPart>),
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum ResponsesPart {
    InputText { text: String },
    OutputText { text: String },
    InputImage { image_url: String },
}

/// One entry of `input[]`. Everything is optional at this level because the
/// fields a given item type uses differ; the conversion below enforces the shape
/// per type, which is where a useful error can be produced.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResponsesItem {
    #[serde(default)]
    r#type: Option<String>,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    content: Option<ResponsesContent>,
    #[serde(default)]
    call_id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    arguments: Option<String>,
    #[serde(default)]
    output: Option<Value>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResponsesRequest {
    model: String,
    #[serde(default)]
    input: Option<ResponsesInput>,
    #[serde(default)]
    instructions: Option<String>,
    #[serde(default)]
    stream: bool,
    #[serde(default)]
    max_output_tokens: Option<u64>,
    #[serde(default)]
    temperature: Option<f32>,
    #[serde(default)]
    tools: Option<Vec<ResponsesTool>>,
    #[serde(default)]
    tool_choice: Option<ResponsesToolChoice>,
    // Accepted by the protocol and rejected by this gateway with a reason, so a
    // client gets "not supported" instead of a silent new conversation.
    #[serde(default)]
    previous_response_id: Option<String>,
    #[serde(default)]
    store: Option<bool>,
}

fn unsupported(field: &'static str) -> ApiError {
    // The stable code stays fixed; the offending field name is not echoed back.
    let _ = field;
    ApiError::new(400, "UNSUPPORTED_PROTOCOL_FIELD")
}

impl ResponsesRequest {
    fn to_canonical(&self) -> Result<CanonicalRequest, ApiError> {
        if self.previous_response_id.is_some() || self.store == Some(true) {
            // No response state exists here: chaining would silently begin a new
            // conversation, which is worse than an error.
            return Err(unsupported("previous_response_id"));
        }
        let mut messages = Vec::new();
        if let Some(instructions) = &self.instructions {
            if !instructions.is_empty() {
                messages.push(ChatMessage {
                    role: "system".into(),
                    content: instructions.clone().into(),
                    ..Default::default()
                });
            }
        }
        match &self.input {
            None => return Err(unsupported("input")),
            Some(ResponsesInput::Text(text)) => {
                messages.push(ChatMessage {
                    role: "user".into(),
                    content: text.clone().into(),
                    ..Default::default()
                });
            }
            Some(ResponsesInput::Items(items)) => {
                for item in items {
                    push_item(&mut messages, item)?;
                }
            }
        }
        if messages.is_empty() {
            return Err(unsupported("input"));
        }
        let tools = self
            .tools
            .as_ref()
            .map(|tools| {
                tools
                    .iter()
                    .map(|tool| {
                        // Only function tools have a canonical form. Anything else
                        // would have to be invented, and the gateway would then be
                        // claiming a capability it does not transport.
                        if tool
                            .r#type
                            .as_deref()
                            .is_some_and(|kind| kind != "function")
                        {
                            return Err(unsupported("tools.type"));
                        }
                        Ok(ToolDefinition {
                            r#type: ToolType::Function,
                            function: FunctionDefinition {
                                name: tool.name.clone(),
                                description: tool.description.clone(),
                                parameters: tool.parameters.clone(),
                                strict: tool.strict,
                            },
                        })
                    })
                    .collect::<Result<Vec<_>, ApiError>>()
            })
            .transpose()?;
        let tool_choice = match &self.tool_choice {
            None => None,
            Some(ResponsesToolChoice::Mode(mode)) => Some(match mode.as_str() {
                "auto" => ToolChoice::Mode(ToolChoiceMode::Auto),
                "required" => ToolChoice::Mode(ToolChoiceMode::Required),
                "none" => ToolChoice::Mode(ToolChoiceMode::None),
                _ => return Err(unsupported("tool_choice")),
            }),
            Some(ResponsesToolChoice::Named { r#type, name }) => {
                if r#type.as_deref().is_some_and(|kind| kind != "function") {
                    return Err(unsupported("tool_choice.type"));
                }
                Some(ToolChoice::Named(NamedToolChoice {
                    r#type: ToolType::Function,
                    function: gateway_domain::FunctionName { name: name.clone() },
                }))
            }
        };
        Ok(CanonicalRequest {
            model: self.model.clone(),
            messages,
            stream: self.stream,
            max_tokens: self
                .max_output_tokens
                .map(|value| value.clamp(1, u32::MAX as u64) as u32),
            temperature: self.temperature,
            tools,
            tool_choice,
        })
    }
}

fn push_item(messages: &mut Vec<ChatMessage>, item: &ResponsesItem) -> Result<(), ApiError> {
    match item.r#type.as_deref() {
        // A message is the only item that may omit `type`; clients write the
        // short form for history.
        None | Some("message") => {
            let role = item.role.clone().ok_or_else(|| unsupported("input.role"))?;
            if !matches!(role.as_str(), "user" | "system" | "developer" | "assistant") {
                return Err(unsupported("input.role"));
            }
            let content = item
                .content
                .as_ref()
                .ok_or_else(|| unsupported("input.content"))?;
            messages.push(ChatMessage {
                role,
                content: push_content(content)?,
                ..Default::default()
            });
            Ok(())
        }
        // Assistant history: a call the client is replaying.
        Some("function_call") => {
            messages.push(ChatMessage {
                role: "assistant".into(),
                content: MessageContent::Absent,
                tool_calls: Some(vec![ToolCall {
                    id: item
                        .call_id
                        .clone()
                        .ok_or_else(|| unsupported("input.call_id"))?,
                    r#type: ToolType::Function,
                    function: FunctionCall {
                        name: item.name.clone().ok_or_else(|| unsupported("input.name"))?,
                        arguments: item.arguments.clone().unwrap_or_else(|| "{}".into()),
                    },
                }]),
                ..Default::default()
            });
            Ok(())
        }
        Some("function_call_output") => {
            let output = match &item.output {
                Some(Value::String(text)) => text.clone(),
                // The protocol also allows a content array here; flattening one
                // into a tool result is a guess about which part is the answer.
                Some(_) => return Err(unsupported("input.output")),
                None => return Err(unsupported("input.output")),
            };
            messages.push(ChatMessage {
                role: "tool".into(),
                content: output.into(),
                tool_call_id: Some(
                    item.call_id
                        .clone()
                        .ok_or_else(|| unsupported("input.call_id"))?,
                ),
                ..Default::default()
            });
            Ok(())
        }
        Some(_) => Err(unsupported("input.type")),
    }
}

fn push_content(content: &ResponsesContent) -> Result<MessageContent, ApiError> {
    Ok(match content {
        ResponsesContent::Text(text) => MessageContent::Text(text.clone()),
        ResponsesContent::Parts(parts) => {
            let mut out = Vec::with_capacity(parts.len());
            for part in parts {
                out.push(match part {
                    ResponsesPart::InputText { text } | ResponsesPart::OutputText { text } => {
                        ContentPart::Text(text.clone())
                    }
                    // A remote URL is passed through; the gateway never fetches
                    // it, and an inline data URL stays inline.
                    ResponsesPart::InputImage { image_url } => ContentPart::Image {
                        url: image_url.clone(),
                        detail: None,
                    },
                });
            }
            MessageContent::Parts(out)
        }
    })
}

// --------------------------------------------------------------- response ---

/// One function call assembled from the upstream answer.
#[derive(Debug, Default, Clone)]
struct Call {
    call_id: String,
    name: String,
    arguments: String,
}

/// The assistant output, in the order the caller should see it.
#[derive(Debug, Default)]
struct Output {
    text: String,
    calls: Vec<Call>,
}

fn output_items(response_id: &str, output: &Output) -> Vec<Value> {
    let mut items = Vec::new();
    if !output.text.is_empty() {
        items.push(json!({
            "type": "message",
            "id": format!("{response_id}_msg"),
            "role": "assistant",
            "status": "completed",
            "content": [{ "type": "output_text", "text": output.text, "annotations": [] }],
        }));
    }
    for (index, call) in output.calls.iter().enumerate() {
        items.push(json!({
            "type": "function_call",
            "id": format!("{response_id}_fc{index}"),
            "call_id": call.call_id,
            "name": call.name,
            "arguments": call.arguments,
            "status": "completed",
        }));
    }
    items
}

fn response_value(
    response_id: &str,
    model: &str,
    created_at: u64,
    status: &str,
    output: &Output,
    usage: Usage,
) -> Value {
    json!({
        "id": response_id,
        "object": "response",
        "created_at": created_at,
        "status": status,
        "model": model,
        "output": output_items(response_id, output),
        // The SDKs read the flattened convenience field; the canonical answer is
        // still `output`.
        "output_text": output.text,
        "parallel_tool_calls": true,
        "tool_choice": "auto",
        "tools": [],
        "usage": usage_value(&usage),
    })
}

fn usage_value(usage: &Usage) -> Value {
    json!({
        "input_tokens": usage.input_tokens,
        "output_tokens": usage.output_tokens,
        "total_tokens": usage.total_tokens,
    })
}

async fn translate_blocking(answer: Response, model: &str) -> Result<Response, ApiError> {
    let request_id = answer.headers().get("x-gateway-request-id").cloned();
    let bytes = axum::body::to_bytes(answer.into_body(), BODY_LIMIT)
        .await
        .map_err(|_| ApiError::new(502, "UPSTREAM_READ_FAILED"))?;
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|_| ApiError::new(502, "INVALID_UPSTREAM_JSON"))?;
    let message = &value["choices"][0]["message"];
    let mut output = Output {
        text: message["content"].as_str().unwrap_or_default().to_owned(),
        calls: Vec::new(),
    };
    if let Some(calls) = message["tool_calls"].as_array() {
        for call in calls {
            output.calls.push(Call {
                call_id: call["id"].as_str().unwrap_or_default().to_owned(),
                name: call["function"]["name"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                arguments: call["function"]["arguments"]
                    .as_str()
                    .unwrap_or("{}")
                    .to_owned(),
            });
        }
    }
    let usage = usage_from_openai(&value);
    let response_id = new_id("resp_");
    let mut response = Json(response_value(
        &response_id,
        model,
        now_ms() / 1000,
        "completed",
        &output,
        usage,
    ))
    .into_response();
    if let Some(request_id) = request_id {
        response
            .headers_mut()
            .insert("x-gateway-request-id", request_id);
    }
    Ok(response)
}

/// Translate the chat-shaped SSE stream into the Responses event sequence.
///
/// The events emitted are exactly the ones this translation produces; there is no
/// placeholder for an event the gateway cannot fill.
fn translate_stream(answer: Response, model: &str) -> Response {
    let request_id = answer.headers().get("x-gateway-request-id").cloned();
    let response_id = new_id("resp_");
    let created_at = now_ms() / 1000;
    let (tx, rx) = mpsc::channel::<Result<Bytes, Infallible>>(8);
    let model = model.to_owned();
    tokio::spawn(async move {
        let mut stream = answer.into_body().into_data_stream();
        let mut decoder = SseDecoder::new();
        let mut output = Output::default();
        let mut usage = Usage::default();
        let mut sequence = 0u64;
        let mut started = false;
        let mut saw_finish = false;
        // One message item and one item per tool call; these ids are what the
        // delta events point at.
        let message_id = format!("{response_id}_msg");
        let send = |name: &str, mut payload: Value, sequence: &mut u64| {
            payload["type"] = Value::String(name.to_owned());
            payload["sequence_number"] = Value::from(*sequence);
            *sequence = sequence.saturating_add(1);
            format!(
                "event: {name}\ndata: {}\n\n",
                serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_owned())
            )
        };
        let failure = 'receive: loop {
            let next = tokio::select! {
                _ = tx.closed() => return,
                next = tokio::time::timeout(Duration::from_secs(READ_TIMEOUT_SECS), stream.next()) => next,
            };
            let chunk = match next {
                Ok(Some(Ok(chunk))) => chunk,
                Ok(None) if saw_finish && decoder.finish().is_ok() => break None,
                Ok(None) => break Some("STREAM_TRUNCATED"),
                _ => break Some("UPSTREAM_READ_FAILED"),
            };
            let frames = match decoder.push(&chunk) {
                Ok(frames) => frames,
                Err(_) => break Some("INVALID_SSE"),
            };
            for frame in frames {
                if frame == "[DONE]" {
                    break 'receive if started {
                        None
                    } else {
                        Some("STREAM_TRUNCATED")
                    };
                }
                let value: Value = match serde_json::from_str(&frame) {
                    Ok(value) => value,
                    Err(_) => break 'receive Some("INVALID_SSE"),
                };
                // A gateway error frame ends the answer: report it as failed
                // rather than as a completed response with no content.
                if let Some(error) = value.get("error") {
                    let payload = json!({
                        "response": response_value(&response_id, &model, created_at, "failed", &output, usage),
                        "error": error,
                    });
                    let event = send("response.failed", payload, &mut sequence);
                    let _ = tx.send(Ok(Bytes::from(event))).await;
                    return;
                }
                if gateway_relay::inspect_chat_json(&value).is_err() {
                    break 'receive Some("INVALID_SSE");
                }
                saw_finish |= value["choices"].as_array().is_some_and(|choices| {
                    choices.iter().any(|choice| {
                        choice["finish_reason"]
                            .as_str()
                            .is_some_and(|reason| !reason.is_empty())
                    })
                });
                if !started {
                    started = true;
                    let created = response_value(
                        &response_id,
                        &model,
                        created_at,
                        "in_progress",
                        &output,
                        Usage::default(),
                    );
                    let event = send(
                        "response.created",
                        json!({"response": created}),
                        &mut sequence,
                    );
                    if tx.send(Ok(Bytes::from(event))).await.is_err() {
                        return;
                    }
                    let added = send(
                        "response.output_item.added",
                        json!({
                            "output_index": 0,
                            "item": {"type": "message", "id": message_id, "role": "assistant", "status": "in_progress", "content": []},
                        }),
                        &mut sequence,
                    );
                    if tx.send(Ok(Bytes::from(added))).await.is_err() {
                        return;
                    }
                    let part = send(
                        "response.content_part.added",
                        json!({
                            "item_id": message_id,
                            "output_index": 0,
                            "content_index": 0,
                            "part": {"type": "output_text", "text": "", "annotations": []},
                        }),
                        &mut sequence,
                    );
                    if tx.send(Ok(Bytes::from(part))).await.is_err() {
                        return;
                    }
                }
                let frame_usage = usage_from_openai(&value);
                if frame_usage.input_tokens.is_some() || frame_usage.output_tokens.is_some() {
                    usage = frame_usage;
                }
                let delta = &value["choices"][0]["delta"];
                if let Some(text) = delta["content"].as_str().filter(|text| !text.is_empty()) {
                    output.text.push_str(text);
                    let event = send(
                        "response.output_text.delta",
                        json!({
                            "item_id": message_id,
                            "output_index": 0,
                            "content_index": 0,
                            "delta": text,
                        }),
                        &mut sequence,
                    );
                    if tx.send(Ok(Bytes::from(event))).await.is_err() {
                        return;
                    }
                }
                if let Some(calls) = delta["tool_calls"].as_array() {
                    for call in calls {
                        let index = call["index"].as_u64().unwrap_or(0) as usize;
                        while output.calls.len() <= index {
                            output.calls.push(Call::default());
                        }
                        let target = &mut output.calls[index];
                        if let Some(id) = call["id"].as_str() {
                            target.call_id = id.to_owned();
                        }
                        if let Some(name) = call["function"]["name"].as_str() {
                            target.name = name.to_owned();
                        }
                        if let Some(arguments) = call["function"]["arguments"].as_str() {
                            if !arguments.is_empty() {
                                target.arguments.push_str(arguments);
                                let event = send(
                                    "response.function_call_arguments.delta",
                                    json!({
                                        "item_id": format!("{response_id}_fc{index}"),
                                        "output_index": index + 1,
                                        "delta": arguments,
                                    }),
                                    &mut sequence,
                                );
                                if tx.send(Ok(Bytes::from(event))).await.is_err() {
                                    return;
                                }
                            }
                        }
                    }
                }
            }
        };
        if let Some(code) = failure {
            let payload = json!({
                "response": response_value(&response_id, &model, created_at, "failed", &output, usage),
                "error": {"code": code, "message": code, "retryable": false},
            });
            let event = send("response.failed", payload, &mut sequence);
            let _ = tx.send(Ok(Bytes::from(event))).await;
            return;
        }
        let completed = send(
            "response.output_text.done",
            json!({
                "item_id": message_id,
                "output_index": 0,
                "content_index": 0,
                "text": output.text,
            }),
            &mut sequence,
        );
        if tx.send(Ok(Bytes::from(completed))).await.is_err() {
            return;
        }
        let part_done = send(
            "response.content_part.done",
            json!({
                "item_id": message_id,
                "output_index": 0,
                "content_index": 0,
                "part": {"type": "output_text", "text": output.text, "annotations": []},
            }),
            &mut sequence,
        );
        if tx.send(Ok(Bytes::from(part_done))).await.is_err() {
            return;
        }
        let item_done = send(
            "response.output_item.done",
            json!({
                "output_index": 0,
                "item": {"type": "message", "id": message_id, "role": "assistant", "status": "completed",
                    "content": [{"type": "output_text", "text": output.text, "annotations": []}]},
            }),
            &mut sequence,
        );
        if tx.send(Ok(Bytes::from(item_done))).await.is_err() {
            return;
        }
        for (index, call) in output.calls.iter().enumerate() {
            let event = send(
                "response.output_item.done",
                json!({
                    "output_index": index + 1,
                    "item": {"type": "function_call", "id": format!("{response_id}_fc{index}"),
                        "call_id": call.call_id, "name": call.name, "arguments": call.arguments,
                        "status": "completed"},
                }),
                &mut sequence,
            );
            if tx.send(Ok(Bytes::from(event))).await.is_err() {
                return;
            }
        }
        let completed = send(
            "response.completed",
            json!({"response": response_value(&response_id, &model, created_at, "completed", &output, usage)}),
            &mut sequence,
        );
        let _ = tx.send(Ok(Bytes::from(completed))).await;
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
    if let Some(request_id) = request_id {
        response
            .headers_mut()
            .insert("x-gateway-request-id", request_id);
    }
    response
}
