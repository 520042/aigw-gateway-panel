//! Doubao (doubao.com samantha) — Cookie-authenticated web protocol.
//!
//! Reference: `aigw2/crates/aigw-relay/src/doubao.rs`. The endpoint is
//! `/samantha/chat/completion`, which needs only a login Cookie plus a derived
//! 19-digit `device_id`/`web_id` in the query string. Responses are SSE whose
//! `event_data` is a nested JSON string; the answer is only in `content_type`
//! 10000/2001/2008/2071, and 2008 is thought, not text.
//!
//! Deliberate difference from the reference: this adapter always starts a new
//! conversation and sends the whole flattened dialogue as one message. The
//! reference keeps a 30-minute `conversation_id` cache in a global map; a cache
//! in an adapter singleton is shared mutable state across callers, and losing
//! history silently when it expires is worse than sending it every time.

use super::{Frame, PlatformAdapter};
use crate::adapters::random_hex;
use gateway_domain::CanonicalRequest;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const BOT_ID: &str = "7338286299411103781";
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// Stable 19-digit client identity derived from the credential.
/// Nanoseconds since the epoch, the clock the reference's local ids come from.
fn nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0)
}

fn device_ids(secret: &str) -> (String, String) {
    let mut hasher = Sha256::new();
    hasher.update(format!("doubao{secret}").as_bytes());
    let digest: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let digits: String = i128::from_str_radix(&digest[..14], 16)
        .unwrap_or(0)
        .to_string()
        .chars()
        .take(19)
        .collect();
    let digits = format!("{digits:0<19}");
    (digits.clone(), digits)
}

fn mode_flags(model: &str) -> Value {
    match model {
        "doubao-think" => json!({"use_deep_think": true}),
        "doubao-expert" => {
            json!({"use_deep_think": true, "use_auto_cot": true, "use_search": true})
        }
        "doubao-coding" => json!({"use_auto_cot": true}),
        "doubao-2.1-pro" => json!({"use_deep_think": true}),
        _ => json!({}),
    }
}

fn conversation_text(request: &CanonicalRequest) -> String {
    let mut lines = Vec::new();
    for message in &request.messages {
        let text = match &message.content {
            gateway_domain::MessageContent::Text(text) => text.trim().to_owned(),
            _ => String::new(),
        };
        if text.is_empty() {
            continue;
        }
        match message.role.as_str() {
            "system" | "developer" => lines.push(text),
            "assistant" => lines.push(format!("Assistant: {text}")),
            _ => lines.push(format!("User: {text}")),
        }
    }
    lines.join("\n\n")
}

fn extract(inner: &Value) -> (String, String) {
    let mut text = String::new();
    let mut thought = String::new();
    if let Some(message) = inner.get("message") {
        let content_type = message
            .get("content_type")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if matches!(content_type, 10000 | 2001 | 2008 | 2071) {
            let raw = message.get("content").cloned().unwrap_or(json!(""));
            let content: Value = match &raw {
                Value::String(s) if !s.is_empty() => {
                    serde_json::from_str(s).unwrap_or_else(|_| json!({"text": s}))
                }
                other => other.clone(),
            };
            let mut piece = content
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let mut reasoning = content
                .get("thinking")
                .or_else(|| content.get("reasoning_content"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            if content_type == 2008 && reasoning.is_empty() {
                reasoning = piece;
                piece = String::new();
            }
            text.push_str(&piece);
            thought.push_str(&reasoning);
        }
    }
    let _ = thought;
    (text, thought)
}

pub struct Doubao;

impl PlatformAdapter for Doubao {
    fn id(&self) -> &'static str {
        "doubao"
    }

    fn eof_completes_stream(&self) -> bool {
        // The samantha stream has no sentinel: it ends with an event_type 2002
        // status frame. Ending cleanly after real text is the completion signal.
        true
    }

    fn query(&self, _request: &CanonicalRequest, secret: Option<&str>) -> Vec<(String, String)> {
        let Some(secret) = secret.filter(|value| !value.is_empty()) else {
            return Vec::new();
        };
        let (device, web) = device_ids(secret);
        [
            ("aid", "497858".to_owned()),
            ("device_id", device.clone()),
            ("device_platform", "web".to_owned()),
            ("language", "zh".to_owned()),
            ("pc_version", "3.17.3".to_owned()),
            ("pkg_type", "release_version".to_owned()),
            ("real_aid", "497858".to_owned()),
            ("region", "CN".to_owned()),
            ("samantha_web", "1".to_owned()),
            ("sys_region", "CN".to_owned()),
            ("tea_uuid", device),
            ("use-olympus-account", "1".to_owned()),
            ("version_code", "20800".to_owned()),
            ("web_id", web),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
    }

    fn headers(&self, _request: &CanonicalRequest, secret: Option<&str>) -> Vec<(String, String)> {
        let Some(secret) = secret.filter(|value| !value.is_empty()) else {
            return Vec::new();
        };
        vec![
            ("content-type".to_owned(), "application/json".to_owned()),
            ("accept".to_owned(), "text/event-stream".to_owned()),
            // The web client asks the gateway to keep event_data as a string.
            ("agw-js-conv".to_owned(), "str".to_owned()),
            ("cookie".to_owned(), secret.to_owned()),
            ("origin".to_owned(), "https://www.doubao.com".to_owned()),
            (
                "referer".to_owned(),
                "https://www.doubao.com/chat/".to_owned(),
            ),
            ("user-agent".to_owned(), UA.to_owned()),
            (
                "x-flow-trace".to_owned(),
                json!({"trace_id": random_hex(32), "span_id": random_hex(32)}).to_string(),
            ),
        ]
    }

    fn build(
        &self,
        request: &CanonicalRequest,
        _secret: Option<&str>,
        _prepared: Option<&Value>,
    ) -> Result<Value, String> {
        let prompt = conversation_text(request);
        if prompt.trim().is_empty() {
            return Err("EMPTY_PROMPT".to_owned());
        }
        let flags = mode_flags(&request.model);
        let flag = |name: &str| flags.get(name).and_then(Value::as_bool).unwrap_or(false);
        let mut ext = json!({});
        if flag("use_deep_think") {
            ext["use_deep_think"] = json!("1");
        }
        if flag("use_search") {
            ext["use_search"] = json!("1");
        }
        Ok(json!({
            "bot_id": BOT_ID,
            "completion_option": {
                "is_regen": false,
                "with_suggest": false,
                // Always start fresh: history travels inside the prompt.
                "need_create_conversation": true,
                "launch_stage": 1,
                "use_auto_cot": flag("use_auto_cot"),
                "use_deep_think": flag("use_deep_think"),
            },
            "conversation_id": "0",
            // These two are client-side correlation ids, and the reference derives
            // them from the clock: the conversation id is a decimal nanosecond
            // value, the message id its hex form. Random values have a different
            // shape and the platform may validate it.
            "local_conversation_id": format!("local_{}", nanos() % 100_000_000_000_000_000),
            "local_message_id": format!("{:x}", nanos()),
            "messages": [{
                "content": json!({"text": prompt}).to_string(),
                "content_type": 2001,
                "attachments": [],
                "references": [],
            }],
            "ext": ext,
        }))
    }

    fn read(&self, frame: &Value) -> Result<Option<Frame>, String> {
        // The host passes the outer SSE object; event_data may be a JSON string.
        let event_type = frame.get("event_type").and_then(Value::as_i64).unwrap_or(0);
        if event_type != 2001 {
            return Ok(None);
        }
        let inner = match frame.get("event_data") {
            Some(Value::String(raw)) if !raw.is_empty() => {
                serde_json::from_str(raw).unwrap_or(Value::Null)
            }
            Some(other) => other.clone(),
            None => Value::Null,
        };
        let (text, _thought) = extract(&inner);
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
    use crate::adapters::random_hex;
    use gateway_domain::{ChatMessage, MessageContent};

    fn request() -> CanonicalRequest {
        CanonicalRequest {
            model: "doubao-think".into(),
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
                ChatMessage {
                    role: "user".into(),
                    content: MessageContent::Text("again".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn device_identity_is_nineteen_digits_and_stable() {
        let secret = random_hex(24);
        let (device, web) = device_ids(&secret);
        assert_eq!(device.len(), 19);
        assert_eq!(device, web);
        assert!(device.chars().all(|c| c.is_ascii_digit()));
        assert_eq!(device_ids(&secret), (device.clone(), device.clone()));
        assert_ne!(device_ids(&random_hex(24)).0, device);
    }

    #[test]
    fn query_carries_derived_identity_and_protocol_version() {
        let secret = random_hex(24);
        let pairs = Doubao.query(&request(), Some(&secret));
        let get = |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        assert_eq!(get("samantha_web").as_deref(), Some("1"));
        assert_eq!(get("aid").as_deref(), Some("497858"));
        assert_eq!(get("device_id"), Some(device_ids(&secret).0.clone()));
        assert!(Doubao.query(&request(), None).is_empty());
    }

    #[test]
    fn headers_carry_the_cookie_as_the_credential() {
        let secret = random_hex(24);
        let headers = Doubao.headers(&request(), Some(&secret));
        let cookie = headers
            .iter()
            .find(|(name, _)| name == "cookie")
            .map(|(_, value)| value.as_str());
        assert_eq!(cookie, Some(secret.as_str()));
        assert!(headers
            .iter()
            .any(|(name, value)| name == "agw-js-conv" && value == "str"));
    }

    #[test]
    fn build_flattens_the_dialogue_and_sets_thinking_flag() {
        let body = Doubao.build(&request(), Some("cookie"), None).unwrap();
        assert_eq!(body["conversation_id"], "0");
        assert_eq!(body["completion_option"]["need_create_conversation"], true);
        assert_eq!(body["completion_option"]["use_deep_think"], true);
        assert_eq!(body["ext"]["use_deep_think"], "1");
        let content = body["messages"][0]["content"].as_str().unwrap();
        assert!(content.contains("User: hello"));
        assert!(content.contains("Assistant: hi"));
        assert!(content.contains("User: again"));
    }

    #[test]
    fn nested_event_data_text_is_read_and_thought_is_excluded() {
        let text = random_hex(6);
        let inner = json!({"message": {"content_type": 10000, "content": json!({"text": text}).to_string()}});
        let outer = json!({"event_type": 2001, "event_data": inner.to_string()});
        let frame = Doubao.read(&outer).unwrap().unwrap();
        assert_eq!(frame.text.as_deref(), Some(text.as_str()));

        let thought = random_hex(6);
        let thinking = json!({"message": {"content_type": 2008, "content": json!({"text": thought}).to_string()}});
        let outer = json!({"event_type": 2001, "event_data": thinking.to_string()});
        assert!(Doubao.read(&outer).unwrap().is_none());

        assert!(Doubao
            .read(&json!({"event_type": 2002, "event_data": "{}"}))
            .unwrap()
            .is_none());
    }
}
