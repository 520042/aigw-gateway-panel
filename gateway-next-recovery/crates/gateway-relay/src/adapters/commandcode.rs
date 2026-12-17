//! Command Code — an AI SDK v5 style NDJSON upstream.
//!
//! Reference: `aigw2/crates/aigw-relay/src/commandcode.rs`, aligned with
//! Agent2API's `commandcode_outbound.rs`.
//!
//! Three differences from a passthrough source:
//! 1. The body is `{config, params:{...}}`, with `system` lifted out of
//!    `messages` and always present (the upstream requires the field even when
//!    empty — a space placeholder is used).
//! 2. The response is `application/x-ndjson`: one JSON object per line, no
//!    `data:` prefix, and **HTTP is always 200** — auth failures, rate limits and
//!    exhausted credit arrive as `{"type":"error"}` inside the stream.
//! 3. Events are AI SDK v5 shaped: `text-delta`, `reasoning-delta`, `tool-call`,
//!    `finish-step`/`finish`, `error`. The gateway only transports tool calls.
//!
//! The NDJSON framing is declared through
//! [`PlatformAdapter::extra_content_types`] and [`PlatformAdapter::is_ndjson`];
//! the host feeds each line to `read` exactly as it would an SSE frame.

use super::{Frame, PlatformAdapter};
use gateway_domain::{CanonicalRequest, MessageContent};
use serde_json::{json, Value};

pub struct CommandCode;

const PROTOCOL_VERSION: &str = "1.53.1";
const CLI_USER_AGENT: &str = "cli";
const CLI_ENVIRONMENT: &str = "production";

/// The platforms' keys start with `user_`. This is the only local check; sending
/// a wrongly shaped key returns an opaque 401 that reads like an expired login,
/// so a caller would waste time re-authorising instead of replacing the key.
pub fn key_shape_ok(key: &str) -> bool {
    let Some(rest) = key.trim().strip_prefix("user_") else {
        return false;
    };
    !rest.is_empty()
        && rest
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

impl PlatformAdapter for CommandCode {
    fn id(&self) -> &'static str {
        "commandcode"
    }

    fn eof_completes_stream(&self) -> bool {
        // The wire format is AI SDK NDJSON events, not OpenAI chunks. Forwarding it verbatim would hand the
        // caller frames it cannot parse, so every request goes through the
        // adapter's read path and is re-emitted as OpenAI frames.
        true
    }

    fn headers(&self, _request: &CanonicalRequest, secret: Option<&str>) -> Vec<(String, String)> {
        // The upstream identifies its CLI client from this group; the reference
        // sends all three on every request.
        let _ = secret;
        vec![
            ("user-agent".to_owned(), CLI_USER_AGENT.to_owned()),
            (
                "x-command-code-version".to_owned(),
                PROTOCOL_VERSION.to_owned(),
            ),
            ("x-cli-environment".to_owned(), CLI_ENVIRONMENT.to_owned()),
        ]
    }

    fn extra_content_types(&self) -> &'static [&'static str] {
        &["application/x-ndjson"]
    }

    fn is_ndjson(&self) -> bool {
        true
    }

    fn build(
        &self,
        request: &CanonicalRequest,
        secret: Option<&str>,
        _prepared: Option<&Value>,
    ) -> Result<Value, String> {
        // Fail before the request leaves: a wrongly shaped key would come back
        // as an opaque 401 that reads like an expired login.
        if let Some(key) = secret.filter(|value| !value.is_empty()) {
            if !key_shape_ok(key) {
                return Err("COMMANDCODE_KEY_SHAPE_INVALID".to_owned());
            }
        }
        let mut params = serde_json::Map::new();
        params.insert("model".into(), json!(request.model));
        // The platform treats `system` as a separate field and requires it to
        // exist. A space keeps the shape valid when the caller sent none.
        let mut system = Vec::new();
        let mut messages = Vec::new();
        for message in &request.messages {
            if message.role == "system" || message.role == "developer" {
                if let MessageContent::Text(text) = &message.content {
                    if !text.is_empty() {
                        system.push(json!({"type": "text", "text": text}));
                    }
                }
                continue;
            }
            let content = match &message.content {
                MessageContent::Text(text) => Value::String(text.clone()),
                _ => continue,
            };
            messages.push(json!({"role": message.role, "content": content}));
        }
        if system.is_empty() {
            system.push(json!({"type": "text", "text": " "}));
        }
        params.insert("system".into(), json!(system));
        params.insert("messages".into(), json!(messages));
        // The upstream only answers as a stream.
        params.insert("stream".into(), json!(true));
        if let Some(max_tokens) = request.max_tokens {
            params.insert("max_tokens".into(), json!(max_tokens));
        }
        if let Some(temperature) = request.temperature {
            params.insert("temperature".into(), json!(temperature));
        }
        if let Some(tools) = &request.tools {
            params.insert(
                "tools".into(),
                serde_json::to_value(tools).unwrap_or(Value::Null),
            );
        }
        Ok(json!({"config": {}, "params": Value::Object(params)}))
    }

    fn read(&self, frame: &Value) -> Result<Option<Frame>, String> {
        // A business failure is delivered as a normal event with HTTP 200.
        if frame.get("type").and_then(Value::as_str) == Some("error") {
            return Err("UPSTREAM_IN_STREAM_ERROR".into());
        }
        let kind = frame.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "text-delta" => {
                let text = frame
                    .get("text")
                    .or_else(|| frame.get("delta"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if text.is_empty() {
                    Ok(None)
                } else {
                    Ok(Some(Frame {
                        text: Some(text.to_owned()),
                        cumulative: false,
                        ..Frame::default()
                    }))
                }
            }
            "reasoning-delta" => {
                // Reasoning is not the answer.
                Ok(None)
            }
            "tool-call" => {
                // The platform gives the whole call at once. Pass it through;
                // the gateway transports tool calls but never executes them.
                let call = frame.get("toolCall").or_else(|| frame.get("tool_call"));
                Ok(call.cloned().map(|call| Frame {
                    tool_calls: vec![call],
                    ..Frame::default()
                }))
            }
            "finish" | "finish-step" => {
                let reason = frame
                    .get("finishReason")
                    .or_else(|| frame.get("finish_reason"))
                    .and_then(Value::as_str)
                    .filter(|reason| !reason.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| "stop".into());
                let mut result = Frame {
                    finish_reason: Some(reason),
                    ..Frame::default()
                };
                if let Some(u) = frame.get("usage") {
                    let input = u
                        .get("promptTokens")
                        .or_else(|| u.get("prompt_tokens"))
                        .and_then(Value::as_u64);
                    let output = u
                        .get("completionTokens")
                        .or_else(|| u.get("completion_tokens"))
                        .and_then(Value::as_u64);
                    if input.is_some() || output.is_some() {
                        result.usage = Some(gateway_domain::Usage {
                            input_tokens: input,
                            output_tokens: output,
                            total_tokens: None,
                            ..Default::default()
                        });
                    }
                }
                Ok(Some(result))
            }
            _ => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gateway_domain::{ChatMessage, MessageContent};

    fn request() -> CanonicalRequest {
        CanonicalRequest {
            model: "command-a".into(),
            messages: vec![
                ChatMessage {
                    role: "system".into(),
                    content: MessageContent::Text("be terse".into()),
                    ..Default::default()
                },
                ChatMessage {
                    role: "user".into(),
                    content: MessageContent::Text("hi".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn it_declares_ndjson_not_sse() {
        assert_eq!(CommandCode.extra_content_types(), &["application/x-ndjson"]);
        assert!(CommandCode.is_ndjson());
    }

    #[test]
    fn the_body_is_the_sdk_envelope_with_system_lifted_out() {
        let body = CommandCode.build(&request(), None, None).unwrap();
        assert_eq!(body["config"], json!({}));
        assert_eq!(body["params"]["model"], "command-a");
        assert_eq!(body["params"]["system"][0]["text"], "be terse");
        assert_eq!(body["params"]["messages"][0]["role"], "user");
        assert!(body["params"]["system"]
            .as_array()
            .is_some_and(|all| { all.iter().all(|message| message.get("role").is_none()) }));
        assert_eq!(body["params"]["stream"], true);
    }

    #[test]
    fn events_map_to_answer_reasoning_tool_and_finish() {
        let text = json!({"type": "text-delta", "text": "hi"});
        let read = CommandCode.read(&text).unwrap().unwrap();
        assert_eq!(read.text.as_deref(), Some("hi"));
        assert!(!read.cumulative);
        assert!(CommandCode
            .read(&json!({"type": "reasoning-delta", "text": "think"}))
            .unwrap()
            .is_none());
        let tool = json!({"type": "tool-call", "toolCall": {"id": "c1"}});
        assert_eq!(
            CommandCode.read(&tool).unwrap().unwrap().tool_calls.len(),
            1
        );
        let finish = json!({"type": "finish", "finishReason": "stop"});
        assert_eq!(
            CommandCode
                .read(&finish)
                .unwrap()
                .unwrap()
                .finish_reason
                .as_deref(),
            Some("stop")
        );
        // A 200 response can still be an error event.
        assert!(CommandCode.read(&json!({"type": "error"})).is_err());
    }
}
