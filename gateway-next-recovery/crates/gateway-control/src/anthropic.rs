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
use crate::{sources, ApiError, GatewayContext};
use axum::{
    body::Body,
    extract::{FromRequest, State},
    http::{header, StatusCode},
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
use gateway_relay::{inspect_chat_json, usage_from_openai, validate_request, SseDecoder};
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
    let identity = request
        .extensions()
        .get::<crate::attribution::ClientIdentity>()
        .cloned();
    let key_id = identity.as_ref().map(|identity| identity.key_id.clone());
    let key_name = identity.as_ref().map(|identity| identity.key_name.clone());
    let started = Instant::now();
    let request_id = new_id("req_");
    let pinned_account = crate::magpie::AccountPin::read(request.headers())?;
    let labels = crate::attribution::RequestLabels::from_headers(request.headers());
    let hints = crate::plan_context::HeaderHints::read(request.headers());
    let Json(mut raw) = Json::<Value>::from_request(request, &state)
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
    // `magpie.hooks: onRequest` runs on the agent's own body before routing, for
    // this protocol as well: a request hook that maps a model or adds a system
    // prompt must work whichever entry the client used.
    let hook_ctx = crate::hooks::request_context(
        "anthropic",
        "/v1/messages",
        &raw,
        key_id.as_deref(),
        key_name.as_deref(),
        labels.agent.as_deref(),
    );
    let hook_failed = crate::hooks::on_request(&state, &hook_ctx, &mut raw).failed;
    // Gateway middleware runs after the async hooks, before routing; a rejection
    // is recorded like any other request this entry refused.
    let middleware_ctx = crate::hooks::request_context(
        "anthropic",
        "/v1/messages",
        &raw,
        key_id.as_deref(),
        key_name.as_deref(),
        labels.agent.as_deref(),
    );
    if let Some((status, message)) =
        crate::middleware::on_request(&state, &middleware_ctx, &mut raw).rejected
    {
        emit_entry_rejection(
            &state,
            &request_id,
            &started,
            key_id.as_deref(),
            status,
            "MIDDLEWARE_REJECTED",
        );
        return Err(ApiError::new(status, "MIDDLEWARE_REJECTED")
            .detail(&message)
            .request(&request_id));
    }
    let raw_for_plan = raw.clone();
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
    let plan = crate::plan_context::build(key_id.clone(), hints, &canonical, Some(&raw_for_plan));
    let answer = match forward(
        state.clone(),
        canonical,
        ForwardContext {
            key_id,
            request_id,
            pinned_account,
            labels,
            hook_failed,
            plan,
        },
    )
    .await
    {
        Ok(answer) => answer,
        // The Messages entry reports the same sign-in verdict as the OpenAI one:
        // a client must not discard a working sign-in because one model is out of
        // reach, and must re-sign-in when the credential itself was refused.
        Err(error) => return Ok(error.with_sign_in()),
    };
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
        purpose: None,
        agent: None,
        // Rejected before any upstream call: nothing was billed.
        cost_usd: None,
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
    // image block
    #[serde(default)]
    source: Option<AnthropicImageSource>,
}

/// The two ways the Messages API references an image.
///
/// `base64` carries the bytes inline with a media type; `url` names a location
/// the vendor fetches. The gateway turns both into the canonical part shape and
/// never decodes either.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AnthropicImageSource {
    #[serde(default)]
    r#type: String,
    #[serde(default)]
    media_type: Option<String>,
    #[serde(default)]
    data: Option<String>,
    #[serde(default)]
    url: Option<String>,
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
            // A turn without a picture keeps the long-standing shape: one message
            // per text block and per tool result. Splitting is harmless for text
            // and is what every earlier test pins.
            if !blocks.iter().any(|block| block.r#type == "image") {
                for block in blocks {
                    match block.r#type.as_str() {
                        "text" => {
                            messages
                                .push(text_message("user", block.text.clone().unwrap_or_default()));
                        }
                        "tool_result" => push_tool_result(messages, block)?,
                        _ => return Err(unsupported("user content block type")),
                    }
                }
                return Ok(());
            }
            // A turn *with* a picture becomes one message whose content is the
            // blocks in order. Splitting text and image into separate user turns
            // would tell the model the picture arrived on its own, detached from
            // the question about it.
            let mut parts: Vec<gateway_domain::ContentPart> = Vec::new();
            for block in blocks {
                match block.r#type.as_str() {
                    "text" => parts.push(gateway_domain::ContentPart::Text(
                        block.text.clone().unwrap_or_default(),
                    )),
                    "image" => parts.push(image_part(block)?),
                    "tool_result" => {
                        flush_parts(messages, &mut parts);
                        push_tool_result(messages, block)?;
                    }
                    _ => return Err(unsupported("user content block type")),
                }
            }
            flush_parts(messages, &mut parts);
            Ok(())
        }
    }
}

fn flush_parts(messages: &mut Vec<ChatMessage>, parts: &mut Vec<gateway_domain::ContentPart>) {
    if parts.is_empty() {
        return;
    }
    messages.push(ChatMessage {
        role: "user".into(),
        content: MessageContent::Parts(std::mem::take(parts)),
        ..Default::default()
    });
}

/// One Anthropic `image` block as a canonical image part.
///
/// `base64` becomes an inline `data:` URL so the canonical shape stays URL-only;
/// `url` is passed through untouched. Whitespace inside the base64 payload is
/// removed because the vendor's own clients wrap long lines, and a wrapped
/// payload would otherwise fail the canonical URL check.
fn image_part(block: &AnthropicBlock) -> Result<gateway_domain::ContentPart, ApiError> {
    let source = block
        .source
        .as_ref()
        .ok_or_else(|| unsupported("image.source"))?;
    let url = match source.r#type.as_str() {
        "base64" => {
            let media_type = source
                .media_type
                .as_deref()
                .filter(|media| media.starts_with("image/"))
                .ok_or_else(|| unsupported("image.source.media_type"))?;
            let data = source
                .data
                .as_deref()
                .filter(|data| !data.is_empty())
                .ok_or_else(|| unsupported("image.source.data"))?;
            let data: String = data.chars().filter(|ch| !ch.is_whitespace()).collect();
            format!("data:{media_type};base64,{data}")
        }
        "url" => source
            .url
            .clone()
            .filter(|url| !url.is_empty())
            .ok_or_else(|| unsupported("image.source.url"))?,
        _ => return Err(unsupported("image.source.type")),
    };
    Ok(gateway_domain::ContentPart::Image { url, detail: None })
}

fn push_tool_result(
    messages: &mut Vec<ChatMessage>,
    block: &AnthropicBlock,
) -> Result<(), ApiError> {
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
    Ok(())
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
    /// The group member's fast-mode tier for the attempt that answered, when
    /// one was set. `None` for a standard member or a non-group target.
    #[allow(dead_code)]
    tier: Option<gateway_domain::ServiceTier>,
    response: reqwest::Response,
    response_fields: Option<gateway_plugin_api::ResponseFieldMap>,
    /// True when the upstream answered with SSE (either because the client
    /// asked for a stream, or because the source is streaming-only).
    upstream_streamed: bool,
    request_id: String,
    source_id: String,
    model: String,
    key_id: Option<String>,
    labels: crate::attribution::RequestLabels,
    /// A request hook failed: the request still runs, but gets no `onResponse`.
    hook_failed: bool,
    started: Instant,
}

/// A package answer as a `reqwest::Response`, so the existing Anthropic
/// translation (JSON or SSE) reads it exactly as it reads a relayed answer.
/// A streamed answer stays a stream: the frames are forwarded as they arrive.
fn package_answer_as_response(
    chat: crate::provider_host::PackageChat,
) -> Result<reqwest::Response, ApiError> {
    let builder = axum::http::Response::builder()
        .status(StatusCode::from_u16(chat.status).unwrap_or(StatusCode::BAD_GATEWAY))
        .header("content-type", chat.content_type.as_str());
    let body = if let Some(frames) = chat.frames {
        let (tx, rx) = mpsc::channel::<Result<Bytes, Infallible>>(32);
        std::thread::spawn(move || {
            for chunk in frames.iter() {
                if tx.blocking_send(Ok(Bytes::from(chunk))).is_err() {
                    break;
                }
            }
        });
        reqwest::Body::wrap_stream(ReceiverStream::new(rx))
    } else {
        reqwest::Body::from(chat.body)
    };
    builder
        .body(body)
        .map(reqwest::Response::from)
        .map_err(|_| ApiError::new(500, "PROVIDER_HOST_FAILED"))
}

/// One candidate resolved for the Anthropic entry.
///
/// A package-backed connection owns its request, so it carries no transport
/// profile; every other target does.
struct PreparedForward {
    connection: gateway_domain::ProviderConnection,
    source: gateway_domain::Source,
    secret: Option<String>,
    package_conn: Option<gateway_domain::ProviderConnection>,
    profile: Option<gateway_relay::TransportProfile>,
    upstream_request: CanonicalRequest,
    request: CanonicalRequest,
}

/// Resolve one candidate. Mirrors `chat::prepare_target`: the two entries must
/// not disagree about what a connection needs before a request may leave.
async fn prepare_forward(
    state: &GatewayContext,
    connection: gateway_domain::ProviderConnection,
    model: String,
    request: &CanonicalRequest,
) -> Result<PreparedForward, ApiError> {
    let mut request = request.clone();
    request.model = model.clone();
    let (source, secret) =
        crate::provider_connections::connection_transport(state, &connection).await?;
    // A package connection runs its own loader; there is no base URL/catalogue
    // adapter to validate. Mirrors the OpenAI entry so both accept a package
    // connection that serves its provider without a base URL.
    if connection.implementation_kind == "package" {
        return Ok(PreparedForward {
            package_conn: Some(connection.clone()),
            connection,
            source,
            secret,
            profile: None,
            upstream_request: request.clone(),
            request,
        });
    }
    sources::validate_chat(state, &source, &request)?;
    let profile = sources::transport_profile(state, &source)?;
    // Task and multi-hop platforms own a request lifecycle the OpenAI entry
    // drives explicitly (poll an agent session, or run a token/session/PoW
    // sequence). Sending them through the ordinary one-shot path would produce a
    // malformed upstream call that looks like a platform failure. Refuse with a
    // stable code instead of pretending this entry supports them.
    let adapter = profile.adapter.and_then(gateway_relay::adapters::builtin);
    if adapter.is_some_and(|adapter| {
        adapter.is_task() || matches!(adapter.id(), "deepseek" | "kuku" | "qoder" | "monkeycode")
    }) {
        return Err(ApiError::new(400, "PROTOCOL_ENTRY_UNSUPPORTED").detail(
            "this source needs the OpenAI chat entry; /v1/messages cannot drive an agent task or a multi-hop login",
        ));
    }
    // A streaming-only upstream cannot answer a single-shot request. Ask it for
    // a stream and let the Anthropic translator aggregate the frames.
    let streaming_only = sources::runnable_plugin(state, &source.plugin_id, 503)
        .map(|descriptor| descriptor.capabilities.streaming_only)
        .unwrap_or(false);
    let mut upstream_request = request.clone();
    if streaming_only {
        upstream_request.stream = true;
    }
    Ok(PreparedForward {
        connection,
        source,
        secret,
        package_conn: None,
        profile: Some(profile),
        upstream_request,
        request,
    })
}

/// What a Messages request carries besides its canonical body.
struct ForwardContext {
    key_id: Option<String>,
    request_id: String,
    pinned_account: Option<crate::magpie::AccountPin>,
    labels: crate::attribution::RequestLabels,
    hook_failed: bool,
    plan: crate::plan_context::PlanContext,
}

async fn forward(
    state: GatewayContext,
    request: CanonicalRequest,
    context: ForwardContext,
) -> Result<UpstreamAnswer, ApiError> {
    let ForwardContext {
        key_id,
        request_id,
        pinned_account,
        labels,
        hook_failed,
        plan,
    } = context;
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
    let mut skips = Vec::new();
    let planned = match crate::routes::plan_targets(
        &state,
        &request.model,
        &mut skips,
        &plan,
        pinned_account.as_ref(),
    ) {
        Ok(planned) => planned,
        Err(error) => {
            crate::routes::record_skips(&state, &request_id, &skips);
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
    // Same attempt policy as the OpenAI entry: one sequence per request, and a
    // move to the next configured candidate only for a failure that is about the
    // member and that happened before the body was read.
    let mut attempt_position = 0u32;
    let mut last: Option<crate::execution::FailedAttempt> = None;
    let mut last_target: (String, String, bool) = (String::new(), String::new(), false);
    // Members of a route group may carry a fast-mode preference (magpie
    // Group.Fast / Group.Ultra). The group name comes from this request's own
    // plan, never from worker-local state, so two entries running side by side
    // cannot read each other's group.
    let (targets, group_name) = (planned.targets, planned.group);
    let tiers = crate::routes::plan_target_tiers(&state, group_name.as_deref())?;
    let provider_ctx = json!({
        "protocol": "anthropic",
        "model": request.model.clone(),
        "stream": request.stream,
        "path": "/v1/messages",
        "key": key_id.as_ref().map(|id| json!({ "id": id, "name": "" })).unwrap_or(Value::Null),
        "agent": labels.agent.clone(),
        "query": "",
        "state": {},
        "session": "",
        "cwd": "",
    });
    for (connection, model) in targets {
        let source_id = connection.id.clone();
        let account_id = connection.credential_ref.clone().unwrap_or_default();
        if let (Some(account_id), Ok(Some(account))) = (
            connection.credential_ref.as_deref(),
            connection
                .credential_ref
                .as_deref()
                .map(|id| state.store.subscription_account(id))
                .unwrap_or(Ok(None)),
        ) {
            if crate::middleware::on_account(
                &state,
                &provider_ctx,
                &connection.provider_id,
                account_id,
                &account.name,
                &account.platform,
                &model,
            ) {
                skips.push(crate::routes::SkipNote {
                    source_id: connection.id.clone(),
                    account_id: account_id.to_owned(),
                    reason: "account_skipped_by_middleware".into(),
                });
                continue;
            }
        }
        let prepared = match prepare_forward(&state, connection, model, &request).await {
            Ok(mut prepared) => {
                if let Some(tier) = tiers.get(&(prepared.connection.id.clone(), prepared.upstream_request.model.clone())) {
                    if let Some(profile) = prepared.profile.as_mut() {
                        profile.service_tier = tier.wire_tier();
                    }
                }
                prepared
            }
            Err(error) => {
                skips.push(crate::routes::SkipNote {
                    source_id,
                    account_id,
                    reason: error.body.error.code.clone(),
                });
                last = Some(crate::execution::FailedAttempt::new(error, true));
                continue;
            }
        };
        let PreparedForward {
            connection,
            source,
            secret,
            package_conn,
            profile,
            mut upstream_request,
            request: target_request,
        } = prepared;
        let provider = json!({
            "id": connection.provider_id,
            "name": connection.display_name,
            "account": connection.credential_ref,
            "model": upstream_request.model,
            "origin": url::Url::parse(&source.base_url)
                .ok()
                .map(|parsed| parsed.origin().ascii_serialization()),
        });
        let mut provider_body = serde_json::to_value(&upstream_request).unwrap_or(Value::Null);
        if crate::middleware::on_provider(&state, &provider_ctx, &provider, &mut provider_body) {
            if let Ok(next) = serde_json::from_value::<CanonicalRequest>(provider_body) {
                upstream_request = next;
            }
        }
        let last_model = upstream_request.model.clone();
        last_target = (source.id.clone(), last_model, target_request.stream);
        // B-type: a package-backed connection runs the package's own fetch, exactly
        // as the OpenAI entry does. Going on would build a transport profile from the
        // provider id and silently run the FIRST-PARTY adapter, which the plan
        // forbids ("不能用内置适配器代替原包"). The package owns the request; this
        // entry only translates the answer to the Anthropic shape.
        if let Some(conn) = &package_conn {
            let chat = crate::chat::run_package_chat(
                &state,
                conn,
                &target_request,
                secret.as_deref(),
                &request_id,
            )
            .await?;
            let response =
                package_answer_as_response(chat).map_err(|error| error.request(&request_id))?;
            crate::routes::record_skips(&state, &request_id, &skips);
            return Ok(UpstreamAnswer {
                hook_failed,
                tier: None,
                response,
                response_fields: None,
                upstream_streamed: target_request.stream,
                request_id,
                source_id: conn.id.clone(),
                model: target_request.model,
                key_id,
                labels: labels.clone(),
                started,
            });
        }
        let Some(profile) = profile else {
            // `prepare_forward` sets a profile for every non-package target.
            return Err(ApiError::new(500, "INTERNAL").request(&request_id));
        };
        let response = match crate::execution::send_connection_once(
            &state,
            &source,
            &upstream_request,
            &profile,
            (secret.as_deref(), connection.credential_ref.as_deref()),
            &request_id,
            &mut attempt_position,
        )
        .await
        {
            Ok(call) => call.response,
            Err(failed) => {
                if failed.failover_eligible {
                    skips.push(crate::routes::SkipNote {
                        source_id: source.id.clone(),
                        account_id: connection.credential_ref.clone().unwrap_or_default(),
                        reason: failed.api.body.error.code.clone(),
                    });
                    last = Some(failed);
                    continue;
                }
                crate::routes::record_skips(&state, &request_id, &skips);
                record_failure(
                    &state,
                    &request_id,
                    &source.id,
                    &upstream_request.model,
                    target_request.stream,
                    key_id.as_deref(),
                    failed.api.status.as_u16(),
                    &failed.api.body.error.code,
                    &started,
                    &labels,
                    hook_failed,
                );
                return Err(failed.api);
            }
        };
        crate::routes::record_skips(&state, &request_id, &skips);
        let tier = tiers
            .get(&(source.id.clone(), upstream_request.model.clone()))
            .copied();
        return Ok(UpstreamAnswer {
            hook_failed,
            tier,
            response,
            response_fields: if upstream_request.stream {
                None
            } else {
                crate::response_fields::for_source(&state, &source).cloned()
            },
            upstream_streamed: upstream_request.stream,
            request_id,
            source_id: source.id,
            model: upstream_request.model,
            key_id,
            labels: labels.clone(),
            started,
        });
    }
    // Every configured candidate failed before a byte was sent. One record, with
    // the last member's verdict.
    crate::routes::record_skips(&state, &request_id, &skips);
    match last {
        Some(failed) => {
            record_failure(
                &state,
                &request_id,
                &last_target.0,
                &last_target.1,
                last_target.2,
                key_id.as_deref(),
                failed.api.status.as_u16(),
                &failed.api.body.error.code,
                &started,
                &labels,
                hook_failed,
            );
            Err(failed.api)
        }
        None => Err(ApiError::new(503, "ROUTE_TARGET_UNAVAILABLE").request(&request_id)),
    }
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
    labels: &crate::attribution::RequestLabels,
    hook_failed: bool,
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
        purpose: labels.purpose.clone(),
        agent: labels.agent.clone(),
        cost_usd: crate::prices::cost_of(state, source_id, model, &usage),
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
    crate::strategies::report_usage(state, &record);
    // The same completion notification and sign-in verdict as the Chat entry.
    let reply = json!({
        "status": record.status,
        "model": record.model,
        "usage": record.usage,
        "ms": record.duration_ms,
        "ttft_ms": record.ttfb_ms,
        "streamed": record.stream,
    });
    let ctx = json!({
        "protocol": "anthropic",
        "model": record.model,
        "stream": record.stream,
        "path": "/v1/messages",
        "key": record.key_id.as_ref().map(|id| json!({ "id": id })).unwrap_or(Value::Null),
        "agent": "",
        "caller": {},
        "session": "",
        "cwd": "",
    });
    // A failed request hook means magpie sends no completion notification for
    // this request; the same here.
    if !hook_failed {
        crate::hooks::on_response(state, &reply, &ctx);
    }
    crate::hooks::observe_sign_in(
        state,
        &record.source_id,
        &record.status,
        record.error_code.as_deref(),
    );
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
    labels: &crate::attribution::RequestLabels,
    hook_failed: bool,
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
        labels,
        hook_failed,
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

async fn translate_blocking(
    state: GatewayContext,
    answer: UpstreamAnswer,
    model: &str,
) -> Result<Response, ApiError> {
    let UpstreamAnswer {
        tier: _,
        response,
        response_fields,
        upstream_streamed,
        request_id,
        source_id,
        model: upstream_model,
        key_id,
        labels,
        hook_failed,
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
    let is_json = if response_fields.is_some() {
        crate::response_fields::is_json(&mime)
    } else {
        mime.starts_with("application/json")
    };
    if response_fields.is_none() && mime.starts_with("text/event-stream") {
        return translate_streaming_as_blocking(
            state,
            UpstreamAnswer {
                hook_failed,
                tier: None,
                response,
                response_fields: None,
                upstream_streamed,
                request_id,
                source_id,
                model: upstream_model,
                key_id,
                labels: labels.clone(),
                started,
            },
            model,
        )
        .await;
    }
    if !is_json {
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
            &labels,
            hook_failed,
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
                &labels,
                hook_failed,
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
                &labels,
                hook_failed,
            );
            return Err(ApiError::new(502, "INVALID_UPSTREAM_JSON").request(&request_id));
        }
    };
    let value = match crate::response_fields::decode_completion(
        value,
        response_fields.as_ref(),
        &request_id,
        &upstream_model,
    ) {
        Ok(value) => value,
        Err(error) => {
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
                &labels,
                hook_failed,
            );
            return Err(ApiError::from(error).request(&request_id));
        }
    };
    // Missing counters stay unknown (None) instead of being invented as 0; the
    // cache counters come along when the upstream reports them.
    let usage = usage_from_openai(&value);
    let (input_tokens, output_tokens) = (usage.input_tokens, usage.output_tokens);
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
        &labels,
        hook_failed,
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
    let mut payload = json!({
        "id": format!("msg_{}", request_id.trim_start_matches("req_")),
        "type": "message",
        "role": "assistant",
        "model": model,
        "content": content_blocks,
        "stop_reason": stop_reason,
        "stop_sequence": Value::Null,
        "usage": {"input_tokens": input_tokens, "output_tokens": output_tokens},
    });
    // Gateway middleware sees a whole reply before the client does, in this
    // protocol's shape.
    let reply_ctx = json!({
        "protocol": "anthropic",
        "model": model,
        "stream": false,
        "path": "/v1/messages",
        "key": key_id.map(|id| json!({ "id": id, "name": "" })).unwrap_or(Value::Null),
        "agent": labels.agent.clone(),
        "query": "",
        "status": 200,
        "session": "",
        "cwd": "",
    });
    crate::middleware::on_response(&state, &reply_ctx, &mut payload, &request_id);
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
        tier: _,
        response,
        response_fields: _,
        upstream_streamed: _,
        request_id,
        source_id,
        model: upstream_model,
        key_id,
        labels,
        hook_failed,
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
                    &labels,
                    hook_failed,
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
            &labels,
            hook_failed,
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
                &labels,
                hook_failed,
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
        &labels,
        hook_failed,
    );
    let mut payload = json!({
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
    // Gateway middleware sees a whole reply before the client does, in this
    // protocol's shape.
    let reply_ctx = json!({
        "protocol": "anthropic",
        "model": model,
        "stream": false,
        "path": "/v1/messages",
        "key": key_id.map(|id| json!({ "id": id, "name": "" })).unwrap_or(Value::Null),
        "agent": labels.agent.clone(),
        "query": "",
        "status": 200,
        "session": "",
        "cwd": "",
    });
    crate::middleware::on_response(&state, &reply_ctx, &mut payload, &request_id);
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
        tier: _,
        response,
        response_fields: _,
        upstream_streamed: _,
        request_id,
        source_id,
        model: upstream_model,
        key_id,
        labels,
        hook_failed,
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
            &labels,
            hook_failed,
        );
        return Err(ApiError::new(502, "UNEXPECTED_CONTENT_TYPE").request(&request_id));
    }
    let (tx, rx) = mpsc::channel::<Result<Bytes, Infallible>>(8);
    let model = model.to_owned();
    let request_id_for_task = request_id.clone();
    tokio::spawn(async move {
        let request_id = request_id_for_task;
        // Middleware's events are in the agent's own protocol: Anthropic here,
        // with each event's own name.
        let mw_ctx = json!({
            "protocol": "anthropic",
            "model": model.clone(),
            "stream": true,
            "path": "/v1/messages",
            "key": key_id.as_ref().map(|id| json!({ "id": id, "name": "" })).unwrap_or(Value::Null),
            "agent": labels.agent.clone(),
            "query": "",
            "session": "",
            "cwd": "",
        });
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
        // The upstream's cached-prompt counter, when a usage frame carries it.
        let mut cache_read: Option<u64> = None;
        let mut stop_reason = "end_turn";
        let mut ttfb: Option<u64> = None;
        let message_id = format!("msg_{}", request_id.trim_start_matches("req_"));
        let _ = send_event(
            &state,
            &mw_ctx,
            &request_id,
            &tx,
            "message_start",
            json!({"type": "message_start", "message": {"id": message_id, "type": "message", "role": "assistant", "model": model, "content": [], "stop_reason": Value::Null, "stop_sequence": Value::Null, "usage": {"input_tokens": input_tokens, "output_tokens": output_tokens}}}),
        )
        .await;
        loop {
            let next = tokio::select! {
                            _ = tx.closed() => {
                                record(&state, &request_id, &source_id, &upstream_model, true, key_id.as_deref(), "cancelled", 499, Some("CLIENT_CANCELLED"), &started, Usage::default(), ttfb,
            &labels, hook_failed);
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
                            &labels,
                            hook_failed,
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
                        &labels,
                        hook_failed,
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
                        &labels,
                        hook_failed,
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
                            &labels,
                            hook_failed,
                        );
                        emit_error(&tx, "STREAM_TRUNCATED").await;
                        return;
                    }
                    if text_open {
                        let _ = send_event(
                            &state,
                            &mw_ctx,
                            &request_id,
                            &tx,
                            "content_block_stop",
                            json!({"type": "content_block_stop", "index": 0}),
                        )
                        .await;
                    }
                    for index in tool_blocks.values() {
                        let _ = send_event(
                            &state,
                            &mw_ctx,
                            &request_id,
                            &tx,
                            "content_block_stop",
                            json!({"type": "content_block_stop", "index": index}),
                        )
                        .await;
                    }
                    // The closing events must actually reach the client: a
                    // send failure means the response was truncated, so this
                    // is logged as a failure instead of a success.
                    let delta_ok = send_event(
                        &state,
                        &mw_ctx,
                        &request_id,
                        &tx,
                        "message_delta",
                        json!({"type": "message_delta", "delta": {"stop_reason": stop_reason, "stop_sequence": Value::Null}, "usage": {"input_tokens": input_tokens, "output_tokens": output_tokens}}),
                    )
                    .await;
                    let stop_ok = delta_ok
                        && send_event(
                            &state,
                            &mw_ctx,
                            &request_id,
                            &tx,
                            "message_stop",
                            json!({"type": "message_stop"}),
                        )
                        .await;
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
                            &labels,
                            hook_failed,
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
                            cache_read_tokens: cache_read,
                            cache_write_tokens: None,
                            prompt_includes_cache: cache_read.is_some(),
                            // The Messages API folds thinking into output_tokens.
                            reasoning_tokens: None,
                        },
                        ttfb,
                        &labels,
                        hook_failed,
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
                            &labels,
                            hook_failed,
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
                        &labels,
                        hook_failed,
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
                    if let Some(tokens) = usage
                        .get("prompt_tokens_details")
                        .and_then(|details| details.get("cached_tokens"))
                        .and_then(Value::as_u64)
                    {
                        cache_read = Some(tokens);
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
                                let _ = send_event(
                                    &state,
                                    &mw_ctx,
                                    &request_id,
                                    &tx,
                                    "content_block_start",
                                    json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
                                )
                                .await;
                            }
                            let _ = send_event(
                                &state,
                                &mw_ctx,
                                &request_id,
                                &tx,
                                "content_block_delta",
                                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}}),
                            )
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
                                    if !send_event(
                                        &state,
                                        &mw_ctx,
                                        &request_id,
                                        &tx,
                                        "content_block_start",
                                        payload,
                                    )
                                    .await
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
                                    let _ = send_event(
                                        &state,
                                        &mw_ctx,
                                        &request_id,
                                        &tx,
                                        "content_block_delta",
                                        json!({"type": "content_block_delta", "index": block_index, "delta": {"type": "input_json_delta", "partial_json": arguments}}),
                                    )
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

/// One outgoing Anthropic event, after gateway middleware. A dropped event is a
/// successful send from the stream's point of view: the client simply never sees
/// it.
async fn send_event(
    state: &GatewayContext,
    ctx: &Value,
    request_id: &str,
    tx: &mpsc::Sender<Result<Bytes, Infallible>>,
    name: &'static str,
    payload: Value,
) -> bool {
    let payload = match crate::middleware::on_event(state, ctx, &payload, Some(name), request_id) {
        crate::middleware::EventOutcome::Keep => payload,
        crate::middleware::EventOutcome::Drop => return true,
        crate::middleware::EventOutcome::Replace(next) => next,
    };
    tx.send(Ok(event(name, payload))).await.is_ok()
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
    fn an_image_block_becomes_one_user_message_with_parts_in_order() {
        let request = call(json!({
            "model": "m",
            "max_tokens": 256,
            "messages": [{
                "role": "user",
                "content": [
                    {"type": "text", "text": "what is this?"},
                    {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AA
        AA"}},
                    {"type": "image", "source": {"type": "url", "url": "https://example.invalid/cat.jpg"}},
                    {"type": "text", "text": "be brief"}
                ]
            }]
        }));
        // One turn, not four: splitting text and image apart would tell the
        // model the picture arrived detached from the question about it.
        assert_eq!(request.messages.len(), 1);
        let parts = match &request.messages[0].content {
            MessageContent::Parts(parts) => parts.clone(),
            other => panic!("expected parts, got {other:?}"),
        };
        assert_eq!(parts.len(), 4);
        assert_eq!(
            parts[0],
            gateway_domain::ContentPart::Text("what is this?".into())
        );
        // Wrapped base64 is normalised to the inline URL the canonical shape uses.
        assert_eq!(
            parts[1],
            gateway_domain::ContentPart::Image {
                url: "data:image/png;base64,AAAA".into(),
                detail: None
            }
        );
        assert_eq!(
            parts[2],
            gateway_domain::ContentPart::Image {
                url: "https://example.invalid/cat.jpg".into(),
                detail: None
            }
        );
        assert_eq!(
            parts[3],
            gateway_domain::ContentPart::Text("be brief".into())
        );
    }

    #[test]
    fn an_image_source_this_build_cannot_read_is_refused() {
        for source in [
            json!({"type": "file", "path": "/etc/passwd"}),
            json!({"type": "base64", "media_type": "text/plain", "data": "AAAA"}),
            json!({"type": "base64", "media_type": "image/png"}),
        ] {
            let value = json!({"model":"m","max_tokens":8,"messages":[{"role":"user","content":[{"type":"image","source":source}]}]});
            // Either stage may refuse it — an unknown source field fails the
            // parse (blocks are closed), a known-but-unusable one fails the
            // conversion. What must not happen is the image being dropped while
            // the rest of the turn is forwarded.
            if let Ok(parsed) = serde_json::from_value::<AnthropicCall>(value) {
                assert!(
                    parsed.to_canonical().is_err(),
                    "a source this build cannot represent must be refused: {source}"
                );
            }
        }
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
