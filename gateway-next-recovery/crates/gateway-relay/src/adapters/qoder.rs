//! Qoder — COSY-signed request with an envelope SSE stream.
//!
//! Reference: `aigw2/crates/aigw-relay/src/qoder.rs` (from qoder2api-hub).
//! Three layers:
//! 1. identity: `GET {openapi}/api/v1/userinfo` (plain Bearer) returns the uid;
//! 2. data plane: `POST {gateway}/algo/api/v2/service/pro/sse/agent_chat_generation`
//!    with the official `baseprompt.json` template encoded by Qoder's custom
//!    Base64, signed by the COSY header group (see `qoder_cosy`);
//! 3. the reply is an *envelope* SSE: each frame is
//!    `{"headers":…,"body":"<inner OpenAI chunk>","statusCodeValue":200}`, and
//!    `{"body":"[DONE]"}` ends it. A non-200 status carries the error in `body`.
//!
//! The gateway has no model-catalogue source for this platform, so the requested
//! model name is used as the model key directly — the reference's own fallback
//! when no metadata is available.

use super::{Frame, PlatformAdapter};
use crate::adapters::qoder_cosy::{qoder_encode, CosySession};
use gateway_domain::CanonicalRequest;
use serde_json::{json, Value};

pub(crate) const CHAT_PATH: &str =
    "algo/api/v2/service/pro/sse/agent_chat_generation?FetchKeys=llm_model_result&AgentId=agent_common&Encode=1";
const BASE_PROMPT: &str = include_str!("qoder_baseprompt.json");
const USER_TYPE: &str = "personal_professional_trial";

/// A v4-shaped UUID: hyphens plus the mandated version and variant bits.
fn uuid_v4() -> String {
    let raw = crate::adapters::random_hex(32);
    let mut bytes: Vec<u8> = (0..16)
        .filter_map(|index| u8::from_str_radix(&raw[index * 2..index * 2 + 2], 16).ok())
        .collect();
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

fn base_prompt() -> Value {
    serde_json::from_str(BASE_PROMPT).unwrap_or_else(|_| json!({}))
}

/// Flatten messages into the template's message list.
fn flatten_messages(request: &CanonicalRequest) -> (Option<String>, Vec<Value>) {
    let mut system: Option<String> = None;
    let mut messages = Vec::new();
    for message in &request.messages {
        let text = match &message.content {
            gateway_domain::MessageContent::Text(text) => text.trim().to_owned(),
            _ => String::new(),
        };
        if text.is_empty() {
            continue;
        }
        match message.role.as_str() {
            "system" | "developer" => {
                if system.is_none() {
                    system = Some(text);
                }
            }
            "assistant" => messages.push(json!({"role": "assistant", "content": text})),
            _ => messages.push(json!({"role": "user", "content": text})),
        }
    }
    (system, messages)
}

/// Overlay the caller's turn onto the official template.
pub fn build_body(request: &CanonicalRequest, model_key: &str) -> Value {
    let mut body = base_prompt();
    let (system, flat) = flatten_messages(request);
    // The template's own example turns are dropped; only its system base is kept
    // when the caller supplied no system message.
    let template_system: Vec<Value> = body
        .get("messages")
        .and_then(Value::as_array)
        .map(|messages| {
            messages
                .iter()
                .filter(|message| message.get("role").and_then(Value::as_str) == Some("system"))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let mut messages: Vec<Value> = match &system {
        Some(text) => vec![json!({"role": "system", "content": text})],
        None => template_system,
    };
    messages.extend(flat.iter().cloned());
    body["messages"] = json!(messages);

    let prompt = flat
        .iter()
        .rev()
        .find_map(|message| {
            (message.get("role").and_then(Value::as_str) == Some("user"))
                .then(|| message.get("content").and_then(Value::as_str).unwrap_or(""))
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_default();

    // These are UUIDs on the wire, not bare hex: the reference mints them with the
    // v4 shape (hyphens plus the version/variant bits). A 32-character hex run is
    // a different identifier shape and the upstream may reject it.
    let id = uuid_v4();
    body["request_id"] = json!(id);
    body["chat_record_id"] = json!(id);
    body["request_set_id"] = json!(uuid_v4());
    body["session_id"] = json!(uuid_v4());
    body["stream"] = json!(true);
    body["agent_id"] = json!("agent_common");
    body["aliyun_user_type"] = json!(USER_TYPE);

    let mut model_config = body
        .get("model_config")
        .cloned()
        .unwrap_or_else(|| json!({}));
    model_config["key"] = json!(model_key);
    model_config["display_name"] = json!(model_key);
    model_config["model"] = json!("");
    model_config["format"] = json!("openai");
    model_config["source"] = json!("system");
    body["model_config"] = model_config;

    let mut context = body
        .get("chat_context")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let mut text = context.get("text").cloned().unwrap_or_else(|| json!({}));
    if !text.is_object() {
        text = json!({"type": "text", "text": ""});
    }
    text["text"] = json!(prompt);
    context["text"] = text;
    let mut extra = context.get("extra").cloned().unwrap_or_else(|| json!({}));
    if !extra.is_object() {
        extra = json!({});
    }
    let mut original = extra
        .get("originalContent")
        .cloned()
        .unwrap_or_else(|| json!({}));
    if !original.is_object() {
        original = json!({"type": "text", "text": ""});
    }
    original["text"] = json!(prompt);
    extra["originalContent"] = original;
    context["extra"] = extra;
    body["chat_context"] = context;
    body
}

/// A non-200 envelope status is an error the caller must not treat as text.
pub fn read_envelope_status(frame: &Value) -> Result<(), String> {
    match frame.get("statusCodeValue").and_then(Value::as_i64) {
        Some(status) if status != 200 => Err(format!("UPSTREAM_STATUS:{status}")),
        _ => Ok(()),
    }
}

/// The answer text carried by one envelope frame, if any.
pub fn read_envelope_text(frame: &Value) -> Option<String> {
    let body = frame.get("body")?;
    let inner = match body {
        Value::String(text) => {
            if text.trim() == "[DONE]" {
                return None;
            }
            serde_json::from_str::<Value>(text).unwrap_or(Value::Null)
        }
        other => other.clone(),
    };
    let mut pieces = String::new();
    for choice in inner.get("choices").and_then(Value::as_array)?.iter() {
        if let Some(piece) = choice
            .get("delta")
            .and_then(|delta| delta.get("content"))
            .and_then(Value::as_str)
        {
            pieces.push_str(piece);
        }
    }
    (!pieces.is_empty()).then_some(pieces)
}

pub struct Qoder;

/// Everything the host needs to send one signed request.
pub(crate) struct Prepared {
    pub body: String,
    pub cosy: CosySession,
    pub model_key: String,
}

impl Qoder {
    pub(crate) fn prepare(
        request: &CanonicalRequest,
        uid: &str,
        token: &str,
    ) -> Result<Prepared, String> {
        let model_key = request.model.clone();
        let body = build_body(request, &model_key);
        let plain = serde_json::to_vec(&body).map_err(|_| "ENCODE_FAILED".to_owned())?;
        let cosy = CosySession::new(uid, token)?;
        Ok(Prepared {
            body: qoder_encode(&plain),
            cosy,
            model_key,
        })
    }
}

impl PlatformAdapter for Qoder {
    fn id(&self) -> &'static str {
        "qoder"
    }

    fn build(
        &self,
        _request: &CanonicalRequest,
        _secret: Option<&str>,
        _prepared: Option<&Value>,
    ) -> Result<Value, String> {
        // The runner needs the uid from the identity hop before it can sign.
        Err("USE_RUN_QODER".to_owned())
    }

    fn read(&self, frame: &Value) -> Result<Option<Frame>, String> {
        read_envelope_status(frame)?;
        Ok(read_envelope_text(frame).map(|text| Frame {
            text: Some(text),
            cumulative: false,
            ..Frame::default()
        }))
    }

    fn model_catalog(&self) -> Option<super::ModelCatalogRequest> {
        Some(super::ModelCatalogRequest {
            path: "algo/api/v2/model/list",
            query: "Encode=1",
            // The catalogue is a GET *with a body*: qoder2api-hub's
            // `read_dynamic_models` signs `qoder_encode("{}")` and sends the same
            // bytes. A bare GET is rejected (403 there; we saw 400).
            body: Some(super::CatalogBody::QoderEmptyJson),
            headers: &[],
            // The catalogue call is COSY-signed, and the signature covers the
            // account's uid — which only the identity hop returns.
            identity: Some(super::CatalogIdentity {
                // The identity hop lives on the openapi host, not the inference
                // host in `base_url` — see qoder_accounts.cfg["openapi"] +
                // PATH_USERINFO. Calling it on api1 answers 404.
                path: "api/v1/userinfo",
                host: Some("https://openapi.qoder.sh"),
                value_paths: &["id", "user_id", "data.id", "uid"],
            }),
            shape: super::CatalogShape::QoderChat,
            // Qoder's own catalogue keys entries by `key` and shows `display_name`;
            // the id the official client sends is the display name. Entries missing
            // one are skipped rather than failing the whole sync.
            tolerant: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::random_hex;
    use gateway_domain::{ChatMessage, MessageContent};

    fn request() -> CanonicalRequest {
        CanonicalRequest {
            model: "qmodel-preview".into(),
            messages: vec![
                ChatMessage {
                    role: "system".into(),
                    content: MessageContent::Text("be brief".into()),
                    ..Default::default()
                },
                ChatMessage {
                    role: "user".into(),
                    content: MessageContent::Text("hello".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn the_body_overlays_the_template_with_the_caller_turns() {
        let body = build_body(&request(), "qmodel-preview");
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages[0]["role"], "system");
        assert_eq!(messages[0]["content"], "be brief");
        assert_eq!(messages[1]["content"], "hello");
        assert_eq!(body["model_config"]["key"], "qmodel-preview");
        assert_eq!(body["model_config"]["format"], "openai");
        assert_eq!(body["chat_context"]["text"]["text"], "hello");
        assert_eq!(
            body["chat_context"]["extra"]["originalContent"]["text"],
            "hello"
        );
        assert_eq!(body["stream"], true);
        assert_eq!(body["agent_id"], "agent_common");
        assert_eq!(body["aliyun_user_type"], USER_TYPE);
    }

    #[test]
    fn the_template_system_prompt_is_kept_when_the_caller_sends_none() {
        let mut without_system = request();
        without_system.messages.remove(0);
        let body = build_body(&without_system, "qmodel-preview");
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages[0]["role"], "system", "template base must survive");
        assert_eq!(messages.last().unwrap()["content"], "hello");
    }

    #[test]
    fn the_body_identifiers_have_the_uuid_shape() {
        // The reference mints v4 UUIDs; a bare 32-char hex run is a different
        // identifier shape, so this guards against regressing to one.
        let body = build_body(&request(), "qmodel-preview");
        for field in [
            "request_id",
            "chat_record_id",
            "request_set_id",
            "session_id",
        ] {
            let value = body[field].as_str().unwrap_or("");
            assert_eq!(value.len(), 36, "{field}: {value}");
            let parts: Vec<&str> = value.split('-').collect();
            assert_eq!(parts.len(), 5, "{field}: {value}");
            assert_eq!(parts[2].len(), 4, "{field}: {value}");
            assert!(parts[2].starts_with('4'), "{field} must be v4: {value}");
            assert!(
                matches!(parts[3].chars().next(), Some('8' | '9' | 'a' | 'b')),
                "{field} variant bits: {value}"
            );
        }
        assert_eq!(
            body["request_id"], body["chat_record_id"],
            "these two are one id"
        );
        assert_ne!(body["request_id"], body["request_set_id"]);
    }

    #[test]
    fn preparation_encodes_the_body_with_the_custom_alphabet() {
        let uid = random_hex(8);
        let token = random_hex(12);
        let prepared = Qoder::prepare(&request(), &uid, &token).unwrap();
        assert_eq!(prepared.model_key, "qmodel-preview");
        // Custom encoding never emits standard padding.
        assert!(!prepared.body.contains('='));
        // It must decode back to valid JSON with the expected model key.
        let decoded = crate::adapters::qoder_cosy::qoder_decode(&prepared.body);
        let value: Value = serde_json::from_slice(&decoded).unwrap();
        assert_eq!(value["model_config"]["key"], "qmodel-preview");
    }

    #[test]
    fn an_envelope_body_is_read_and_a_non_200_status_is_an_error() {
        let inner = json!({"choices": [{"delta": {"content": "ok"}}]}).to_string();
        let frame = Qoder
            .read(&json!({"statusCodeValue": 200, "body": inner}))
            .unwrap()
            .unwrap();
        assert_eq!(frame.text.as_deref(), Some("ok"));
        assert!(Qoder
            .read(&json!({"statusCodeValue": 500, "body": "boom"}))
            .is_err());
        assert!(Qoder
            .read(&json!({"statusCodeValue": 200, "body": "[DONE]"}))
            .unwrap()
            .is_none());
    }
}
