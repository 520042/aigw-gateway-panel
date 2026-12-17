//! DeepSeek web (chat.deepseek.com) — multi-hop PoW + object-patch protocol.
//!
//! Reference: `aigw2/crates/aigw-relay/src/deepseek.rs` (from Chat2API).
//! There is no OpenAI endpoint. One call performs: token refresh, session
//! create, PoW challenge + solve, then a streaming completion whose frames are
//! object patches rather than chat deltas. The host owns the HTTP sequence in
//! `OpenAiRelay::run_deepseek`; this module holds the pure protocol pieces.
//!
//! Acceptance is honest: the PoW solver wasm is imported from the reference
//! project and is not independently auditable; no real DeepSeek account or
//! live challenge was used. See `ONBOARDING-PLAN-2026-11-15.md`.

use super::{Frame, PlatformAdapter};
use crate::adapters::deepseek_patch::{apply_frame, PatchState};
use gateway_domain::CanonicalRequest;
use serde_json::{json, Value};

pub(crate) const DEFAULT_BASE: &str = "https://chat.deepseek.com/api";
pub(crate) const UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/148.0.0.0 Safari/537.36";

#[derive(Debug, Clone)]
pub struct DeepSeekCred {
    pub token: String,
}

/// Credential: bare token, `{"token": ...}`, or a `token=` cookie entry.
pub fn parse_credential(secret: &str) -> Result<DeepSeekCred, String> {
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        return Err("EMPTY_CREDENTIAL".to_owned());
    }
    if trimmed.starts_with('{') {
        let value: Value = serde_json::from_str(trimmed).map_err(|_| "INVALID_JSON".to_owned())?;
        for key in [
            "token",
            "access_token",
            "accessToken",
            "userToken",
            "session",
        ] {
            if let Some(token) = value.get(key).and_then(Value::as_str) {
                if !token.trim().is_empty() {
                    return Ok(DeepSeekCred {
                        token: token.trim().to_owned(),
                    });
                }
            }
        }
        return Err("NO_TOKEN_FIELD".to_owned());
    }
    if trimmed.contains('=') {
        for part in trimmed.split(';') {
            if let Some(token) = part.trim().strip_prefix("token=") {
                if !token.trim().is_empty() {
                    return Ok(DeepSeekCred {
                        token: token.trim().to_owned(),
                    });
                }
            }
        }
    }
    Ok(DeepSeekCred {
        token: trimmed.to_owned(),
    })
}

/// Flatten chat messages into the single prompt the web endpoint accepts.
pub fn flatten(request: &CanonicalRequest) -> String {
    let mut system = String::new();
    let mut lines = Vec::new();
    for message in &request.messages {
        let text = match &message.content {
            gateway_domain::MessageContent::Text(text) => text.clone(),
            _ => String::new(),
        };
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        match message.role.as_str() {
            "system" | "developer" => {
                if !system.is_empty() {
                    system.push('\n');
                }
                system.push_str(text);
            }
            "assistant" => lines.push(format!("Assistant: {text}")),
            _ => lines.push(format!("User: {text}")),
        }
    }
    let conversation = lines.join("\n\n");
    match (system.is_empty(), conversation.is_empty()) {
        (true, _) => conversation,
        (false, true) => system,
        (false, false) => format!("{system}\n\n{conversation}"),
    }
}

/// Derive the web-only feature flags from the model name.
pub(crate) fn request_flags(request: &CanonicalRequest) -> (bool, bool, bool) {
    let low = request.model.to_ascii_lowercase();
    let expert = low.contains("expert") || low.contains("v4-pro");
    let thinking = low.contains("think")
        || low.contains("reasoner")
        || low.contains("r1")
        || low.contains("reasoning");
    let search = low.contains("search");
    (expert, thinking, search)
}

/// Headers the web client sends. `x-ds-pow-response` is added by the host after
/// the challenge is solved.
pub(crate) fn headers(token: &str) -> Vec<(String, String)> {
    vec![
        ("accept".to_owned(), "*/*".to_owned()),
        ("authorization".to_owned(), format!("Bearer {token}")),
        ("content-type".to_owned(), "application/json".to_owned()),
        ("origin".to_owned(), "https://chat.deepseek.com".to_owned()),
        (
            "referer".to_owned(),
            "https://chat.deepseek.com/".to_owned(),
        ),
        ("user-agent".to_owned(), UA.to_owned()),
        ("x-app-version".to_owned(), "2.0.0".to_owned()),
        ("x-client-platform".to_owned(), "web".to_owned()),
        ("x-client-version".to_owned(), "2.0.0".to_owned()),
        ("x-client-locale".to_owned(), "zh_CN".to_owned()),
        ("x-client-timezone-offset".to_owned(), "28800".to_owned()),
    ]
}

pub(crate) fn biz_data(value: &Value) -> Option<&Value> {
    value.get("data").and_then(|data| data.get("biz_data"))
}

pub(crate) fn api_code(value: &Value) -> i64 {
    value.get("code").and_then(Value::as_i64).unwrap_or(-1)
}

/// The completion request body, once a session id is known.
pub(crate) fn completion_body(session_id: &str, request: &CanonicalRequest, prompt: &str) -> Value {
    let (expert, thinking, search) = request_flags(request);
    let mut body = json!({
        "chat_session_id": session_id,
        "parent_message_id": null,
        "prompt": prompt,
        "ref_file_ids": [],
        "thinking_enabled": thinking,
        "search_enabled": search,
        "preempt": false,
    });
    if expert {
        body["model_type"] = json!("expert");
    }
    body
}

/// Decode one SSE data payload of the object-patch stream into a frame.
/// State is carried in `buffer` (serialized `PatchState`) by the host.
pub fn decode_patch(buffer: &mut Vec<u8>, data: &str) -> Result<Option<Frame>, String> {
    let mut state = PatchState::from_wire(buffer);
    let deltas = apply_frame(&mut state, data)?;
    let mut text = String::new();
    for (kind, delta) in deltas {
        // Reasoning is tracked in state but never returned as answer text.
        if kind == "content" {
            text.push_str(&delta);
        }
    }
    *buffer = state.to_wire();
    if text.is_empty() {
        Ok(None)
    } else {
        Ok(Some(Frame {
            text: Some(text),
            cumulative: false,
            ..Frame::default()
        }))
    }
}

pub struct DeepSeek;

impl PlatformAdapter for DeepSeek {
    fn id(&self) -> &'static str {
        "deepseek"
    }

    fn eof_completes_stream(&self) -> bool {
        // The multi-hop runner assembles the answer itself. This keeps any
        // generic streaming path from presenting a truncated patch stream.
        true
    }

    fn build(
        &self,
        _request: &CanonicalRequest,
        _secret: Option<&str>,
        _prepared: Option<&Value>,
    ) -> Result<Value, String> {
        // The multi-hop runner builds the completion body after session + PoW.
        Err("USE_RUN_DEEPSEEK".to_owned())
    }

    fn read(&self, frame: &Value) -> Result<Option<Frame>, String> {
        // Frames handed here are already OpenAI-shaped by `decode_patch`.
        let text = frame
            .get("text")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_owned);
        Ok(text.map(|text| Frame {
            text: Some(text),
            cumulative: false,
            ..Frame::default()
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::random_hex;

    fn request() -> CanonicalRequest {
        CanonicalRequest {
            model: "deepseek-reasoner".into(),
            messages: vec![
                gateway_domain::ChatMessage {
                    role: "system".into(),
                    content: gateway_domain::MessageContent::Text("be brief".into()),
                    ..Default::default()
                },
                gateway_domain::ChatMessage {
                    role: "user".into(),
                    content: gateway_domain::MessageContent::Text("hello".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn credentials_accept_bare_json_and_cookie_forms() {
        let bare = random_hex(8);
        assert_eq!(parse_credential(&bare).unwrap().token, bare);
        let json_token = random_hex(8);
        let json = parse_credential(&json!({"accessToken": json_token}).to_string()).unwrap();
        assert_eq!(json.token, json_token);
        let cookie_token = random_hex(8);
        let cookie =
            parse_credential(&format!("other={}; token={}", random_hex(4), cookie_token)).unwrap();
        assert_eq!(cookie.token, cookie_token);
        assert!(parse_credential("   ").is_err());
    }

    #[test]
    fn flatten_puts_system_first_and_labels_turns() {
        assert_eq!(flatten(&request()), "be brief\n\nUser: hello");
    }

    #[test]
    fn flags_come_from_model_name() {
        assert_eq!(request_flags(&request()), (false, true, false));
        let search = CanonicalRequest {
            model: "deepseek-chat-search".into(),
            ..Default::default()
        };
        assert_eq!(request_flags(&search), (false, false, true));
    }

    #[test]
    fn patch_decoder_filters_thought_and_keeps_state() {
        let mut buffer = Vec::new();
        let thought = random_hex(8);
        let thought_frame =
            json!({"v":{"response":{"fragments":[{"type":"THINK","content":thought}]}}});
        assert!(decode_patch(&mut buffer, &thought_frame.to_string())
            .unwrap()
            .is_none());
        let answer = random_hex(8);
        let answer_frame = json!({"p":"response/fragments","o":"APPEND","v":[{"type":"RESPONSE","content":answer}]});
        let frame = decode_patch(&mut buffer, &answer_frame.to_string())
            .unwrap()
            .unwrap();
        assert_eq!(frame.text.as_deref(), Some(answer.as_str()));
        let state = PatchState::from_wire(&buffer);
        assert_eq!(state.reasoning, thought);
        assert_eq!(state.content, answer);
    }
}
