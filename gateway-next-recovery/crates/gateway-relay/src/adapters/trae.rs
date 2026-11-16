//! Trae SOLO — the official client's private LLM relay.
//!
//! Reference: `aigw2/crates/aigw-relay/src/trae.rs`, itself based on
//! `_refs/JeffHu0912-trae2api`.
//!
//! The upstream accepts only its own envelope: `function="solo_work_lite"`,
//! the model duplicated into `config_name`, message content as arrays of
//! `{type:text,text:…}`, and tool parameter schemas as JSON *strings*. Those are
//! representation differences, not new message content, so the adapter may
//! restructure them.
//!
//! The reply is a custom SSE stream: `event: output` carries text deltas,
//! `token_usage` carries counters, `done` the finish reason, and `error` a
//! failure that can arrive with HTTP 200. Reasoning content is separate and
//! excluded from the answer.

use super::{Frame, PlatformAdapter};
use gateway_domain::{CanonicalRequest, MessageContent, Usage};
use serde_json::{json, Value};

pub struct Trae;

const FUNCTION: &str = "solo_work_lite";
const DEFAULT_MODEL: &str = "GLM-5.3";

impl PlatformAdapter for Trae {
    fn id(&self) -> &'static str {
        "trae"
    }

    fn headers(&self, _request: &CanonicalRequest, secret: Option<&str>) -> Vec<(String, String)> {
        // Trae does not use Bearer: the platform rejects it with a 401 that does
        // not say the scheme was wrong. The host passes the same vault-resolved
        // credential to the adapter, which emits the exact header it expects.
        let Some(secret) = secret.filter(|value| !value.is_empty()) else {
            return Vec::new();
        };
        let token = if secret
            .trim_start()
            .to_ascii_lowercase()
            .starts_with("cloud-ide-jwt ")
        {
            // Tolerate the value already carrying its scheme, so a token copied
            // from a request dump still works.
            secret.trim().to_owned()
        } else {
            format!("Cloud-IDE-JWT {}", secret.trim())
        };
        vec![("Authorization".to_owned(), token)]
    }

    fn build(
        &self,
        request: &CanonicalRequest,
        _secret: Option<&str>,
        _prepared: Option<&Value>,
    ) -> Result<Value, String> {
        let model = if request.model.trim().is_empty() {
            DEFAULT_MODEL.to_owned()
        } else {
            request.model.trim().to_owned()
        };
        let mut messages = Vec::new();
        for message in &request.messages {
            let text = match &message.content {
                MessageContent::Text(text) => text.clone(),
                _ => continue,
            };
            // The platform only accepts text parts as an array. Multi-part and
            // absent content are skipped rather than turned into fake text.
            if text.is_empty() {
                continue;
            }
            messages.push(json!({
                "role": message.role,
                "content": [{"type": "text", "text": text}],
            }));
        }
        // Tool schemas are strings on the wire. The gateway never executes
        // them; this is only a representation change for transport.
        {
            let mut wire_tools = Vec::new();
            if let Some(tools) = &request.tools {
                for tool in tools {
                    wire_tools.push(json!({
                        "type": "function",
                        "function": {
                            "name": tool.function.name,
                            "description": tool.function.description,
                            // serde_json::Value → compact JSON string.
                            "parameters": serde_json::to_string(&tool.function.parameters)
                                .unwrap_or_else(|_| "{}".into()),
                        },
                    }));
                }
            }
            let mut body = json!({
                "function": FUNCTION,
                "model": model,
                "config_name": model,
                "messages": messages,
                "stream": true,
            });
            if !wire_tools.is_empty() {
                body["tools"] = json!(wire_tools);
            }
            Ok(body)
        }
    }

    fn read(&self, frame: &Value) -> Result<Option<Frame>, String> {
        let event = frame
            .get("__event")
            .or_else(|| frame.get("event"))
            .and_then(Value::as_str)
            .unwrap_or("");
        match event {
            "error" => return Err("UPSTREAM_IN_STREAM_ERROR".into()),
            "output" => {
                let reasoning = frame
                    .get("reasoning_content")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let text = frame.get("response").and_then(Value::as_str).unwrap_or("");
                if text.is_empty() {
                    // A reasoning-only frame contributes nothing to the answer.
                    let _ = reasoning;
                    return Ok(None);
                }
                return Ok(Some(Frame {
                    text: Some(text.to_owned()),
                    cumulative: false,
                    ..Frame::default()
                }));
            }
            "token_usage" => {
                let usage = frame.get("usage").unwrap_or(frame);
                let input = usage
                    .get("prompt_tokens")
                    .or_else(|| usage.get("input_tokens"))
                    .and_then(Value::as_u64);
                let output = usage
                    .get("completion_tokens")
                    .or_else(|| usage.get("output_tokens"))
                    .and_then(Value::as_u64);
                if input.is_some() || output.is_some() {
                    return Ok(Some(Frame {
                        usage: Some(Usage {
                            input_tokens: input,
                            output_tokens: output,
                            total_tokens: None,
                        }),
                        ..Frame::default()
                    }));
                }
            }
            "done" => {
                return Ok(Some(Frame {
                    finish_reason: frame
                        .get("finish_reason")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .or_else(|| Some("stop".into())),
                    ..Frame::default()
                }));
            }
            _ => {}
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gateway_domain::{ChatMessage, MessageContent};

    fn request() -> CanonicalRequest {
        CanonicalRequest {
            model: "GLM-5.3".into(),
            messages: vec![ChatMessage {
                role: "user".into(),
                content: MessageContent::Text("hello".into()),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn the_body_is_solo_shaped() {
        let body = Trae.build(&request(), None, None).unwrap();
        assert_eq!(body["function"], FUNCTION);
        assert_eq!(body["model"], "GLM-5.3");
        assert_eq!(body["config_name"], "GLM-5.3");
        assert_eq!(body["stream"], true);
        assert_eq!(body["messages"][0]["content"][0]["type"], "text");
        assert_eq!(body["messages"][0]["content"][0]["text"], "hello");
        // Nothing OpenAI-shaped leaked through.
        assert!(body.get("max_tokens").is_none());
    }

    #[test]
    fn stream_events_map_to_answer_usage_and_finish() {
        let output = json!({"__event": "output", "response": "Hel", "reasoning_content": "think"});
        let read = Trae.read(&output).unwrap().unwrap();
        assert_eq!(read.text.as_deref(), Some("Hel"));
        assert!(!read.cumulative);

        // A reasoning-only frame contributes no answer text.
        let reasoning = json!({"__event": "output", "reasoning_content": "think"});
        assert!(Trae.read(&reasoning).unwrap().is_none());

        let usage = json!({"__event": "token_usage", "usage": {"prompt_tokens": 5, "completion_tokens": 2}});
        let read = Trae.read(&usage).unwrap().unwrap();
        assert_eq!(read.usage.unwrap().input_tokens, Some(5));

        let done = json!({"__event": "done", "finish_reason": "stop"});
        assert_eq!(
            Trae.read(&done).unwrap().unwrap().finish_reason.as_deref(),
            Some("stop")
        );
        assert!(Trae.read(&json!({"__event": "error"})).is_err());
    }
}
