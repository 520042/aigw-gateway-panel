//! Accio (Alibaba Phoenix gateway) — a Gemini-shaped envelope with the credential
//! *inside the request body*.
//!
//! Reference: the main project's `aigw2/crates/aigw-relay/src/accio.rs`, reversed
//! from the desktop client.
//!
//! Two differences from an OpenAI-compatible source, both handled here:
//!
//! 1. **The body is Gemini/ADK shaped**, not a chat request: `contents` with
//!    `{role, parts:[{text}]}`, and only two roles exist — `user` and `model`. A
//!    system message has no `system` counterpart, so it is folded into the user
//!    turn rather than dropped: dropping it would silently change the
//!    instructions the operator wrote.
//! 2. **The credential travels in the body**, as `token`. That is why
//!    [`PlatformAdapter::build`] takes the resolved secret: an adapter that had to
//!    obtain it separately would bypass the vault path and the credential would
//!    leak past every check the host performs on it.
//!
//! The stream is incremental (`partial: true` frames carry the newest piece, and a
//! part marked `thought` is reasoning rather than answer text), which is the
//! opposite of the GLM adapter — the reason [`Frame::cumulative`] is explicit.

use super::{Frame, PlatformAdapter};
use gateway_domain::CanonicalRequest;
use serde_json::{json, Value};

/// Constants the desktop client sends. Not credentials: they identify the
/// product, and the platform rejects a request without them.
const TENANT: &str = "accio-agent";
const IAI_TAG: &str = "phoenix-desktop";
const APP_VERSION: &str = "0.32.6";

pub struct Accio;

/// Convert canonical messages into ADK `contents`.
///
/// An assistant turn becomes `model`; everything else becomes `user`, so a system
/// message travels as the leading user turn instead of disappearing.
pub fn build_contents(request: &CanonicalRequest) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for message in &request.messages {
        let text = match &message.content {
            gateway_domain::MessageContent::Text(text) => text.clone(),
            _ => continue,
        };
        // An empty turn contributes nothing, and the platform treats an empty
        // conversation as an error rather than an empty answer.
        if text.trim().is_empty() {
            continue;
        }
        let role = if message.role == "assistant" {
            "model"
        } else {
            "user"
        };
        out.push(json!({"role": role, "parts": [{"text": text}]}));
    }
    if out.is_empty() {
        // Never send an empty conversation: the platform answers with an error
        // that says nothing about the real cause.
        out.push(json!({"role": "user", "parts": [{"text": "你好"}]}));
    }
    out
}

impl PlatformAdapter for Accio {
    fn id(&self) -> &'static str {
        "accio"
    }

    fn headers(&self, _request: &CanonicalRequest, _secret: Option<&str>) -> Vec<(String, String)> {
        // The desktop client stamps its version twice (two different header
        // names) and declares a package region; the reference sends all of them.
        // The manifest has no region field, so the reference's own fallback
        // applies.
        vec![
            ("accept".to_owned(), "text/event-stream".to_owned()),
            ("x-app-version".to_owned(), APP_VERSION.to_owned()),
            ("x-package-region".to_owned(), "GLOBAL".to_owned()),
            ("version".to_owned(), APP_VERSION.to_owned()),
        ]
    }

    fn build(
        &self,
        request: &CanonicalRequest,
        secret: Option<&str>,
        _prepared: Option<&Value>,
    ) -> Result<Value, String> {
        let token = secret
            .filter(|value| !value.is_empty())
            .ok_or("MISSING_CREDENTIAL")?;
        Ok(json!({
            "model": request.model,
            "tenant": TENANT,
            "iai_tag": IAI_TAG,
            // A fresh id per request: the platform uses it to correlate and to
            // sign the query string, so a repeat would look like a replay.
            "request_id": super::random_hex(32),
            "token": token,
            "contents": build_contents(request),
        }))
    }

    fn read(&self, frame: &Value) -> Result<Option<Frame>, String> {
        // An error can arrive in-stream with a 200 status, so it has to be read
        // here rather than from the HTTP status.
        if frame.get("error").is_some() {
            return Err("UPSTREAM_IN_STREAM_ERROR".into());
        }
        let mut text = String::new();
        let mut finish = None;
        if let Some(parts) = frame
            .get("content")
            .and_then(|content| content.get("parts"))
            .and_then(Value::as_array)
        {
            for part in parts {
                // A `thought` part is the model's reasoning, not the answer. Mixing
                // it into the answer would show the user text the platform kept
                // separate on purpose.
                if part.get("thought").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                if let Some(piece) = part.get("text").and_then(Value::as_str) {
                    text.push_str(piece);
                }
            }
        }
        // `partial: true` means more is coming; its absence with content marks the
        // end. Some terminal frames carry no content at all.
        if frame.get("partial").and_then(Value::as_bool) != Some(true) {
            finish = Some("stop".to_owned());
        }
        if text.is_empty() && finish.is_none() {
            return Ok(None);
        }
        Ok(Some(Frame {
            text: (!text.is_empty()).then_some(text),
            // Each frame carries only the newest piece.
            cumulative: false,
            tool_calls: Vec::new(),
            finish_reason: finish,
            usage: None,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gateway_domain::{ChatMessage, MessageContent};

    fn request(messages: Vec<(&str, &str)>) -> CanonicalRequest {
        CanonicalRequest {
            model: "accio-1".into(),
            messages: messages
                .into_iter()
                .map(|(role, content)| ChatMessage {
                    role: role.into(),
                    content: MessageContent::Text(content.into()),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn the_credential_goes_into_the_body_and_a_missing_one_is_refused() {
        let body = Accio
            .build(&request(vec![("user", "hi")]), Some("tok-123"), None)
            .unwrap();
        assert_eq!(body["token"], "tok-123");
        assert_eq!(body["tenant"], TENANT);
        assert_eq!(body["iai_tag"], IAI_TAG);
        assert!(body["request_id"].as_str().is_some_and(|id| id.len() == 32));
        // Nothing OpenAI-shaped leaked through.
        assert!(body.get("messages").is_none());
        assert!(body.get("max_tokens").is_none());
        // Without a credential the request cannot be built at all; sending it
        // without a token would produce an error unrelated to the real cause.
        assert_eq!(
            Accio
                .build(&request(vec![("user", "hi")]), None, None)
                .unwrap_err(),
            "MISSING_CREDENTIAL"
        );
    }

    #[test]
    fn a_system_message_is_folded_into_the_user_turn_not_dropped() {
        // The platform has no system role. Dropping the message would silently
        // discard instructions the operator wrote, so it travels as a user turn.
        let contents = build_contents(&request(vec![
            ("system", "be terse"),
            ("user", "hello"),
            ("assistant", "hi"),
            ("user", "again"),
        ]));
        assert_eq!(contents.len(), 4);
        assert_eq!(contents[0]["role"], "user");
        assert_eq!(contents[0]["parts"][0]["text"], "be terse");
        // An assistant turn becomes `model`, the only other role that exists.
        assert_eq!(contents[2]["role"], "model");
    }

    #[test]
    fn an_empty_conversation_still_produces_one_turn() {
        // The platform errors on an empty conversation, so a placeholder turn is
        // better than a request it cannot answer.
        let contents = build_contents(&request(vec![]));
        assert_eq!(contents.len(), 1);
        assert_eq!(contents[0]["role"], "user");
    }

    #[test]
    fn stream_frames_are_incremental_and_reasoning_is_excluded() {
        // A partial frame carries the newest piece, not the whole answer.
        let frame = json!({"content":{"parts":[{"text":"你"}]},"partial":true});
        let read = Accio.read(&frame).unwrap().unwrap();
        assert_eq!(read.text.as_deref(), Some("你"));
        assert!(!read.cumulative, "each frame is a delta");
        assert!(read.finish_reason.is_none());

        // A reasoning part is not answer text.
        let thought =
            json!({"content":{"parts":[{"thought":true,"text":"thinking…"}]},"partial":true});
        assert!(Accio.read(&thought).unwrap().is_none());

        // The last frame has no `partial`, which marks the end.
        let last = json!({"content":{"parts":[{"text":"好"}]}});
        let read = Accio.read(&last).unwrap().unwrap();
        assert_eq!(read.finish_reason.as_deref(), Some("stop"));

        // An in-stream error must not be presented as a completed answer.
        assert!(Accio.read(&json!({"error":{"code":1}})).is_err());
    }
}
