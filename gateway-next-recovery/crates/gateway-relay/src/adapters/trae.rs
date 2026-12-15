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
// The reference uses the lowercase name; the platform matches it literally.
const DEFAULT_MODEL: &str = "glm-5.2";
const APP_ID: &str = "6eefa01c-1036-4c7e-9ca5-d891f63bfcd8";
const IDE_VERSION: &str = "0.1.52";
const IDE_VERSION_CODE: &str = "20260811";

/// What a Trae export can tell us about the client identity.
///
/// Three shapes are accepted: a nested `{"auth":…,"account":…}` export (the
/// client's own storage), a flat object, and a bare token.
#[derive(Debug, Default)]
struct Credential {
    token: String,
    uid: String,
    machine_id: String,
    device_id: String,
}

impl Credential {
    fn parse(secret: &str) -> Self {
        let trimmed = secret.trim();
        let stripped = trimmed
            .strip_prefix("Cloud-IDE-JWT ")
            .or_else(|| trimmed.strip_prefix("cloud-ide-jwt "))
            .unwrap_or(trimmed)
            .trim();
        if !stripped.starts_with('{') {
            return Self {
                token: stripped.to_owned(),
                ..Self::default()
            };
        }
        let Ok(value) = serde_json::from_str::<Value>(stripped) else {
            return Self {
                token: stripped.to_owned(),
                ..Self::default()
            };
        };
        let auth = value
            .get("auth")
            .filter(|auth| auth.is_object())
            .unwrap_or(&value);
        let account = value.get("account").filter(|account| account.is_object());
        let pick = |object: &Value, keys: &[&str]| -> String {
            keys.iter()
                .find_map(|key| object.get(*key).and_then(Value::as_str))
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or("")
                .to_owned()
        };
        let mut credential = Self {
            token: pick(auth, &["accessToken", "access_token", "token"]),
            uid: pick(auth, &["uid", "user_id", "userId", "UserID"]),
            machine_id: pick(auth, &["machineId", "machine_id"]),
            device_id: pick(auth, &["deviceId", "device_id"]),
        };
        if credential.uid.is_empty() {
            if let Some(account) = account {
                credential.uid = pick(account, &["uid", "userId", "UserID"]);
            }
        }
        if credential.token.is_empty() {
            // A JSON export without a token is not usable; keep the raw value so
            // the request fails with an auth error rather than sending nothing.
            credential.token = stripped.to_owned();
        }
        credential
    }
}

impl PlatformAdapter for Trae {
    fn id(&self) -> &'static str {
        "trae"
    }

    fn eof_completes_stream(&self) -> bool {
        // The stream uses SOLO's own event names (`output`, `token_usage`,
        // `done`), not OpenAI chunks. Forwarding it verbatim would hand the
        // caller frames it cannot parse, so every request goes through the
        // adapter's read path and is re-emitted as OpenAI frames.
        true
    }

    fn headers(&self, _request: &CanonicalRequest, secret: Option<&str>) -> Vec<(String, String)> {
        // Trae does not use Bearer: the platform rejects it with a 401 that does
        // not say the scheme was wrong. Beyond the auth header the upstream gates
        // on a whole official-client identity group (app id, IDE version, device
        // identity); the reference records that any missing header is a 4xx, so
        // the group is emitted in full rather than minimised.
        let Some(secret) = secret.filter(|value| !value.is_empty()) else {
            return Vec::new();
        };
        let credential = Credential::parse(secret);
        let token = credential.token;
        let mut headers = vec![
            ("content-type".to_owned(), "application/json".to_owned()),
            ("user-agent".to_owned(), format!("Trae/{IDE_VERSION}")),
            ("authorization".to_owned(), format!("Cloud-IDE-JWT {token}")),
            ("x-cloudide-token".to_owned(), token.clone()),
            ("x-ide-token".to_owned(), token.clone()),
            ("x-app-id".to_owned(), APP_ID.to_owned()),
            ("x-app-version".to_owned(), "default".to_owned()),
            ("x-ide-version".to_owned(), IDE_VERSION.to_owned()),
            ("x-ide-version-code".to_owned(), IDE_VERSION_CODE.to_owned()),
            ("x-app-version-code".to_owned(), IDE_VERSION_CODE.to_owned()),
            ("x-ide-version-type".to_owned(), "stable".to_owned()),
            ("x-device-type".to_owned(), "macos".to_owned()),
            ("x-os-version".to_owned(), "macOS 15.7.4".to_owned()),
            ("x-device-brand".to_owned(), "Apple".to_owned()),
            ("request-traffic-type".to_owned(), "prod".to_owned()),
        ];
        // Identity fields are optional: a bare token still works, but when the
        // export carries them the platform checks they match the credential.
        for (name, value) in [
            ("x-uid", credential.uid),
            ("x-machine-id", credential.machine_id),
            ("x-device-id", credential.device_id),
        ] {
            if !value.is_empty() {
                headers.push((name.to_owned(), value));
            }
        }
        headers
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
                // `response` is the whole answer so far, not a delta: the
                // reference assigns it over the accumulated text. Treating it as
                // a delta would repeat the answer once per frame.
                return Ok(Some(Frame {
                    text: Some(text.to_owned()),
                    cumulative: true,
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
                            ..Default::default()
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
        // `response` is the whole answer so far, not a delta, so the caller must
        // replace rather than append.
        assert!(read.cumulative);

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
