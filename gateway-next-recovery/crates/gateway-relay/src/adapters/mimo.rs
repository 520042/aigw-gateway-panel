//! Xiaomi MiMo (`aistudio.xiaomimimo.com`) — two-step private web protocol.
//!
//! Reference: `aigw2/crates/aigw-relay/src/mimo.rs`, itself based on
//! xiaoY233/Chat2API's `mimo.ts`.
//!
//! Three things differ from OpenAI:
//! 1. A conversation must be created first. `PrepareRequest` declares that hop,
//!    with one fixed query parameter and one credential field (`ph_token`) that
//!    the host adds from the vault — no string template, no arbitrary URL input.
//! 2. The chat body is `{msgId, conversationId, query, modelConfig, multiMedias}`;
//!    messages are flattened into one query string because the platform keeps
//!    history against its own conversation id.
//! 3. The stream uses SSE `event:` names: `message`/`text` carry answer deltas,
//!    `usage` carries token counts. Reasoning is stripped by the platform's own
//!    `<think>` convention, so answer text is taken verbatim from `content`.

use super::{
    CredentialField, ExtractRule, Frame, PlatformAdapter, PrepareMethod, PrepareRequest,
    QueryCredential,
};
use gateway_domain::{CanonicalRequest, MessageContent, Usage};
use serde_json::{json, Value};

const BASE: &str = "https://aistudio.xiaomimimo.com";
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/144.0.0.0 Safari/537.36";

pub struct Mimo;

impl PlatformAdapter for Mimo {
    fn id(&self) -> &'static str {
        "mimo"
    }

    fn eof_completes_stream(&self) -> bool {
        // The wire format is MiMo event frames, not OpenAI chunks. Forwarding it verbatim would hand the
        // caller frames it cannot parse, so every request goes through the
        // adapter's read path and is re-emitted as OpenAI frames.
        true
    }

    fn prepare(&self, _request: &CanonicalRequest) -> Option<PrepareRequest> {
        Some(PrepareRequest {
            path: "open-apis/chat/conversation/save".into(),
            query: None,
            // The login state's third cookie is required in the URL. The host
            // takes exactly this named field and encodes it as one query value.
            query_credential: Some(QueryCredential {
                query_name: "xiaomichatbot_ph",
                field: CredentialField::Named("ph_token"),
            }),
            body: json!({"conversationId": "", "title": "新对话", "type": "chat"}),
            id_header: "X-Conversation-Id".into(),
            id_path: "data.conversationId".into(),
            probe: None,
            id_in_path: false,
            method: PrepareMethod::Post,
            extract: ExtractRule::Json,
        })
    }

    fn headers(&self, _request: &CanonicalRequest, _secret: Option<&str>) -> Vec<(String, String)> {
        // Three login cookies are supplied as one credential string and placed by
        // the manifest's cookie placement, so the credential is not repeated here.
        // The rest of the browser identity group is still required.
        vec![
            ("content-type".to_owned(), "application/json".to_owned()),
            ("accept".to_owned(), "*/*".to_owned()),
            (
                "accept-language".to_owned(),
                "zh-CN,zh;q=0.9,en;q=0.8".to_owned(),
            ),
            ("origin".to_owned(), BASE.to_owned()),
            ("referer".to_owned(), format!("{BASE}/")),
            ("x-timezone".to_owned(), "Asia/Shanghai".to_owned()),
            ("user-agent".to_owned(), UA.to_owned()),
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
        // The platform takes one query string. Preserve turn order so the model
        // sees the same conversation the caller sent.
        let mut lines = Vec::new();
        for message in &request.messages {
            if message.role != "user" && message.role != "assistant" {
                continue;
            }
            if let MessageContent::Text(text) = &message.content {
                if !text.trim().is_empty() {
                    lines.push(format!("{}: {}", message.role, text));
                }
            }
        }
        let query = lines.join("\n");
        if query.trim().is_empty() {
            return Err("EMPTY_PROMPT".into());
        }
        // A suffix on the model name selects thinking; the platform's own model
        // name has no such suffix.
        let thinking = request.model.contains("-think");
        let model = request.model.trim_end_matches("-think").to_owned();
        Ok(json!({
            // 32 hyphen-free hex characters, matching the reference's shape.
            "msgId": super::random_hex(32),
            "conversationId": conversation,
            "query": query,
            "isEditedQuery": false,
            "modelConfig": {
                "enableThinking": thinking,
                "webSearchStatus": "disabled",
                "model": model,
                "temperature": request.temperature.unwrap_or(0.7),
                "topP": 0.95,
            },
            "multiMedias": [],
        }))
    }

    fn read(&self, frame: &Value) -> Result<Option<Frame>, String> {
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
        // The event name arrives through the decoder's reserved key.
        let event = frame
            .get("__event")
            .or_else(|| frame.get("event"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if matches!(event, "message" | "text") {
            if let Some(text) = frame.get("content").and_then(Value::as_str) {
                if !text.is_empty() {
                    return Ok(Some(Frame {
                        text: Some(text.to_owned()),
                        cumulative: false,
                        ..Frame::default()
                    }));
                }
            }
        }
        if event == "usage" || frame.get("usage").is_some() {
            let usage = frame.get("usage").and_then(|usage| {
                let input = usage
                    .get("promptTokens")
                    .or_else(|| usage.get("prompt_tokens"))
                    .and_then(Value::as_u64);
                let output = usage
                    .get("completionTokens")
                    .or_else(|| usage.get("completion_tokens"))
                    .and_then(Value::as_u64);
                (input.is_some() || output.is_some()).then_some(Usage {
                    input_tokens: input,
                    output_tokens: output,
                    total_tokens: None,
                    ..Default::default()
                })
            });
            if let Some(usage) = usage {
                return Ok(Some(Frame {
                    usage: Some(usage),
                    ..Frame::default()
                }));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gateway_domain::{ChatMessage, MessageContent};

    fn request(model: &str) -> CanonicalRequest {
        CanonicalRequest {
            model: model.into(),
            messages: vec![
                ChatMessage {
                    role: "user".into(),
                    content: MessageContent::Text("hello".into()),
                    ..Default::default()
                },
                ChatMessage {
                    role: "assistant".into(),
                    content: MessageContent::Text("hi".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn the_preparation_query_reads_only_one_named_credential_field() {
        let prepare = Mimo.prepare(&request("mimo")).unwrap();
        assert_eq!(prepare.path, "open-apis/chat/conversation/save");
        assert_eq!(prepare.id_path, "data.conversationId");
        let query = prepare.query_credential.unwrap();
        assert_eq!(query.query_name, "xiaomichatbot_ph");
        assert_eq!(query.field, CredentialField::Named("ph_token"));
        // No fixed query string that could be confused with a redirect.
        assert!(prepare.query.is_none());
    }

    #[test]
    fn the_chat_body_is_the_private_shape() {
        let prepared = json!({"X-Conversation-Id": "conv-1"});
        let body = Mimo
            .build(&request("mimo-think"), Some("cookie"), Some(&prepared))
            .unwrap();
        assert_eq!(body["conversationId"], "conv-1");
        assert_eq!(body["query"], "user: hello\nassistant: hi");
        assert_eq!(body["modelConfig"]["model"], "mimo");
        assert_eq!(body["modelConfig"]["enableThinking"], true);
        assert!(body.get("messages").is_none());
        // The conversation id comes from the preparation hop; without it the
        // request cannot be built, even though the credential travels as a
        // cookie header and is not needed here.
        assert_eq!(
            Mimo.build(&request("mimo"), None, None).unwrap_err(),
            "MISSING_CONVERSATION_ID"
        );
    }

    #[test]
    fn the_bot_payload_carries_the_documented_fields() {
        let body = Mimo
            .build(
                &request("mimo-v2"),
                None,
                Some(&serde_json::json!({"X-Conversation-Id": "conv-1"})),
            )
            .unwrap();
        assert_eq!(body["conversationId"], "conv-1");
        assert_eq!(body["isEditedQuery"], false);
        assert_eq!(body["multiMedias"], serde_json::json!([]));
        assert_eq!(body["modelConfig"]["webSearchStatus"], "disabled");
        // The message id is 32 unhyphenated hex characters.
        let msg_id = body["msgId"].as_str().unwrap();
        assert_eq!(msg_id.len(), 32, "{msg_id}");
        assert!(msg_id.chars().all(|c| c.is_ascii_hexdigit()), "{msg_id}");
    }

    #[test]
    fn event_frames_are_read_and_errors_are_not_silent() {
        let delta = json!({"__event": "text", "content": "hi"});
        let read = Mimo.read(&delta).unwrap().unwrap();
        assert_eq!(read.text.as_deref(), Some("hi"));
        assert!(!read.cumulative);
        let usage =
            json!({"__event": "usage", "usage": {"promptTokens": 4, "completionTokens": 2}});
        let read = Mimo.read(&usage).unwrap().unwrap();
        assert_eq!(read.usage.unwrap().input_tokens, Some(4));
        assert!(Mimo.read(&Value::String("[ERROR]: quota".into())).is_err());
        assert!(Mimo.read(&json!({"code": 1})).is_err());
    }
}
