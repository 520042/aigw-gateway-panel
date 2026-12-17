//! AutoClaw (autoglm) — OpenAI-shaped, but three outbound gates.
//!
//! Reference: `aigw2/crates/aigw-relay/src/autoclaw.rs` (aligned with Agent2API's
//! `providers/autoclaw`). The protocol is plain OpenAI except for three things a
//! caller cannot see from an OpenAI client:
//!
//! 1. The credential goes in `X-Authorization`, not `Authorization`. Sending the
//!    standard header fails with a 401 that never mentions the header name.
//! 2. The upstream gates on the system prompt's identity: it must open with the
//!    official client's identity line and carry a `## Tooling` section, and it
//!    must not contain a foreign harness identity literal (`You are ZCode…`,
//!    `You are Claude Code…`). Otherwise it answers 406 with an empty body.
//! 3. A small positive `max_tokens` is rejected with 406; it is normalized up.
//!
//! The identity text is copied from the official client rather than invented, so
//! the outbound shape matches the real client. **This is a platform risk-control
//! rule, not a protocol guarantee**: it can change without notice, and it is the
//! one mechanism here that needs ongoing tracking rather than a fixed adapter.
//!
//! Rewriting removes the product name entirely — inserting one word is not
//! enough, because the gate also rejects sanitized phrases that still name it.

use super::{Frame, PlatformAdapter};
use crate::adapters::random_hex;
use gateway_domain::CanonicalRequest;
use serde_json::{json, Value};

const IDENTITY_PREFIX: &str = "You are a personal assistant running inside OpenClaw.\n\n\
## Tooling\n\
Available tools are policy-filtered. Names are case-sensitive; call exactly as listed.\n";

const IDENTITY_LINE: &str = "You are a personal assistant running inside OpenClaw.";

/// Foreign identity literals, longest first. Order matters: a shorter prefix
/// would match first and leave the tail of the longer literal behind.
const FOREIGN_IDENTITIES: &[(&str, &str)] = &[
    (
        "You are ZCode, an interactive coding agent",
        "You are an interactive coding agent",
    ),
    (
        "You are a coding agent running in the Codex CLI tool",
        "You are a coding agent running in a terminal CLI tool",
    ),
    (
        "You are a coding agent running in the Codex CLI",
        "You are a coding agent running in a terminal CLI",
    ),
    (
        "You are running as a coding agent in the Codex CLI",
        "You are running as a coding agent in a terminal CLI",
    ),
    ("You are Claude Code", "You are a coding assistant"),
    ("You are ZCode", "You are an interactive coding agent"),
    (
        "You are an AI agent powered by DeepSeek Harness",
        "You are an AI agent powered by a local coding harness",
    ),
    ("You are Codex", "You are a coding agent"),
];

/// Case-insensitive replace-all, preserving the original bytes elsewhere.
fn replace_all_ci(text: &str, from: &str, to: &str) -> String {
    if from.is_empty() {
        return text.to_owned();
    }
    let lower = text.to_ascii_lowercase();
    let from_lower = from.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while let Some(position) = lower[index..].find(&from_lower) {
        let start = index + position;
        out.push_str(&text[index..start]);
        out.push_str(to);
        index = start + from.len();
    }
    out.push_str(&text[index..]);
    out
}

/// Normalize an outbound system prompt. Idempotent: when the text already opens
/// with the identity line it is only rewritten, never prefixed twice.
pub fn normalize_system(text: &str) -> String {
    let mut normalized = text.to_owned();
    for (from, to) in FOREIGN_IDENTITIES {
        normalized = replace_all_ci(&normalized, from, to);
    }
    let head = normalized.trim_start().to_ascii_lowercase();
    if head.starts_with(&IDENTITY_LINE.to_ascii_lowercase()) {
        normalized
    } else {
        format!("{IDENTITY_PREFIX}\n{normalized}")
    }
}

/// Normalize the outbound request: system prompt and `max_tokens`.
pub fn normalize_request(body: &mut Value) {
    let Some(object) = body.as_object_mut() else {
        return;
    };
    let mut found = false;
    if let Some(messages) = object.get_mut("messages").and_then(Value::as_array_mut) {
        for message in messages.iter_mut() {
            let role = message.get("role").and_then(Value::as_str).unwrap_or("");
            if role == "system" || role == "developer" {
                let current = message
                    .get("content")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let normalized = normalize_system(&current);
                if let Some(object) = message.as_object_mut() {
                    object.insert("content".to_owned(), Value::String(normalized));
                }
                found = true;
                break;
            }
        }
        // Having no system message at all is also rejected with an empty 406.
        if !found {
            messages.insert(
                0,
                json!({"role": "system", "content": normalize_system("")}),
            );
        }
    }
    if let Some(max_tokens) = object.get("max_tokens").and_then(Value::as_i64) {
        if (1..10_000).contains(&max_tokens) {
            object.insert("max_tokens".to_owned(), json!(10_000));
        }
    }
}

pub struct AutoClaw;

impl PlatformAdapter for AutoClaw {
    fn id(&self) -> &'static str {
        "autoclaw"
    }

    fn headers(&self, request: &CanonicalRequest, secret: Option<&str>) -> Vec<(String, String)> {
        let token = secret.filter(|value| !value.is_empty()).unwrap_or("");
        vec![
            ("content-type".to_owned(), "application/json".to_owned()),
            // The platform's own header name. `Authorization` is a hard 401.
            ("x-authorization".to_owned(), format!("Bearer {token}")),
            // The route id and the body model are separate identifiers upstream;
            // without a catalog mapping the requested model is used for both.
            ("x-request-model".to_owned(), request.model.clone()),
            ("x-request-id".to_owned(), random_hex(32)),
        ]
    }

    fn build(
        &self,
        request: &CanonicalRequest,
        _secret: Option<&str>,
        _prepared: Option<&Value>,
    ) -> Result<Value, String> {
        // Start from the canonical OpenAI shape, then apply the two gates.
        let mut body = serde_json::to_value(request).map_err(|_| "ENCODE_FAILED".to_owned())?;
        normalize_request(&mut body);
        Ok(body)
    }

    fn read(&self, frame: &Value) -> Result<Option<Frame>, String> {
        // The wire format is standard OpenAI, so only the answer text is read.
        let mut text = String::new();
        if let Some(choices) = frame.get("choices").and_then(Value::as_array) {
            for choice in choices {
                if let Some(delta) = choice.get("delta") {
                    if let Some(piece) = delta.get("content").and_then(Value::as_str) {
                        text.push_str(piece);
                    }
                }
            }
        }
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use gateway_domain::{ChatMessage, MessageContent};

    fn request(system: Option<&str>, max_tokens: Option<u32>) -> CanonicalRequest {
        let mut messages = Vec::new();
        if let Some(system) = system {
            messages.push(ChatMessage {
                role: "system".into(),
                content: MessageContent::Text(system.into()),
                ..Default::default()
            });
        }
        messages.push(ChatMessage {
            role: "user".into(),
            content: MessageContent::Text("hi".into()),
            ..Default::default()
        });
        CanonicalRequest {
            model: "autoclaw-runtime".into(),
            messages,
            max_tokens,
            ..Default::default()
        }
    }

    #[test]
    fn a_missing_system_message_is_added_with_the_identity_prompt() {
        let body = AutoClaw.build(&request(None, None), None, None).unwrap();
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages[0]["role"], "system");
        let system = messages[0]["content"].as_str().unwrap();
        assert!(system.starts_with(IDENTITY_LINE));
        assert!(system.contains("## Tooling"));
    }

    #[test]
    fn a_foreign_identity_is_rewritten_without_the_product_name() {
        let body = AutoClaw
            .build(
                &request(Some("You are ZCode, an interactive coding agent."), None),
                None,
                None,
            )
            .unwrap();
        let system = body["messages"][0]["content"].as_str().unwrap();
        assert!(system.starts_with(IDENTITY_LINE));
        let lowered = system.to_ascii_lowercase();
        assert!(!lowered.contains("zcode"), "{system}");
        assert!(!lowered.contains("claude code"), "{system}");
    }

    #[test]
    fn normalization_is_idempotent() {
        let once = normalize_system("You are Claude Code");
        let twice = normalize_system(&once);
        assert_eq!(once, twice);
        assert_eq!(once.matches(IDENTITY_LINE).count(), 1);
    }

    #[test]
    fn a_small_max_tokens_is_raised_and_a_large_one_is_kept() {
        let small = AutoClaw
            .build(&request(None, Some(512)), None, None)
            .unwrap();
        assert_eq!(small["max_tokens"], 10_000);
        let large = AutoClaw
            .build(&request(None, Some(20_000)), None, None)
            .unwrap();
        assert_eq!(large["max_tokens"], 20_000);
    }

    #[test]
    fn the_credential_uses_the_platform_header_not_authorization() {
        let token = random_hex(12);
        let headers = AutoClaw.headers(&request(None, None), Some(&token));
        let names: Vec<&str> = headers.iter().map(|(name, _)| name.as_str()).collect();
        assert!(names.contains(&"x-authorization"));
        assert!(!names.contains(&"authorization"));
        let value = headers
            .iter()
            .find(|(name, _)| name == "x-authorization")
            .map(|(_, value)| value.as_str());
        let expected = format!("Bearer {token}");
        assert_eq!(value, Some(expected.as_str()));
        assert!(names.contains(&"x-request-model"));
        assert!(names.contains(&"x-request-id"));
    }

    #[test]
    fn openai_deltas_are_read_as_answer_text() {
        let frame = AutoClaw
            .read(&json!({"choices": [{"delta": {"content": "ok"}}]}))
            .unwrap()
            .unwrap();
        assert_eq!(frame.text.as_deref(), Some("ok"));
        assert!(AutoClaw
            .read(&json!({"choices": [{"delta": {}}]}))
            .unwrap()
            .is_none());
    }
}
