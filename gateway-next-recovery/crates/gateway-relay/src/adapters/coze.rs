//! Coze open platform v3 chat.
//!
//! Reference: the main project's `aigw2/crates/aigw-relay/src/coze.rs`.
//!
//! Coze has no `/v1/chat/completions`; a "model" here is actually the **bot id**.
//! The upstream answers a single SSE stream whose `event:` line selects the
//! meaning of the JSON in `data:`. Two traps matter:
//!
//! 1. **A business error is usually HTTP 200** with `{"code":4xxx,"msg":…}`.
//!    Checking status alone would present a refusal as a completed empty answer.
//! 2. `conversation.message.completed` carries the whole answer while
//!    `...delta` carries only the newest piece. Treating both as deltas repeats
//!    the text; the adapter marks the completed frame cumulative.
//!
//! The credential is a personal access token plus a user id. The token goes in
//! the header, the user id in the body; both are supplied by the host from one
//! credential string so the vault still owns them.

use super::{Frame, PlatformAdapter};
use gateway_domain::{CanonicalRequest, MessageContent, Usage};
use serde_json::{json, Value};

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/145.0.0.0 Safari/537.36";

pub struct Coze;

/// The event name of a frame, whether it arrived as an SSE `event:` line folded
/// into the JSON by the decoder or as a `type` field.
fn event_name(value: &Value) -> &str {
    value
        .get("__event")
        .or_else(|| value.get("event"))
        .or_else(|| value.get("type"))
        .and_then(Value::as_str)
        .unwrap_or("")
}

/// Split `token[:user_id]`; the second half is optional because some PATs already
/// identify the user upstream.
fn credential(secret: Option<&str>) -> (&str, &str) {
    let Some(secret) = secret else {
        return ("", "");
    };
    match secret.split_once(':') {
        Some((token, user)) => (token, user),
        None => (secret, "default"),
    }
}

impl PlatformAdapter for Coze {
    fn id(&self) -> &'static str {
        "coze"
    }

    fn headers(&self, _request: &CanonicalRequest, _secret: Option<&str>) -> Vec<(String, String)> {
        // The token comes from the relay's bearer placement, so it is not repeated
        // here. The client must still identify itself and ask for a stream: the
        // upstream serves SSE only when Accept says so.
        vec![
            ("content-type".to_owned(), "application/json".to_owned()),
            ("accept".to_owned(), "text/event-stream".to_owned()),
            ("user-agent".to_owned(), UA.to_owned()),
        ]
    }

    fn build(
        &self,
        request: &CanonicalRequest,
        secret: Option<&str>,
        _prepared: Option<&Value>,
    ) -> Result<Value, String> {
        let (token, user_id) = credential(secret);
        // Without a token the request would be refused upstream with a 4xxx
        // business error delivered as HTTP 200, which is much harder to spot.
        if token.is_empty() {
            return Err("MISSING_CREDENTIAL".into());
        }
        // The last user message is the prompt. Coze's v3 chat creates one turn
        // per call; earlier turns are not replayed because that would re-run the
        // bot on text it has already answered.
        let prompt = request
            .messages
            .iter()
            .rev()
            .filter(|message| message.role == "user")
            .find_map(|message| match &message.content {
                MessageContent::Text(text) if !text.trim().is_empty() => Some(text.clone()),
                _ => None,
            })
            .ok_or("EMPTY_PROMPT")?;
        // `bot:<id>` is accepted so an operator can say which field a name means.
        let bot = request
            .model
            .strip_prefix("bot:")
            .unwrap_or(&request.model)
            .to_owned();
        if bot.is_empty() {
            return Err("EMPTY_BOT_ID".into());
        }
        Ok(json!({
            "bot_id": bot,
            "user_id": user_id,
            "stream": true,
            "auto_save_history": true,
            "additional_messages": [{
                "role": "user",
                "content": prompt,
                "content_type": "text"
            }],
        }))
    }

    fn read(&self, frame: &Value) -> Result<Option<Frame>, String> {
        // Business failures arrive with HTTP 200. Refusing the stream here is the
        // difference between an error and a plausible-looking empty answer.
        if let Some(code) = frame.get("code").and_then(Value::as_i64) {
            if code != 0 {
                return Err("UPSTREAM_BUSINESS_ERROR".into());
            }
        }
        let event = event_name(frame);
        let is_answer = frame
            .get("msg_type")
            .or_else(|| frame.get("message_type"))
            .and_then(Value::as_str)
            .unwrap_or("answer")
            == "answer";
        let mut result = Frame::default();
        match event {
            "conversation.message.delta" if is_answer => {
                result.text = frame
                    .get("content")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                result.cumulative = false;
            }
            "conversation.message.completed" if is_answer => {
                result.text = frame
                    .get("content")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                // The full answer so far, not a delta.
                result.cumulative = true;
            }
            "conversation.chat.completed" => {
                result.finish_reason = Some("stop".into());
                result.usage = frame.get("usage").and_then(|usage| {
                    let input = usage.get("input_count").and_then(Value::as_u64);
                    let output = usage.get("output_count").and_then(Value::as_u64);
                    // Coze reports a single total too; prefer the parts, but a
                    // total alone is still better than claiming nothing.
                    let total = usage.get("token_count").and_then(Value::as_u64);
                    (input.is_some() || output.is_some()).then_some(Usage {
                        input_tokens: input,
                        output_tokens: output,
                        total_tokens: total,
                    })
                });
            }
            "conversation.chat.failed" | "error" => return Err("UPSTREAM_IN_STREAM_ERROR".into()),
            "done" => result.finish_reason = Some("stop".into()),
            _ => return Ok(None),
        }
        if result.text.is_none() && result.finish_reason.is_none() && result.usage.is_none() {
            return Ok(None);
        }
        Ok(Some(result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gateway_domain::ChatMessage;

    fn request(model: &str, prompt: &str) -> CanonicalRequest {
        CanonicalRequest {
            model: model.into(),
            messages: vec![ChatMessage {
                role: "user".into(),
                content: MessageContent::Text(prompt.into()),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn the_model_is_the_bot_id_and_the_user_id_comes_from_the_credential() {
        let body = Coze
            .build(&request("bot:12345", "hi"), Some("pat-1:user-9"), None)
            .unwrap();
        assert_eq!(body["bot_id"], "12345");
        assert_eq!(body["user_id"], "user-9");
        assert_eq!(body["stream"], true);
        assert_eq!(body["additional_messages"][0]["content"], "hi");
        assert_eq!(body["additional_messages"][0]["content_type"], "text");
        assert!(body.get("messages").is_none());
        // A bare PAT still builds a request with a placeholder user id.
        let body = Coze
            .build(&request("12345", "hi"), Some("pat-1"), None)
            .unwrap();
        assert_eq!(body["user_id"], "default");
        // Without a credential the request cannot be built.
        assert!(Coze.build(&request("1", "hi"), None, None).is_err());
    }

    #[test]
    fn a_completed_frame_replaces_while_a_delta_appends() {
        let delta = json!({"event": "conversation.message.delta", "content": "Hel"});
        let read = Coze.read(&delta).unwrap().unwrap();
        assert_eq!(read.text.as_deref(), Some("Hel"));
        assert!(!read.cumulative);

        // A completed frame carries the whole answer and must replace, not append.
        let completed = json!({"event": "conversation.message.completed", "content": "Hello"});
        let read = Coze.read(&completed).unwrap().unwrap();
        assert_eq!(read.text.as_deref(), Some("Hello"));
        assert!(read.cumulative);

        // A reasoning message is not the answer.
        let reasoning = json!({
            "event": "conversation.message.delta",
            "msg_type": "thinking", "content": "thinking…"
        });
        assert!(Coze.read(&reasoning).unwrap().is_none());
    }

    #[test]
    fn a_business_error_is_not_a_successful_empty_answer() {
        // The platform answers 200 with a non-zero code; only reading the body
        // reveals the refusal.
        assert!(Coze
            .read(&json!({"code": 4100, "msg": "invalid token"}))
            .is_err());
        assert!(Coze
            .read(&json!({"event": "conversation.chat.failed", "msg": "x"}))
            .is_err());
        // code 0 is success, not an error.
        assert!(Coze.read(&json!({"code": 0})).unwrap().is_none());
    }

    #[test]
    fn usage_and_finish_are_read_from_the_completion_event() {
        let frame = json!({
            "event": "conversation.chat.completed",
            "usage": {"token_count": 30, "input_count": 20, "output_count": 10}
        });
        let read = Coze.read(&frame).unwrap().unwrap();
        assert_eq!(read.finish_reason.as_deref(), Some("stop"));
        let usage = read.usage.unwrap();
        assert_eq!(usage.input_tokens, Some(20));
        assert_eq!(usage.output_tokens, Some(10));
        assert_eq!(usage.total_tokens, Some(30));
    }
}
