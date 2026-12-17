//! OrcaTerm (Tencent lightai.cloud) — two-step session then SSE.
//!
//! Reference: `aigw2/crates/aigw-relay/src/orcaterm.rs`.
//!
//! The upstream has no one-shot chat endpoint: a conversation must be created
//! before the chat call. [`PrepareRequest`] declares that first hop, and the host
//! passes the created `conversationId` back to `build` under `X-Conversation-Id`.
//!
//! Two frame traps, both from the reference:
//! - `[ERROR]: ...` frames are plain text, not JSON. Parsing them as JSON yields
//!   an empty event and the failure becomes a silent empty answer.
//! - `reasoningContent` is reasoning, not answer text; it must not be mixed into
//!   the client-visible answer.

use super::{ExtractRule, Frame, PlatformAdapter, PrepareMethod, PrepareRequest};
use gateway_domain::{CanonicalRequest, MessageContent};
use serde_json::{json, Value};

/// A standard UUID v4.
///
/// The upstream validates the version and variant bits on `input.id`; the
/// reference records that a UUID-shaped string without those bits is rejected
/// with `Invalid inputId`, an error that reads like a content problem and sends
/// you looking in the wrong place. So the bits are set, not just the layout.
fn new_seq_id() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

pub struct Orcaterm;

impl PlatformAdapter for Orcaterm {
    fn id(&self) -> &'static str {
        "orcaterm"
    }

    fn eof_completes_stream(&self) -> bool {
        // The wire format is OrcaTerm agent frames, not OpenAI chunks. Forwarding it verbatim would hand the
        // caller frames it cannot parse, so every request goes through the
        // adapter's read path and is re-emitted as OpenAI frames.
        true
    }

    fn prepare(&self, _request: &CanonicalRequest) -> Option<PrepareRequest> {
        Some(PrepareRequest {
            // The platform's gateway query is fixed protocol metadata, not a
            // redirect: the host appends it to the source's own base URL.
            path: "assistant/conversation".into(),
            query: Some("name=orcaterm&mode=0&csrfCode=&sseresume=true".into()),
            query_credential: None,
            body: json!({}),
            id_header: "X-Conversation-Id".into(),
            id_path: "data.conversationId".into(),
            probe: None,
            id_in_path: false,
            method: PrepareMethod::Post,
            extract: ExtractRule::Json,
        })
    }

    fn headers(&self, _request: &CanonicalRequest, _secret: Option<&str>) -> Vec<(String, String)> {
        // The relay's bearer placement already sends the account token. The
        // platform's extra header family is client metadata, not auth.
        vec![
            ("X-Client-Platform".into(), "orcaterm".into()),
            ("Accept-Language".into(), "zh-CN".into()),
        ]
    }

    fn build(
        &self,
        request: &CanonicalRequest,
        _secret: Option<&str>,
        prepared: Option<&Value>,
    ) -> Result<Value, String> {
        let conversation = prepared
            .and_then(|value| value.get("X-Conversation-Id"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .ok_or("MISSING_CONVERSATION_ID")?;
        // The platform takes one prompt string. The last user message is the
        // question; earlier turns are folded in as plain text in order, because
        // the upstream keeps history on its own side by conversationId.
        let mut parts: Vec<String> = Vec::new();
        for message in &request.messages {
            if message.role != "user" && message.role != "assistant" {
                continue;
            }
            let text = match &message.content {
                MessageContent::Text(text) => text.clone(),
                _ => continue,
            };
            if !text.trim().is_empty() {
                parts.push(format!("{}: {}", message.role, text));
            }
        }
        let prompt = parts.join("\n");
        if prompt.is_empty() {
            return Err("EMPTY_PROMPT".into());
        }
        let model = request
            .model
            .strip_prefix("TokenHub/")
            .unwrap_or(&request.model);
        Ok(json!({
            "conversationId": conversation,
            "user": {
                "id": "",
                "setting": {
                    "model": model,
                    "mcpServers": [],
                    "uiServers": [],
                    "tools": [],
                    "approvedTools": [],
                    "approvedMCPTools": [],
                    "enableAutoSubtaskExecution": false,
                    "env": [],
                    "hideToolMessage": true,
                    "language": "zh",
                },
            },
            "input": {
                "type": "start",
                "input": prompt,
                "id": new_seq_id(),
                "emphasisPrompt": "",
                "files": [],
            },
            "stream": true,
        }))
    }

    fn read(&self, frame: &Value) -> Result<Option<Frame>, String> {
        // A plain-text error frame is not JSON. It has to be recognised before
        // JSON parsing; otherwise the upstream refuses and the client sees an
        // empty successful answer.
        if let Value::String(text) = frame {
            if text.starts_with("[ERROR]") {
                return Err("UPSTREAM_SIGNALLED_ERROR".into());
            }
            return Ok(None);
        }
        if let Some(code) = frame.get("code").and_then(Value::as_i64) {
            if code != 0 {
                return Err("UPSTREAM_BUSINESS_ERROR".into());
            }
        }
        if frame.get("reasoning").and_then(Value::as_bool) == Some(true) {
            // Reasoning is genuinely useful to the model but not answer text.
            return Ok(None);
        }
        if let Some(text) = frame.get("content").and_then(Value::as_str) {
            if !text.is_empty() {
                return Ok(Some(Frame {
                    text: Some(text.to_owned()),
                    cumulative: false,
                    ..Frame::default()
                }));
            }
        }
        // `[DONE]` is handled by the aggregator; other frames are signals.
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gateway_domain::{ChatMessage, MessageContent};

    fn request() -> CanonicalRequest {
        CanonicalRequest {
            model: "TokenHub/orcaterm-model".into(),
            messages: vec![
                ChatMessage {
                    role: "user".into(),
                    content: MessageContent::Text("first".into()),
                    ..Default::default()
                },
                ChatMessage {
                    role: "assistant".into(),
                    content: MessageContent::Text("reply".into()),
                    ..Default::default()
                },
                ChatMessage {
                    role: "user".into(),
                    content: MessageContent::Text("second".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn preparation_declares_only_fixed_values() {
        let prepare = Orcaterm.prepare(&request()).unwrap();
        assert_eq!(prepare.path, "assistant/conversation");
        assert_eq!(prepare.id_path, "data.conversationId");
        // The query is protocol metadata from the adapter, not request input.
        assert_eq!(
            prepare.query.as_deref(),
            Some("name=orcaterm&mode=0&csrfCode=&sseresume=true")
        );
        assert!(prepare.body.as_object().is_some_and(|body| body.is_empty()));
    }

    #[test]
    fn the_input_id_is_a_standard_uuid_v4() {
        // The upstream checks the version and variant bits and rejects anything
        // else with a misleading "Invalid inputId" error.
        let body = Orcaterm
            .build(
                &request(),
                Some("tok"),
                Some(&serde_json::json!({"X-Conversation-Id": "conv-1"})),
            )
            .unwrap();
        let id = body["input"]["id"].as_str().unwrap();
        assert_eq!(id.len(), 36, "{id}");
        let parts: Vec<&str> = id.split('-').collect();
        assert_eq!(parts.len(), 5, "{id}");
        assert_eq!(
            (
                parts[0].len(),
                parts[1].len(),
                parts[2].len(),
                parts[3].len(),
                parts[4].len()
            ),
            (8, 4, 4, 4, 12),
            "{id}"
        );
        assert!(parts[2].starts_with('4'), "version nibble: {id}");
        assert!(
            matches!(parts[3].chars().next(), Some('8' | '9' | 'a' | 'b')),
            "variant nibble: {id}"
        );
    }

    #[test]
    fn the_prepared_id_is_required_and_the_body_is_private() {
        let missing = Orcaterm.build(&request(), Some("tok"), None);
        assert_eq!(missing.unwrap_err(), "MISSING_CONVERSATION_ID");
        let prepared = json!({"X-Conversation-Id": "conv-1"});
        let body = Orcaterm
            .build(&request(), Some("tok"), Some(&prepared))
            .unwrap();
        assert_eq!(body["conversationId"], "conv-1");
        assert_eq!(
            body["input"]["input"],
            "user: first\nassistant: reply\nuser: second"
        );
        // The TokenHub prefix is a client alias, not the upstream model name.
        assert_eq!(body["user"]["setting"]["model"], "orcaterm-model");
        assert_eq!(body["stream"], true);
        assert!(body.get("messages").is_none());
    }

    #[test]
    fn plain_text_error_frames_are_not_silent() {
        assert!(Orcaterm
            .read(&Value::String("[ERROR]: [LLM_ERROR]: busy".into()))
            .is_err());
        // A normal heartbeat contributes nothing.
        assert!(Orcaterm
            .read(&Value::String("[DONE]".into()))
            .unwrap()
            .is_none());
    }

    #[test]
    fn reasoning_is_not_answer_text() {
        let frame = json!({"reasoning": true, "reasoningContent": "thinking…"});
        assert!(Orcaterm.read(&frame).unwrap().is_none());
        let answer = json!({"content": "hello"});
        let read = Orcaterm.read(&answer).unwrap().unwrap();
        assert_eq!(read.text.as_deref(), Some("hello"));
        assert!(!read.cumulative);
        // A non-zero code inside HTTP 200 is still a failure.
        assert!(Orcaterm.read(&json!({"code": 1})).is_err());
    }
}
