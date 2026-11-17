//! Yuanbao (yuanbao.tencent.com) — two-hop Cookie protocol.
//!
//! Reference: `aigw2/crates/aigw-relay/src/yuanbao.rs`. A conversation must be
//! created first; its id is part of the chat URL. The stream is SSE with
//! `event: message` frames whose payload `type` is `think` (reasoning, never the
//! answer) or `text` (the answer, in `msg`).
//!
//! The credential is the login Cookie and must carry `hy_user` and `hy_token`;
//! the adapter rebuilds exactly those two entries rather than forwarding an
//! arbitrary Cookie blob.

use super::{ExtractRule, Frame, PlatformAdapter, PrepareMethod, PrepareRequest};
use gateway_domain::CanonicalRequest;
use serde_json::{json, Value};

const AGENT_ID: &str = "naQivTmsDa";
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// Pull `hy_user` / `hy_token` out of a Cookie header.
fn cookie_fields(secret: &str) -> Result<(String, String), String> {
    let mut user = String::new();
    let mut token = String::new();
    for part in secret.split(';') {
        let part = part.trim();
        if let Some(value) = part.strip_prefix("hy_user=") {
            user = value.to_owned();
        } else if let Some(value) = part.strip_prefix("hy_token=") {
            token = value.to_owned();
        }
    }
    if user.is_empty() || token.is_empty() {
        return Err("COOKIE_MISSING_HY_FIELDS".to_owned());
    }
    Ok((user, token))
}

fn chat_model_id(model: &str) -> &'static str {
    if model.contains("r1") {
        "deep_seek"
    } else {
        "deep_seek_v3"
    }
}

/// The reference labels each turn after the first; the first turn is sent as-is.
fn build_prompt(request: &CanonicalRequest) -> String {
    let mut parts: Vec<String> = Vec::new();
    for message in &request.messages {
        let text = match &message.content {
            gateway_domain::MessageContent::Text(text) => text.trim().to_owned(),
            _ => String::new(),
        };
        if text.is_empty() {
            continue;
        }
        if parts.is_empty() {
            parts.push(text);
        } else {
            parts.push(format!("#[{}]\n{}\n\n", message.role.trim(), text));
        }
    }
    parts.concat()
}

pub struct Yuanbao;

impl PlatformAdapter for Yuanbao {
    fn id(&self) -> &'static str {
        "yuanbao"
    }

    fn eof_completes_stream(&self) -> bool {
        // The stream ends without a sentinel after the stopReason frame.
        true
    }

    fn prepare(&self, _request: &CanonicalRequest) -> Option<PrepareRequest> {
        Some(PrepareRequest {
            path: "api/user/agent/conversation/create".into(),
            query: None,
            query_credential: None,
            body: json!({"agentId": AGENT_ID}),
            id_header: String::new(),
            id_path: "id".into(),
            probe: None,
            // The conversation id is a URL path segment, not a header.
            id_in_path: true,
            method: PrepareMethod::Post,
            extract: ExtractRule::Json,
        })
    }

    fn headers(&self, _request: &CanonicalRequest, secret: Option<&str>) -> Vec<(String, String)> {
        let Some(raw) = secret else {
            return Vec::new();
        };
        let Ok((user, token)) = cookie_fields(raw) else {
            return Vec::new();
        };
        vec![
            (
                "cookie".to_owned(),
                format!("hy_source=web; hy_user={user}; hy_token={token}"),
            ),
            (
                "origin".to_owned(),
                "https://yuanbao.tencent.com".to_owned(),
            ),
            (
                "referer".to_owned(),
                format!("https://yuanbao.tencent.com/chat/{AGENT_ID}"),
            ),
            ("x-agentid".to_owned(), AGENT_ID.to_owned()),
            ("content-type".to_owned(), "application/json".to_owned()),
            ("user-agent".to_owned(), UA.to_owned()),
        ]
    }

    fn build(
        &self,
        request: &CanonicalRequest,
        _secret: Option<&str>,
        prepared: Option<&Value>,
    ) -> Result<Value, String> {
        if prepared
            .and_then(|value| value.get("path_id"))
            .and_then(Value::as_str)
            .is_none()
        {
            return Err("CONVERSATION_ID_MISSING".to_owned());
        }
        let prompt = build_prompt(request);
        if prompt.trim().is_empty() {
            return Err("EMPTY_PROMPT".to_owned());
        }
        Ok(json!({
            "model": "gpt_175B_0404",
            "prompt": prompt,
            "plugin": "Adaptive",
            "displayPrompt": prompt,
            "displayPromptType": 1,
            "options": {"imageIntention": {
                "needIntentionModel": true,
                "backendUpdateFlag": 2,
                "intentionStatus": true,
            }},
            "multimedia": [],
            "agentId": AGENT_ID,
            "supportHint": 1,
            "version": "v2",
            "chatModelId": chat_model_id(&request.model),
        }))
    }

    fn read(&self, frame: &Value) -> Result<Option<Frame>, String> {
        match frame.get("type").and_then(Value::as_str).unwrap_or("") {
            "text" => {
                let text = frame
                    .get("msg")
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty());
                Ok(text.map(|text| Frame {
                    text: Some(text.to_owned()),
                    cumulative: false,
                    ..Frame::default()
                }))
            }
            // Reasoning is not the answer.
            "think" => Ok(None),
            _ => Ok(None),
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
            model: "yuanbao-r1".into(),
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
            ],
            ..Default::default()
        }
    }

    #[test]
    fn cookie_fields_are_required_and_extracted() {
        let user = random_hex(8);
        let token = random_hex(8);
        let cookie = format!("other=1; hy_user={user}; hy_token={token}");
        assert_eq!(cookie_fields(&cookie).unwrap(), (user, token));
        assert!(cookie_fields("hy_user=only").is_err());
        assert!(cookie_fields("nothing=1").is_err());
    }

    #[test]
    fn prepare_creates_a_conversation_whose_id_goes_in_the_path() {
        let prepare = Yuanbao.prepare(&request()).unwrap();
        assert_eq!(prepare.path, "api/user/agent/conversation/create");
        assert_eq!(prepare.id_path, "id");
        assert!(prepare.id_in_path);
        assert_eq!(prepare.body["agentId"], AGENT_ID);
    }

    #[test]
    fn build_requires_the_conversation_and_flattens_turns() {
        assert!(Yuanbao.build(&request(), None, None).is_err());
        let body = Yuanbao
            .build(&request(), None, Some(&json!({"path_id": "c-1"})))
            .unwrap();
        assert_eq!(body["chatModelId"], "deep_seek");
        let prompt = body["prompt"].as_str().unwrap();
        assert_eq!(prompt, "first#[assistant]\nreply\n\n");
    }

    #[test]
    fn headers_rebuild_only_the_two_cookie_entries() {
        let user = random_hex(8);
        let token = random_hex(8);
        let cookie = format!("session=secret; hy_user={user}; hy_token={token}");
        let headers = Yuanbao.headers(&request(), Some(&cookie));
        let sent = headers
            .iter()
            .find(|(name, _)| name == "cookie")
            .map(|(_, value)| value.as_str())
            .unwrap();
        assert_eq!(
            sent,
            format!("hy_source=web; hy_user={user}; hy_token={token}")
        );
        assert!(
            !sent.contains("session="),
            "unrelated cookies must not be forwarded"
        );
    }

    #[test]
    fn text_is_the_answer_and_think_is_not() {
        let text = random_hex(6);
        let frame = Yuanbao
            .read(&json!({"type": "text", "msg": text}))
            .unwrap()
            .unwrap();
        assert_eq!(frame.text.as_deref(), Some(text.as_str()));
        assert!(Yuanbao
            .read(&json!({"type": "think", "content": "hidden"}))
            .unwrap()
            .is_none());
        assert!(Yuanbao.read(&json!({"type": "other"})).unwrap().is_none());
    }
}
