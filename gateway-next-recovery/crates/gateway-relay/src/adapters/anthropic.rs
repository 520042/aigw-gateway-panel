//! Anthropic Messages protocol, as an **upstream** wire format.
//!
//! The gateway has spoken Anthropic on the *inbound* side since the beginning:
//! `/v1/messages` is translated into a canonical request and answered with
//! Anthropic-shaped content blocks (`gateway-control/src/anthropic.rs`). This file
//! is the other direction — a source whose own API is the Anthropic Messages API,
//! so an Anthropic-compatible vendor (or a self-hosted proxy that speaks it) can be
//! added as an upstream and still be reached through the gateway's OpenAI endpoint.
//!
//! Without this, the console's protocol selector could offer "Anthropic" and the
//! gateway would post OpenAI-shaped JSON to `/v1/messages`. The operator would get
//! a 400 from the vendor with no hint that the gateway never spoke the protocol.
//!
//! ## What differs from the OpenAI-compatible passthrough
//!
//! 1. **Path** — `messages`, not `chat/completions`. Declared by the manifest, not
//!    by this file: a proxy may mount the Anthropic API anywhere.
//! 2. **Auth placement** — `x-api-key: <key>`, not `Authorization: Bearer`. Also
//!    the manifest's job (`auth_placement = "header"`, `auth_header = "x-api-key"`),
//!    so the credential still travels through the vault and the one code path that
//!    sets a sensitive header.
//! 3. **A required version header** — `anthropic-version`, declared by the manifest
//!    as `api_version_header` / `api_version`.
//! 4. **Body shape** — `system` is a top-level field rather than a message with
//!    `role: "system"`; `max_tokens` is mandatory; tool definitions use
//!    `input_schema`; tool results are content blocks of a *user* turn rather than
//!    a `role: "tool"` message. That is what this adapter builds.
//! 5. **Stream frames** — named SSE events whose deltas are typed blocks
//!    (`content_block_delta`), not `choices[0].delta`. That is what [`read`] reads.
//!
//! ## What this adapter deliberately does not do
//!
//! It does not attempt the Anthropic [extended thinking] blocks, prompt caching
//! breakpoints, or the `computer-use`/`batch` surfaces. A canonical request cannot
//! express them, so claiming support would mean inventing request content. A
//! caller that needs them talks to the vendor directly.
//!
//! [extended thinking]: https://docs.anthropic.com/en/docs/build-with-claude/extended-thinking

use super::{Frame, PlatformAdapter};
use gateway_domain::{CanonicalRequest, ChatMessage, MessageContent, ToolDefinition};
use serde_json::{json, Map, Value};

/// Anthropic rejects a request without `max_tokens`. The canonical request treats
/// it as optional, so a caller that omitted it needs a value; this is the same
/// default the vendor's own examples use.
const DEFAULT_MAX_TOKENS: u32 = 4096;

pub struct Anthropic;

/// One message in the Anthropic wire shape.
///
/// `content` is either a string or an array of typed blocks. Tool results and tool
/// calls can only be expressed as blocks, so this adapter always builds the block
/// form for turns that carry them and the string form otherwise — the latter is
/// what the vendor's own examples show for plain text.
fn text_block(text: &str) -> Value {
    json!({ "type": "text", "text": text })
}

/// One image part, as an Anthropic `image` block.
///
/// An inline `data:` URL becomes a `base64` source; anything else is passed as a
/// `url` source and fetched by the vendor, never by the gateway. The host has
/// already rejected malformed data URLs, so a failed split here can only be a
/// remote URL.
fn image_block(url: &str) -> Value {
    match gateway_domain::ContentPart::split_data_url(url) {
        Some((media_type, data)) => json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": media_type,
                "data": data,
            },
        }),
        None => json!({ "type": "image", "source": { "type": "url", "url": url } }),
    }
}

/// A tool call the assistant made, as an Anthropic `tool_use` block.
fn tool_use_block(call: &gateway_domain::ToolCall) -> Value {
    // `arguments` is a JSON *string* in the OpenAI shape and an *object* here.
    // A string that is not valid JSON would otherwise be forwarded as a
    // string-typed input, which the vendor rejects with a message about the
    // schema rather than about the malformed arguments.
    let input: Value = serde_json::from_str(&call.function.arguments)
        .unwrap_or_else(|_| json!({ "__raw_arguments": call.function.arguments }));
    json!({
        "type": "tool_use",
        "id": call.id,
        "name": call.function.name,
        "input": input,
    })
}

/// Collect the parts of a turn that become `content` blocks.
///
/// Returns `None` when the turn has neither text nor tool calls, which is a turn
/// the vendor would reject as empty; the caller drops it instead.
fn blocks_for(message: &ChatMessage) -> Option<Vec<Value>> {
    let mut blocks = Vec::new();
    match &message.content {
        MessageContent::Text(text) => {
            if !text.is_empty() {
                blocks.push(text_block(text));
            }
        }
        MessageContent::Parts(parts) => {
            for part in parts {
                match part {
                    gateway_domain::ContentPart::Text(text) => {
                        if !text.is_empty() {
                            blocks.push(text_block(text));
                        }
                    }
                    // The host refuses an image for an adapter that cannot carry
                    // one, so reaching here means this protocol does support it.
                    gateway_domain::ContentPart::Image { url, .. } => blocks.push(image_block(url)),
                }
            }
        }
        MessageContent::Absent | MessageContent::Null => {}
    }
    // A `role: "tool"` message in the OpenAI shape is a tool *result*. Anthropic
    // models them as `tool_result` blocks inside a user turn, so they are handled
    // by the caller: this function only sees a turn's own content.
    if let Some(calls) = &message.tool_calls {
        blocks.extend(calls.iter().map(tool_use_block));
    }
    if blocks.is_empty() {
        None
    } else {
        Some(blocks)
    }
}

/// Build the `messages` array: system text lifted out, tool results folded into a
/// user turn.
fn build_messages(request: &CanonicalRequest) -> (Option<String>, Vec<Value>) {
    let mut system = String::new();
    let mut messages: Vec<Value> = Vec::new();
    // Anthropic requires the first turn to be from the user and forbids two turns
    // of the same role in a row. Consecutive same-role text turns are therefore
    // merged rather than emitted separately.
    let mut pending_role: Option<&str> = None;
    let mut pending_blocks: Vec<Value> = Vec::new();

    fn flush(role: Option<&str>, blocks: &mut Vec<Value>, out: &mut Vec<Value>) {
        if let Some(role) = role {
            if !blocks.is_empty() {
                out.push(json!({
                    "role": role,
                    "content": Value::Array(std::mem::take(blocks)),
                }));
            }
        }
        blocks.clear();
    }

    for message in &request.messages {
        match message.role.as_str() {
            "system" => {
                // Multiple system messages are legal in the OpenAI shape and the
                // vendor has one slot: join them in order rather than dropping all
                // but the last.
                // A system turn is text by validation; `joined_text` keeps this
                // honest even if that rule ever widens.
                let text = message.content.joined_text();
                if !text.is_empty() {
                    if !system.is_empty() {
                        system.push_str("\n\n");
                    }
                    system.push_str(&text);
                }
                continue;
            }
            "tool" => {
                // A tool result joins a user turn. Anthropic keys it by the tool
                // call id that produced it, which the OpenAI shape carries as
                // `tool_call_id`.
                let id = message.tool_call_id.clone().unwrap_or_default();
                let text = match &message.content {
                    MessageContent::Text(text) => text.clone(),
                    _ => String::new(),
                };
                if pending_role != Some("user") {
                    flush(pending_role, &mut pending_blocks, &mut messages);
                    pending_role = Some("user");
                }
                pending_blocks.push(json!({
                    "type": "tool_result",
                    "tool_use_id": id,
                    "content": text,
                }));
                continue;
            }
            role @ ("user" | "assistant") => {
                let Some(blocks) = blocks_for(message) else {
                    continue;
                };
                if pending_role != Some(role) {
                    flush(pending_role, &mut pending_blocks, &mut messages);
                    pending_role = Some(role);
                }
                pending_blocks.extend(blocks);
            }
            // An unknown role is not silently re-labelled: dropping it would lose
            // content, and guessing "user" would attribute text to the wrong
            // speaker. The canonical request's own validation rejects unknown
            // roles before a request ever reaches an adapter.
            _ => continue,
        }
    }
    flush(pending_role, &mut pending_blocks, &mut messages);

    // No fallback turn is invented here. A conversation with no user or
    // assistant turn has nothing to answer, and writing "Continue." into it would
    // be the gateway putting words in the caller's mouth — the one thing an
    // adapter must not do. `build` rejects that request instead.
    (
        if system.is_empty() {
            None
        } else {
            Some(system)
        },
        messages,
    )
}

/// Tool definitions in the vendor's shape: the schema is `input_schema`, and each
/// definition is a `custom` tool.
fn build_tools(tools: &[ToolDefinition]) -> Vec<Value> {
    tools
        .iter()
        .map(|tool| {
            // `input_schema` is mandatory for the vendor. A canonical tool without
            // a schema is legal (OpenAI treats it as unconstrained), so an empty
            // object schema stands in rather than sending `null`.
            let schema = match &tool.function.parameters {
                Some(parameters) => Value::Object(parameters.clone()),
                None => json!({ "type": "object", "properties": {} }),
            };
            let mut entry = json!({
                "name": tool.function.name,
                "input_schema": schema,
            });
            if let Some(description) = &tool.function.description {
                entry["description"] = json!(description);
            }
            entry
        })
        .collect()
}

impl PlatformAdapter for Anthropic {
    fn id(&self) -> &'static str {
        "anthropic"
    }

    // The Messages API carries images natively, as `image` blocks of a user
    // turn. Without this a picture request would be refused by the host as
    // text-only even though the vendor could answer it.
    fn accepts_images(&self) -> bool {
        true
    }

    fn build(
        &self,
        request: &CanonicalRequest,
        _secret: Option<&str>,
        _prepared: Option<&Value>,
    ) -> Result<Value, String> {
        // The credential goes in a header, set by the host from the manifest's
        // `auth_placement`/`auth_header`. An adapter that also read the secret
        // would be a second, unaudited path to it — so `_secret` is unused here on
        // purpose, and this stays true even though Anthropic's own SDKs put the
        // key in a header too.
        let (system, messages) = build_messages(request);
        if messages.iter().all(|message| {
            message
                .get("content")
                .and_then(Value::as_array)
                .is_none_or(|blocks| blocks.is_empty())
        }) {
            return Err("EMPTY_PROMPT".to_owned());
        }
        let mut body = Map::new();
        body.insert("model".into(), json!(request.model));
        body.insert(
            "max_tokens".into(),
            json!(request.max_tokens.unwrap_or(DEFAULT_MAX_TOKENS)),
        );
        // Always ask for a stream: the vendor's non-streaming reply is a single
        // JSON document, while the gateway's aggregation path already knows how to
        // assemble frames. Sending `stream: false` for a non-streaming caller would
        // need a second response-shape reader for no benefit.
        body.insert("stream".into(), json!(true));
        if let Some(system) = system {
            body.insert("system".into(), json!(system));
        }
        body.insert("messages".into(), Value::Array(messages));
        if let Some(temperature) = request.temperature {
            body.insert("temperature".into(), json!(temperature));
        }
        if let Some(tools) = request.tools.as_deref().filter(|tools| !tools.is_empty()) {
            body.insert("tools".into(), Value::Array(build_tools(tools)));
        }
        Ok(Value::Object(body))
    }

    /// Read one Anthropic stream event.
    ///
    /// The vendor sends named events:
    ///
    /// ```text
    /// event: content_block_delta
    /// data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hi"}}
    /// ```
    ///
    /// Text deltas are incremental (never cumulative), so `cumulative` stays false.
    /// `input_json_delta` carries a *fragment* of the tool arguments across several
    /// events, which a stateless `read` cannot join: it reports the call from
    /// `content_block_start` (id, name) with whatever `input` that frame carried,
    /// and a `message_delta` with `stop_reason` ends the turn. Streaming callers
    /// use [`Self::read_stream`] instead, which accumulates the fragments and
    /// forwards them as OpenAI tool-call argument deltas; the aggregator joins
    /// them into the complete call.
    fn read(&self, frame: &Value) -> Result<Option<Frame>, String> {
        // The event name arrives under a reserved key from the aggregator; the same
        // value is also in the JSON's `type`, and the two agree. Prefer the JSON
        // because a proxy in front of the vendor may summarize the event line.
        let kind = frame.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "content_block_delta" => {
                let delta = frame.get("delta").ok_or_else(|| "NO_DELTA".to_owned())?;
                match delta.get("type").and_then(Value::as_str) {
                    Some("text_delta") => {
                        let text = delta.get("text").and_then(Value::as_str).unwrap_or("");
                        if text.is_empty() {
                            // An explicitly empty delta carries nothing; the caller
                            // is told there is no assistant output in this frame.
                            return Ok(None);
                        }
                        Ok(Some(Frame {
                            text: Some(text.to_owned()),
                            cumulative: false,
                            tool_calls: Vec::new(),
                            finish_reason: None,
                            usage: None,
                        }))
                    }
                    // `input_json_delta` fragments and `thinking_delta` blocks are
                    // not representable in what this adapter reports. Returning
                    // `None` is the honest answer: the frame carried no assistant
                    // *text*, and it is not a contradiction of the protocol.
                    _ => Ok(None),
                }
            }
            "content_block_start" => {
                let block = frame
                    .get("content_block")
                    .ok_or_else(|| "NO_BLOCK".to_owned())?;
                if block.get("type").and_then(Value::as_str) == Some("tool_use") {
                    let name = block
                        .get("name")
                        .and_then(Value::as_str)
                        .ok_or_else(|| "TOOL_WITHOUT_NAME".to_owned())?;
                    let id = block.get("id").and_then(Value::as_str).unwrap_or("");
                    let input = block.get("input").cloned().unwrap_or_else(|| json!({}));
                    Ok(Some(Frame {
                        text: None,
                        cumulative: false,
                        tool_calls: vec![json!({
                            "id": id,
                            "type": "function",
                            "function": {
                                "name": name,
                                "arguments": input.to_string(),
                            },
                        })],
                        finish_reason: None,
                        usage: None,
                    }))
                } else {
                    // A text block start announces a new block and carries no
                    // output of its own.
                    Ok(None)
                }
            }
            "message_delta" => {
                let delta = frame.get("delta");
                let reason = delta
                    .and_then(|delta| delta.get("stop_reason"))
                    .and_then(Value::as_str);
                // Anthropic reports usage on this event, in `usage.output_tokens`;
                // its input count arrives once on `message_start`.
                let usage = delta
                    .and_then(|delta| delta.get("usage"))
                    .and_then(read_usage);
                match (reason, usage) {
                    (None, None) => Ok(None),
                    _ => Ok(Some(Frame {
                        text: None,
                        cumulative: false,
                        tool_calls: Vec::new(),
                        finish_reason: reason.map(stop_reason),
                        usage,
                    })),
                }
            }
            "message_start" => {
                // Carries the input token count and the model the vendor actually
                // used. Neither is assistant text, but the usage must be reported
                // or the caller's accounting misses every prompt's input.
                let usage = frame
                    .get("message")
                    .and_then(|message| message.get("usage"))
                    .and_then(read_usage);
                match usage {
                    None => Ok(None),
                    Some(usage) => Ok(Some(Frame {
                        text: None,
                        cumulative: false,
                        tool_calls: Vec::new(),
                        finish_reason: None,
                        usage: Some(usage),
                    })),
                }
            }
            "error" => {
                // The vendor reports a mid-stream failure as an event. Treating it
                // as "no output" would present a truncated answer as complete.
                Err("UPSTREAM_STREAM_ERROR".to_owned())
            }
            // `message_stop`, `ping`, and any future event: no assistant output.
            _ => Ok(None),
        }
    }

    /// Read one frame with per-stream state: assembles streamed tool arguments.
    ///
    /// Anthropic announces a `tool_use` block in `content_block_start` with an
    /// empty `input`, then sends the arguments as `input_json_delta` fragments
    /// keyed by the vendor's content-block index. This method opens a
    /// [`super::ToolBlock`] on the start frame and forwards every non-empty
    /// `partial_json` fragment as an OpenAI tool-call delta
    /// (`{index, function: {arguments}}`), which the client or the aggregator
    /// concatenates. Everything else is delegated to [`Self::read`].
    fn read_stream(
        &self,
        frame: &Value,
        state: &mut super::StreamState,
    ) -> Result<Option<Frame>, String> {
        let kind = frame.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "content_block_start" => {
                let block = frame
                    .get("content_block")
                    .ok_or_else(|| "NO_BLOCK".to_owned())?;
                if block.get("type").and_then(Value::as_str) != Some("tool_use") {
                    return self.read(frame);
                }
                let name = block
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "TOOL_WITHOUT_NAME".to_owned())?;
                let id = block.get("id").and_then(Value::as_str).unwrap_or("");
                let block_index = frame.get("index").and_then(Value::as_u64).unwrap_or(0);
                let openai_index = state.tool_blocks.len() as u64;
                // A start frame normally carries an empty `input` (`{}`). If a
                // vendor pre-filled it, keep that text as the first arguments so
                // the assembled JSON does not lose it.
                let seeded = block
                    .get("input")
                    .filter(|input| input.as_object().is_some_and(|map| !map.is_empty()))
                    .map(Value::to_string)
                    .unwrap_or_default();
                state.tool_blocks.push(super::ToolBlock {
                    block: block_index,
                    index: openai_index,
                    id: id.to_owned(),
                    name: name.to_owned(),
                    arguments: seeded.clone(),
                });
                Ok(Some(Frame {
                    text: None,
                    cumulative: false,
                    tool_calls: vec![json!({
                        "index": openai_index,
                        "id": id,
                        "type": "function",
                        "function": {"name": name, "arguments": seeded},
                    })],
                    finish_reason: None,
                    usage: None,
                }))
            }
            "content_block_delta" => {
                let delta = frame.get("delta").ok_or_else(|| "NO_DELTA".to_owned())?;
                if delta.get("type").and_then(Value::as_str) != Some("input_json_delta") {
                    return self.read(frame);
                }
                let fragment = delta
                    .get("partial_json")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if fragment.is_empty() {
                    return Ok(None);
                }
                let block_index = frame.get("index").and_then(Value::as_u64).unwrap_or(0);
                let Some(block) = state
                    .tool_blocks
                    .iter_mut()
                    .find(|block| block.block == block_index)
                else {
                    // Arguments for a block that was never announced cannot be
                    // attached to a call: sending them under index 0 would put
                    // them on a different tool. Refuse the frame instead.
                    return Err("TOOL_BLOCK_NOT_STARTED".to_owned());
                };
                block.arguments.push_str(fragment);
                Ok(Some(Frame {
                    text: None,
                    cumulative: false,
                    tool_calls: vec![json!({
                        "index": block.index,
                        "function": {"arguments": fragment},
                    })],
                    finish_reason: None,
                    usage: None,
                }))
            }
            _ => self.read(frame),
        }
    }
}

/// Anthropic's `usage` object maps onto the canonical one.
///
/// `input_tokens` counts only *uncached* prompt tokens; the cache counters are
/// separate. `prompt_includes_cache` stays false so an aggregate adds them back
/// instead of double-counting.
fn read_usage(usage: &Value) -> Option<gateway_domain::Usage> {
    let input = usage.get("input_tokens").and_then(Value::as_u64);
    let output = usage.get("output_tokens").and_then(Value::as_u64);
    if input.is_none() && output.is_none() {
        return None;
    }
    Some(gateway_domain::Usage {
        input_tokens: input,
        output_tokens: output,
        total_tokens: match (input, output) {
            (Some(input), Some(output)) => Some(input + output),
            _ => None,
        },
        cache_read_tokens: usage.get("cache_read_input_tokens").and_then(Value::as_u64),
        cache_write_tokens: usage
            .get("cache_creation_input_tokens")
            .and_then(Value::as_u64),
        prompt_includes_cache: false,
        // Anthropic folds thinking into `output_tokens` and reports no separate
        // figure, so there is nothing honest to record here.
        reasoning_tokens: None,
    })
}

/// The vendor's stop reasons are not the canonical ones.
///
/// `end_turn` and `stop_sequence` both mean "the model finished"; the canonical
/// vocabulary calls that `stop`. `max_tokens` and `tool_use` are already the
/// canonical spellings, and `refusal` is reported as `content_filter` so a caller
/// branching on the canonical set sees a value it knows.
fn stop_reason(reason: &str) -> String {
    match reason {
        "end_turn" | "stop_sequence" | "pause_turn" => "stop".to_owned(),
        "refusal" => "content_filter".to_owned(),
        other => other.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gateway_domain::{FunctionCall, FunctionDefinition, ToolCall, ToolType};
    use serde_json::json;

    fn request(messages: Vec<ChatMessage>) -> CanonicalRequest {
        CanonicalRequest {
            model: "claude-3-5-sonnet-latest".into(),
            messages,
            stream: true,
            max_tokens: None,
            temperature: None,
            tools: None,
            ..Default::default()
        }
    }

    fn text(role: &str, content: &str) -> ChatMessage {
        ChatMessage {
            role: role.into(),
            content: MessageContent::Text(content.into()),
            ..Default::default()
        }
    }

    /// An image part keeps its order inside the turn and becomes the vendor's
    /// own block: inline bytes as `base64`, a remote location as `url`.
    #[test]
    fn an_image_part_becomes_the_vendors_own_block() {
        let body = Anthropic
            .build(
                &request(vec![ChatMessage {
                    role: "user".into(),
                    content: MessageContent::Parts(vec![
                        gateway_domain::ContentPart::Text("what is this?".into()),
                        gateway_domain::ContentPart::Image {
                            url: "data:image/png;base64,AAAA".into(),
                            detail: Some("low".into()),
                        },
                        gateway_domain::ContentPart::Image {
                            url: "https://example.invalid/cat.jpg".into(),
                            detail: None,
                        },
                    ]),
                    ..Default::default()
                }]),
                None,
                None,
            )
            .unwrap();
        let blocks = body["messages"][0]["content"].as_array().unwrap();
        assert_eq!(blocks[0], json!({"type": "text", "text": "what is this?"}));
        assert_eq!(
            blocks[1],
            json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AAAA"}})
        );
        assert_eq!(
            blocks[2],
            json!({"type": "image", "source": {"type": "url", "url": "https://example.invalid/cat.jpg"}})
        );
        // OpenAI's `detail` hint has no Anthropic equivalent; it is not invented
        // into a vendor field.
        assert!(blocks[1]["source"].get("detail").is_none());
    }

    #[test]
    fn this_adapter_claims_image_support_so_the_host_lets_pictures_through() {
        assert!(Anthropic.accepts_images());
        // Every other built-in adapter rebuilds the body from text, so the host
        // refuses an image instead of silently dropping it.
        assert!(!gateway_relay_adapters_text_only_guard());
    }

    /// A helper that keeps the assertion above honest without reaching into
    /// another adapter's private state.
    fn gateway_relay_adapters_text_only_guard() -> bool {
        match super::super::builtin("accio") {
            Some(adapter) => adapter.accepts_images(),
            None => true,
        }
    }

    #[test]
    fn system_message_is_lifted_out_of_the_turn_list() {
        let body = Anthropic
            .build(
                &request(vec![
                    text("system", "Be brief."),
                    text("user", "Hi"),
                    text("assistant", "Hello"),
                ]),
                None,
                None,
            )
            .unwrap();
        assert_eq!(body["system"], "Be brief.");
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0]["role"], "user");
        assert_eq!(messages[0]["content"][0]["text"], "Hi");
        assert_eq!(messages[1]["role"], "assistant");
    }

    #[test]
    fn every_request_asks_for_a_stream_and_supplies_max_tokens() {
        // `max_tokens` is mandatory upstream even though the canonical request
        // treats it as optional; omitting it would be a 400 from the vendor that
        // looks like a gateway bug.
        let body = Anthropic
            .build(&request(vec![text("user", "Hi")]), None, None)
            .unwrap();
        assert_eq!(body["stream"], true);
        assert_eq!(body["max_tokens"], DEFAULT_MAX_TOKENS);
        assert_eq!(body["model"], "claude-3-5-sonnet-latest");
    }

    #[test]
    fn a_caller_supplied_max_tokens_and_temperature_are_honoured() {
        let mut request = request(vec![text("user", "Hi")]);
        request.max_tokens = Some(64);
        request.temperature = Some(0.25);
        let body = Anthropic.build(&request, None, None).unwrap();
        assert_eq!(body["max_tokens"], 64);
        assert_eq!(body["temperature"], 0.25);
    }

    #[test]
    fn consecutive_same_role_turns_are_merged() {
        // Anthropic rejects two user turns in a row, so a client that sends them
        // must not have its request refused by the vendor for a shape the gateway
        // could have normalised.
        let body = Anthropic
            .build(
                &request(vec![text("user", "one"), text("user", "two")]),
                None,
                None,
            )
            .unwrap();
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0]["content"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn tool_results_become_user_blocks_keyed_by_call_id() {
        let tool = ChatMessage {
            role: "tool".into(),
            content: MessageContent::Text("42".into()),
            tool_call_id: Some("call_1".into()),
            ..Default::default()
        };
        let body = Anthropic
            .build(&request(vec![text("user", "weather?"), tool]), None, None)
            .unwrap();
        let messages = body["messages"].as_array().unwrap();
        // The tool result joins the preceding user turn rather than starting a new
        // role the vendor does not accept.
        assert_eq!(messages.len(), 1);
        let blocks = messages[0]["content"].as_array().unwrap();
        assert_eq!(blocks[1]["type"], "tool_result");
        assert_eq!(blocks[1]["tool_use_id"], "call_1");
        assert_eq!(blocks[1]["content"], "42");
    }

    #[test]
    fn an_assistant_tool_call_becomes_a_tool_use_block_with_parsed_input() {
        let assistant = ChatMessage {
            role: "assistant".into(),
            content: MessageContent::Absent,
            tool_calls: Some(vec![ToolCall {
                id: "call_9".into(),
                r#type: ToolType::Function,
                function: FunctionCall {
                    name: "lookup".into(),
                    arguments: r#"{"city":"Paris"}"#.into(),
                },
            }]),
            ..Default::default()
        };
        let body = Anthropic
            .build(
                &request(vec![text("user", "weather?"), assistant]),
                None,
                None,
            )
            .unwrap();
        let block = &body["messages"][1]["content"][0];
        assert_eq!(block["type"], "tool_use");
        assert_eq!(block["id"], "call_9");
        assert_eq!(block["name"], "lookup");
        // An object, not the OpenAI shape's JSON string.
        assert_eq!(block["input"]["city"], "Paris");
    }

    #[test]
    fn malformed_tool_arguments_are_preserved_rather_than_dropped() {
        // A string that is not JSON cannot become `input`; dropping it would lose
        // what the model said, and inventing `{}` would silently change the call.
        let assistant = ChatMessage {
            role: "assistant".into(),
            content: MessageContent::Absent,
            tool_calls: Some(vec![ToolCall {
                id: "call_1".into(),
                r#type: ToolType::Function,
                function: FunctionCall {
                    name: "lookup".into(),
                    arguments: "not-json".into(),
                },
            }]),
            ..Default::default()
        };
        let body = Anthropic
            .build(&request(vec![text("user", "go"), assistant]), None, None)
            .unwrap();
        assert_eq!(
            body["messages"][1]["content"][0]["input"]["__raw_arguments"],
            "not-json"
        );
    }

    #[test]
    fn tool_definitions_use_input_schema() {
        let mut request = request(vec![text("user", "Hi")]);
        request.tools = Some(vec![ToolDefinition {
            r#type: ToolType::Function,
            function: FunctionDefinition {
                name: "lookup".into(),
                description: Some("Look something up".into()),
                parameters: match json!({"type":"object","properties":{"q":{"type":"string"}}}) {
                    Value::Object(map) => Some(map),
                    _ => unreachable!("object literal"),
                },
                strict: None,
            },
        }]);
        let body = Anthropic.build(&request, None, None).unwrap();
        let tool = &body["tools"][0];
        assert_eq!(tool["name"], "lookup");
        assert_eq!(tool["description"], "Look something up");
        assert!(tool.get("input_schema").is_some());
        assert!(tool.get("parameters").is_none());
    }

    #[test]
    fn a_request_with_no_turns_is_rejected_rather_than_filled_in() {
        // The vendor answers an empty request with an error about content; failing
        // here names the real problem instead.
        let empty = Anthropic.build(&request(vec![]), None, None);
        assert_eq!(empty.unwrap_err(), "EMPTY_PROMPT");

        // A system-only conversation is also nothing to answer. Substituting a turn
        // such as "Continue." would be the gateway inventing message content, so it
        // is refused instead.
        let system_only = Anthropic.build(
            &request(vec![text("system", "only a system note")]),
            None,
            None,
        );
        assert_eq!(system_only.unwrap_err(), "EMPTY_PROMPT");
    }

    #[test]
    fn text_deltas_are_incremental_and_not_cumulative() {
        let frame = json!({
            "type": "content_block_delta",
            "index": 0,
            "delta": {"type": "text_delta", "text": "Hel"}
        });
        let read = Anthropic.read(&frame).unwrap().unwrap();
        assert_eq!(read.text.as_deref(), Some("Hel"));
        // A cumulative flag here would make the aggregator keep only the latest
        // frame's text and throw away earlier chunks.
        assert!(!read.cumulative);
    }

    #[test]
    fn a_ping_or_message_stop_carries_no_output() {
        assert!(Anthropic.read(&json!({"type": "ping"})).unwrap().is_none());
        assert!(Anthropic
            .read(&json!({"type": "message_stop"}))
            .unwrap()
            .is_none());
    }

    #[test]
    fn tool_use_start_reports_a_canonical_tool_call() {
        let frame = json!({
            "type": "content_block_start",
            "index": 1,
            "content_block": {"type": "tool_use", "id": "toolu_1", "name": "lookup", "input": {}}
        });
        let read = Anthropic.read(&frame).unwrap().unwrap();
        assert_eq!(read.tool_calls.len(), 1);
        assert_eq!(read.tool_calls[0]["id"], "toolu_1");
        assert_eq!(read.tool_calls[0]["function"]["name"], "lookup");
        assert_eq!(read.tool_calls[0]["function"]["arguments"], "{}");
    }

    #[test]
    fn streamed_tool_arguments_are_accumulated_across_frames() {
        use super::super::StreamState;
        let mut state = StreamState::default();
        // A text block at index 0 comes first; the tool block is index 1 but
        // maps to OpenAI tool index 0.
        let start = json!({
            "type": "content_block_start",
            "index": 1,
            "content_block": {"type": "tool_use", "id": "toolu_1", "name": "lookup", "input": {}}
        });
        let head = Anthropic.read_stream(&start, &mut state).unwrap().unwrap();
        assert_eq!(head.tool_calls[0]["index"], 0);
        assert_eq!(head.tool_calls[0]["id"], "toolu_1");
        assert_eq!(head.tool_calls[0]["function"]["name"], "lookup");
        // The announced call carries no arguments yet; the fragments follow.
        assert_eq!(head.tool_calls[0]["function"]["arguments"], "");

        let part = json!({
            "type": "content_block_delta",
            "index": 1,
            "delta": {"type": "input_json_delta", "partial_json": "{\"city\":"}
        });
        let a = Anthropic.read_stream(&part, &mut state).unwrap().unwrap();
        assert_eq!(a.tool_calls[0]["index"], 0);
        assert_eq!(a.tool_calls[0]["function"]["arguments"], "{\"city\":");
        let part2 = json!({
            "type": "content_block_delta",
            "index": 1,
            "delta": {"type": "input_json_delta", "partial_json": "\"Paris\"}"}
        });
        let b = Anthropic.read_stream(&part2, &mut state).unwrap().unwrap();
        assert_eq!(b.tool_calls[0]["function"]["arguments"], "\"Paris\"}");
        assert_eq!(state.tool_blocks[0].arguments, "{\"city\":\"Paris\"}");
        // A block stop contributes nothing and does not lose the assembly.
        let stop = json!({"type": "content_block_stop", "index": 1});
        assert!(Anthropic.read_stream(&stop, &mut state).unwrap().is_none());
    }

    #[test]
    fn tool_argument_fragments_for_an_unannounced_block_are_refused() {
        use super::super::StreamState;
        let mut state = StreamState::default();
        let orphan = json!({
            "type": "content_block_delta",
            "index": 3,
            "delta": {"type": "input_json_delta", "partial_json": "{}"}
        });
        assert!(Anthropic.read_stream(&orphan, &mut state).is_err());
    }

    #[test]
    fn a_second_tool_block_maps_to_the_next_openai_index() {
        use super::super::StreamState;
        let mut state = StreamState::default();
        for (block, name) in [(1u64, "a"), (2u64, "b")] {
            let start = json!({
                "type": "content_block_start",
                "index": block,
                "content_block": {"type": "tool_use", "id": format!("t{block}"), "name": name, "input": {}}
            });
            let read = Anthropic.read_stream(&start, &mut state).unwrap().unwrap();
            assert_eq!(read.tool_calls[0]["index"], block - 1);
        }
        let delta = json!({
            "type": "content_block_delta",
            "index": 2,
            "delta": {"type": "input_json_delta", "partial_json": "{\"x\":1}"}
        });
        let read = Anthropic.read_stream(&delta, &mut state).unwrap().unwrap();
        assert_eq!(read.tool_calls[0]["index"], 1);
    }

    #[test]
    fn a_tool_use_without_a_name_is_an_error_not_a_nameless_call() {
        let frame = json!({
            "type": "content_block_start",
            "content_block": {"type": "tool_use", "id": "toolu_1"}
        });
        assert!(Anthropic.read(&frame).is_err());
    }

    #[test]
    fn stop_reasons_are_translated_to_the_canonical_vocabulary() {
        let frame = json!({
            "type": "message_delta",
            "delta": {"stop_reason": "end_turn"}
        });
        let read = Anthropic.read(&frame).unwrap().unwrap();
        assert_eq!(read.finish_reason.as_deref(), Some("stop"));

        let tool = json!({
            "type": "message_delta",
            "delta": {"stop_reason": "tool_use"}
        });
        assert_eq!(
            Anthropic
                .read(&tool)
                .unwrap()
                .unwrap()
                .finish_reason
                .as_deref(),
            Some("tool_use")
        );

        // A refusal is a content filter in the canonical set, not a new value a
        // caller has never seen.
        let refusal = json!({
            "type": "message_delta",
            "delta": {"stop_reason": "refusal"}
        });
        assert_eq!(
            Anthropic
                .read(&refusal)
                .unwrap()
                .unwrap()
                .finish_reason
                .as_deref(),
            Some("content_filter")
        );
    }

    #[test]
    fn usage_is_reported_from_both_events_that_carry_it() {
        let start = json!({
            "type": "message_start",
            "message": {"usage": {"input_tokens": 12, "output_tokens": 0}}
        });
        let usage = Anthropic.read(&start).unwrap().unwrap().usage.unwrap();
        assert_eq!(usage.input_tokens, Some(12));

        let delta = json!({
            "type": "message_delta",
            "delta": {"stop_reason": "end_turn", "usage": {"output_tokens": 34}}
        });
        let usage = Anthropic.read(&delta).unwrap().unwrap().usage.unwrap();
        assert_eq!(usage.output_tokens, Some(34));

        // Anthropic's input_tokens excludes cached prompt tokens, and the cache
        // counters come through under their own names.
        let cached = json!({
            "type": "message_start",
            "message": {"usage": {
                "input_tokens": 12,
                "cache_read_input_tokens": 300,
                "cache_creation_input_tokens": 50
            }}
        });
        let usage = Anthropic.read(&cached).unwrap().unwrap().usage.unwrap();
        assert_eq!(usage.input_tokens, Some(12));
        assert_eq!(usage.cache_read_tokens, Some(300));
        assert_eq!(usage.cache_write_tokens, Some(50));
        assert!(!usage.prompt_includes_cache);
    }

    #[test]
    fn a_mid_stream_error_event_is_a_failure_not_an_empty_frame() {
        // Treating this as "no output" would present a truncated answer as
        // complete, which is the exact failure mode the aggregator exists to avoid.
        let frame = json!({
            "type": "error",
            "error": {"type": "overloaded_error", "message": "Overloaded"}
        });
        assert!(Anthropic.read(&frame).is_err());
    }

    #[test]
    fn the_credential_never_appears_in_the_body() {
        // The key belongs in a header, set by the host. An adapter that wrote it
        // into the JSON would leak it into any log that records the body.
        let body = Anthropic
            .build(&request(vec![text("user", "Hi")]), Some("sk-secret"), None)
            .unwrap();
        assert!(!body.to_string().contains("sk-secret"));
    }
}
