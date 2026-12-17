//! Qwen AI international web client (`chat.qwen.ai`).
//!
//! Reference: `aigw2/crates/aigw-relay/src/qwen.rs`, based on qwen3-reverse.
//!
//! A two-step private protocol: create a chat, then post an envelope to
//! `/api/v2/chat/completions?chat_id=…`. The login state is a bearer token **and**
//! a set of cookies; the operator supplies both as one credential string (a JSON
//! object, or a cookie transcript containing `token=`). The adapter splits it,
//! so the vault still holds one opaque value.
//!
//! Stream frames carry `delta.phase`: `think` and `thinking_summary` are
//! reasoning, `answer` is the reply. Mixing them would show the user the model's
//! private reasoning.

use super::{ExtractRule, Frame, PlatformAdapter, PrepareMethod, PrepareRequest};
use gateway_domain::{CanonicalRequest, MessageContent};
use serde_json::{json, Value};

const UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/145.0.0.0 Safari/537.36";

pub struct Qwen;

/// Split one credential into its bearer token and cookie transcript.
fn parse_credential(secret: &str) -> Result<(String, String), String> {
    let raw = secret.trim();
    if raw.is_empty() {
        return Err("MISSING_CREDENTIAL".into());
    }
    if raw.starts_with('{') {
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(raw) {
            let token = map
                .get("token")
                .or_else(|| map.get("accessToken"))
                .or_else(|| map.get("access_token"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_owned();
            let cookies = map
                .get("cookies")
                .or_else(|| map.get("cookie"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_owned();
            if token.is_empty() {
                return Err("MISSING_TOKEN".into());
            }
            return Ok((token, cookies));
        }
    }
    // A cookie transcript with a token entry. Both are needed by the platform.
    if raw.contains('=') && raw.contains(';') {
        let token = raw
            .split(';')
            .map(str::trim)
            .find_map(|part| part.strip_prefix("token="))
            .unwrap_or("")
            .trim()
            .to_owned();
        if token.is_empty() {
            return Err("MISSING_TOKEN".into());
        }
        return Ok((token, raw.to_owned()));
    }
    // A bare token is accepted; some deployments do not need cookies.
    Ok((raw.to_owned(), String::new()))
}

/// Strip a modifier suffix; the platform rejects it as a model id.
fn map_model(model: &str) -> &str {
    model
        .strip_suffix("-thinking")
        .or_else(|| model.strip_suffix("-fast"))
        .unwrap_or(model)
}

impl PlatformAdapter for Qwen {
    fn id(&self) -> &'static str {
        "qwen"
    }

    fn eof_completes_stream(&self) -> bool {
        // The wire format is Qwen phase-tagged frames, not OpenAI chunks. Forwarding it verbatim would hand the
        // caller frames it cannot parse, so every request goes through the
        // adapter's read path and is re-emitted as OpenAI frames.
        true
    }

    fn prepare(&self, _request: &CanonicalRequest) -> Option<PrepareRequest> {
        Some(PrepareRequest {
            path: "api/v2/chats/new".into(),
            query: None,
            query_credential: None,
            body: json!({}),
            id_header: "X-Chat-Id".into(),
            id_path: "data.data.id".into(),
            probe: None,
            id_in_path: false,
            method: PrepareMethod::Post,
            extract: ExtractRule::Json,
        })
    }

    fn headers(&self, _request: &CanonicalRequest, secret: Option<&str>) -> Vec<(String, String)> {
        // The stored credential is a compound JSON value, so the profile cannot
        // place it as a Bearer token directly. The host passes it here and the
        // adapter emits the two headers the platform actually checks.
        let Some(secret) = secret else {
            return Vec::new();
        };
        let Ok((token, cookies)) = parse_credential(secret) else {
            return Vec::new();
        };
        // The web client's browser identity group is required, including the
        // `bx-v` risk-control marker and the client-chrome hints; the reference
        // records that a request missing them is rejected.
        let mut headers = vec![
            ("accept".to_owned(), "application/json".to_owned()),
            ("accept-language".to_owned(), "zh-CN,zh;q=0.9".to_owned()),
            ("content-type".to_owned(), "application/json".to_owned()),
            ("source".to_owned(), "web".to_owned()),
            ("user-agent".to_owned(), UA.to_owned()),
            (
                "sec-ch-ua".to_owned(),
                r#""Not:A-Brand";v="99", "Google Chrome";v="145", "Chromium";v="145""#.to_owned(),
            ),
            ("sec-ch-ua-mobile".to_owned(), "?0".to_owned()),
            ("sec-ch-ua-platform".to_owned(), r#""macOS""#.to_owned()),
            ("sec-fetch-dest".to_owned(), "empty".to_owned()),
            ("sec-fetch-mode".to_owned(), "cors".to_owned()),
            ("sec-fetch-site".to_owned(), "same-origin".to_owned()),
            ("bx-v".to_owned(), "2.5.36".to_owned()),
            ("version".to_owned(), "0.2.7".to_owned()),
            (
                "timezone".to_owned(),
                "Mon Feb 23 2026 22:06:02 GMT+0800".to_owned(),
            ),
            ("origin".to_owned(), "https://chat.qwen.ai".to_owned()),
            ("x-request-id".to_owned(), crate::adapters::random_hex(32)),
            ("Authorization".to_owned(), format!("Bearer {token}")),
        ];
        if !cookies.is_empty() {
            headers.push(("Cookie".to_owned(), cookies));
        }
        headers
    }

    fn build(
        &self,
        request: &CanonicalRequest,
        secret: Option<&str>,
        prepared: Option<&Value>,
    ) -> Result<Value, String> {
        let (_, cookies) = parse_credential(secret.ok_or("MISSING_CREDENTIAL")?)?;
        let chat_id = prepared
            .and_then(|value| value.get("X-Chat-Id"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .ok_or("MISSING_CHAT_ID")?;
        let system = request
            .messages
            .iter()
            .filter(|message| message.role == "system" || message.role == "developer")
            .filter_map(|message| match &message.content {
                MessageContent::Text(text) if !text.trim().is_empty() => Some(text.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        let user = request
            .messages
            .iter()
            .rev()
            .find(|message| message.role == "user")
            .and_then(|message| match &message.content {
                MessageContent::Text(text) if !text.trim().is_empty() => Some(text.clone()),
                _ => None,
            })
            .ok_or("EMPTY_PROMPT")?;
        let content = if system.is_empty() {
            user
        } else {
            format!("{system}\n\nUser: {user}")
        };
        let thinking = request.model.contains("-thinking");
        let model = map_model(&request.model).to_owned();
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or(0);
        let mut payload = json!({
            "stream": true,
            "version": "2.1",
            "incremental_output": true,
            "chat_id": chat_id,
            "chat_mode": "normal",
            "model": model,
            "parent_id": Value::Null,
            "messages": [{
                "fid": super::random_hex(16),
                "parentId": Value::Null,
                "childrenIds": [super::random_hex(16)],
                "role": "user",
                "content": content,
                "user_action": "chat",
                "files": [],
                "timestamp": timestamp,
                "models": [model],
                "chat_type": "t2t",
                "feature_config": {
                    "thinking_enabled": thinking,
                    "output_schema": "phase",
                    "research_mode": "normal",
                    "auto_thinking": thinking,
                    "thinking_format": "summary",
                    "auto_search": false,
                },
                "extra": {"meta": {"subChatType": "t2t"}},
                "sub_chat_type": "t2t",
                "parent_id": Value::Null,
            }],
            "timestamp": timestamp + 1,
        });
        // Cookies are part of the login state. They travel in the body's `cookies`
        // field so the host's credential handling remains explicit, rather than
        // an adapter reaching into storage.
        if !cookies.is_empty() {
            payload["cookies"] = Value::String(cookies);
        }
        Ok(payload)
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
        let delta = match frame.get("delta") {
            Some(delta) => delta,
            None => return Ok(None),
        };
        let phase = delta
            .get("phase")
            .and_then(Value::as_str)
            .unwrap_or("answer");
        if phase == "think" || phase == "thinking_summary" {
            // Reasoning is not the answer, even when it arrives in `content`.
            return Ok(None);
        }
        if let Some(content) = delta.get("content").and_then(Value::as_str) {
            if !content.is_empty() {
                return Ok(Some(Frame {
                    text: Some(content.to_owned()),
                    cumulative: false,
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
    use gateway_domain::ChatMessage;

    fn request() -> CanonicalRequest {
        CanonicalRequest {
            model: "qwen3-thinking".into(),
            messages: vec![
                ChatMessage {
                    role: "system".into(),
                    content: MessageContent::Text("be terse".into()),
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
    fn one_credential_string_provides_both_token_and_cookies() {
        let json_cred = r#"{"token":"tok-1","cookies":"a=1; b=2"}"#;
        assert_eq!(
            parse_credential(json_cred).unwrap(),
            ("tok-1".into(), "a=1; b=2".into())
        );
        let cookie = "token=tok-2; a=1; b=2";
        assert_eq!(
            parse_credential(cookie).unwrap(),
            ("tok-2".into(), cookie.to_owned())
        );
        assert!(parse_credential("a=1; b=2").is_err());
        assert!(parse_credential("").is_err());
    }

    #[test]
    fn the_envelope_is_private_and_the_model_suffix_is_stripped() {
        let prepared = json!({"X-Chat-Id": "chat-1"});
        let body = Qwen
            .build(
                &request(),
                Some(r#"{"token":"t","cookies":"a=1"}"#),
                Some(&prepared),
            )
            .unwrap();
        assert_eq!(body["chat_id"], "chat-1");
        assert_eq!(body["model"], "qwen3");
        assert_eq!(body["messages"][0]["content"], "be terse\n\nUser: hello");
        assert_eq!(
            body["messages"][0]["feature_config"]["thinking_enabled"],
            true
        );
        assert_eq!(body["cookies"], "a=1");
        assert_eq!(
            Qwen.build(&request(), Some("t"), None).unwrap_err(),
            "MISSING_CHAT_ID"
        );
    }

    #[test]
    fn reasoning_phases_are_not_answer_text() {
        for phase in ["think", "thinking_summary"] {
            let frame = json!({"delta": {"phase": phase, "content": "reasoning"}});
            assert!(Qwen.read(&frame).unwrap().is_none());
        }
        let answer = json!({"delta": {"phase": "answer", "content": "hello"}});
        let read = Qwen.read(&answer).unwrap().unwrap();
        assert_eq!(read.text.as_deref(), Some("hello"));
        assert!(!read.cumulative);
        assert!(Qwen.read(&Value::String("[ERROR]: busy".into())).is_err());
    }
}
