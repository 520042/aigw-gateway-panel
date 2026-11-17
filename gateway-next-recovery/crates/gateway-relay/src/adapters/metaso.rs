//! Metaso (metaso.cn) — AI search with a bootstrap meta-token.
//!
//! Reference: `aigw2/crates/aigw-relay/src/metaso.rs` (from rsfree/metaso,
//! 2026-09). The chain is:
//! 1. `GET /` and read `<meta id="meta-token" content="...">` from the HTML;
//! 2. `POST /api/search/chat` with that token in the body, only streaming.
//!
//! The ticket layer checks that fingerprint cookies merely *exist*, so
//! same-shaped random values are accepted; a login pair (`uid` + `sid`) raises
//! the quota. Content frames are already OpenAI `choices[].delta` shaped.
//!
//! Credential is optional: empty means anonymous. `uid-sid` or a Cookie
//! containing both fields means logged in. The split takes the *last* `-`
//! because a real uid is `u-<hex>`; splitting from the left would forward half
//! a uid and silently drop the account back to the anonymous quota.

use super::{ExtractRule, Frame, PlatformAdapter, PrepareMethod, PrepareRequest};
use crate::adapters::random_hex;
use gateway_domain::CanonicalRequest;
use serde_json::{json, Value};

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

fn rand_alnum(count: usize) -> String {
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let bytes = random_hex(count * 2);
    let mut out = String::with_capacity(count);
    let mut index = 0;
    while out.len() < count && index + 1 < bytes.len() {
        let value = u8::from_str_radix(&bytes[index..index + 2], 16).unwrap_or(0) as usize;
        out.push(ALPHABET[value % ALPHABET.len()] as char);
        index += 2;
    }
    out
}

/// A v4-shaped but *hyphen-free* 32-hex id.
///
/// The reference sets the version and variant bits and then hex-encodes all 16
/// bytes, so there are no hyphens. The shape matters because the platform
/// prefixes these values with `temp-` and may validate the remainder.
fn temp_uuid() -> String {
    let raw = random_hex(32);
    let mut bytes: Vec<u8> = (0..16)
        .filter_map(|index| u8::from_str_radix(&raw[index * 2..index * 2 + 2], 16).ok())
        .collect();
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Login cookie fragment, or empty for anonymous use.
fn login_cookie(secret: &str) -> String {
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.contains("uid=") && trimmed.contains("sid=") {
        let mut uid = String::new();
        let mut sid = String::new();
        for part in trimmed.split(';') {
            let part = part.trim();
            if let Some(value) = part.strip_prefix("uid=") {
                uid = value.to_owned();
            } else if let Some(value) = part.strip_prefix("sid=") {
                sid = value.to_owned();
            }
        }
        if !uid.is_empty() && !sid.is_empty() {
            return format!("uid={uid}; sid={sid};");
        }
    }
    // `uid-sid`: split from the right, because both halves may contain '-'.
    if !trimmed.contains(' ') && !trimmed.contains('=') && trimmed.contains('-') {
        if let Some((uid, sid)) = trimmed.rsplit_once('-') {
            if !uid.is_empty() && !sid.is_empty() {
                return format!("uid={uid}; sid={sid};");
            }
        }
    }
    String::new()
}

fn build_cookie(secret: &str) -> String {
    format!(
        "tid={}; _c_WBKFRo={}; _nb_ioWEgULi=; {}",
        rand_alnum(36),
        rand_alnum(40),
        login_cookie(secret)
    )
}

/// Model name -> (mode, engineType). The reference's table, unchanged.
fn route(model: &str) -> (&'static str, &'static str) {
    match model {
        "metaso:concise" | "metaso-concise" | "concise" => ("concise", ""),
        "metaso:research" | "metaso-research" | "research" => ("research", ""),
        "metaso:scholar" | "metaso-scholar" | "scholar" => ("detail", "scholar"),
        "metaso:video" | "metaso-video" | "video" => ("detail", "video"),
        "metaso:deepresearch" | "deepresearch" => ("strong-research", ""),
        _ => ("detail", ""),
    }
}

/// A search engine takes one query; the last user turn is it, system goes first.
fn build_query(request: &CanonicalRequest) -> String {
    let mut system = String::new();
    let mut turns = Vec::new();
    for message in &request.messages {
        let text = match &message.content {
            gateway_domain::MessageContent::Text(text) => text.trim().to_owned(),
            _ => String::new(),
        };
        if text.is_empty() {
            continue;
        }
        if message.role == "system" || message.role == "developer" {
            system.push_str(&text);
            system.push('\n');
        } else {
            turns.push(text);
        }
    }
    let query = turns.pop().unwrap_or_default();
    if system.trim().is_empty() {
        query
    } else {
        format!("{}\n\n{query}", system.trim())
    }
}

pub struct Metaso;

impl PlatformAdapter for Metaso {
    fn id(&self) -> &'static str {
        "metaso"
    }

    fn eof_completes_stream(&self) -> bool {
        // The stream has heartbeat frames and no sentinel; it ends after the
        // last content frame.
        true
    }

    fn prepare(&self, _request: &CanonicalRequest) -> Option<PrepareRequest> {
        Some(PrepareRequest {
            // The bootstrap token is embedded in the home page, so this hop is a
            // GET whose reply is HTML rather than JSON.
            path: String::new(),
            query: None,
            query_credential: None,
            body: json!({}),
            // The token is not a header name; this key only carries it from the
            // preparation hop to `build`.
            id_header: "token".to_owned(),
            id_path: String::new(),
            probe: None,
            id_in_path: false,
            method: PrepareMethod::Get,
            extract: ExtractRule::HtmlMeta("meta-token"),
        })
    }

    fn headers(&self, _request: &CanonicalRequest, secret: Option<&str>) -> Vec<(String, String)> {
        // Anonymous access is real here, so a missing credential is not an error.
        let secret = secret.unwrap_or("");
        vec![
            ("user-agent".to_owned(), UA.to_owned()),
            ("accept-language".to_owned(), "zh-CN".to_owned()),
            ("cookie".to_owned(), build_cookie(secret)),
        ]
    }

    fn build(
        &self,
        request: &CanonicalRequest,
        _secret: Option<&str>,
        prepared: Option<&Value>,
    ) -> Result<Value, String> {
        let token = prepared
            .and_then(|value| value.get("token"))
            .and_then(Value::as_str)
            .ok_or_else(|| "META_TOKEN_MISSING".to_owned())?;
        let query = build_query(request);
        if query.trim().is_empty() {
            return Err("EMPTY_QUERY".to_owned());
        }
        let (mode, engine) = route(&request.model);
        let message = json!({
            "id": format!("temp-{}", temp_uuid()),
            "key": format!("temp-{}", temp_uuid()),
            "conversationId": format!("temp-{}", temp_uuid()),
            "role": "user",
            "content": query,
            "markdownContent": query,
            "engineType": engine,
            "filter": "all",
            "contentType": 0,
            "outputHtml": false,
            "mode": mode,
            "model": null,
            "outputStyle": "正常",
        });
        Ok(json!({
            "model": null,
            "stream": true,
            "messages": [message],
            "engineType": engine,
            "mode": mode,
            "filter": "all",
            "outputHtml": false,
            "outputStyle": "正常",
            "darkMode": false,
            "outputLanguage": "中文",
            "htmlNoDisplayEnable": true,
            "displayContent": query,
            "metaso-pc": "pc",
            "token": token,
        }))
    }

    fn read(&self, frame: &Value) -> Result<Option<Frame>, String> {
        // Control frames: heartbeats and conversation setup carry no text.
        if let Some(kind) = frame.get("type").and_then(Value::as_str) {
            match kind {
                "error" => {
                    let code = frame.get("code").and_then(Value::as_i64).unwrap_or(0);
                    return Err(format!("UPSTREAM_ERROR:{code}"));
                }
                _ => return Ok(None),
            }
        }
        let mut text = String::new();
        let mut thought = String::new();
        if let Some(choices) = frame.get("choices").and_then(Value::as_array) {
            for choice in choices {
                if let Some(delta) = choice.get("delta") {
                    if let Some(piece) = delta.get("content").and_then(Value::as_str) {
                        text.push_str(piece);
                    }
                    if let Some(piece) = delta.get("reasoning_content").and_then(Value::as_str) {
                        thought.push_str(piece);
                    }
                }
            }
        }
        let _ = thought;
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
            model: "metaso:scholar".into(),
            messages: vec![
                ChatMessage {
                    role: "system".into(),
                    content: MessageContent::Text("be brief".into()),
                    ..Default::default()
                },
                ChatMessage {
                    role: "user".into(),
                    content: MessageContent::Text("first".into()),
                    ..Default::default()
                },
                ChatMessage {
                    role: "user".into(),
                    content: MessageContent::Text("latest question".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn prepare_is_a_get_of_the_home_page_for_a_meta_token() {
        let prepare = Metaso.prepare(&request()).unwrap();
        assert_eq!(prepare.method, PrepareMethod::Get);
        assert_eq!(prepare.extract, ExtractRule::HtmlMeta("meta-token"));
    }

    #[test]
    fn ticket_cookies_exist_and_anonymous_is_allowed() {
        let cookie = {
            let headers = Metaso.headers(&request(), None);
            headers
                .into_iter()
                .find(|(name, _)| name == "cookie")
                .map(|(_, value)| value)
                .unwrap()
        };
        assert!(cookie.contains("tid="));
        assert!(cookie.contains("_c_WBKFRo="));
        // No login pair for anonymous use.
        assert!(!cookie.contains("uid="));
    }

    #[test]
    fn login_credentials_parse_from_cookie_and_uid_dash_sid() {
        let uid = random_hex(6);
        let sid = random_hex(6);
        let cookie = format!("other=1; uid={uid}; sid={sid}");
        assert_eq!(login_cookie(&cookie), format!("uid={uid}; sid={sid};"));
        // uid may itself contain '-', so the split must be from the right.
        let dashed = format!("u-{uid}-{sid}");
        assert_eq!(login_cookie(&dashed), format!("uid=u-{uid}; sid={sid};"));
        assert_eq!(login_cookie(""), "");
    }

    #[test]
    fn build_requires_the_bootstrap_token() {
        assert!(Metaso.build(&request(), None, None).is_err());
        assert!(Metaso
            .build(&request(), None, Some(&json!({"token": "tok"})))
            .is_ok());
    }

    #[test]
    fn only_the_last_turn_is_the_query_and_system_goes_first() {
        assert_eq!(build_query(&request()), "be brief\n\nlatest question");
        assert_eq!(route("metaso:scholar"), ("detail", "scholar"));
        assert_eq!(route("concise"), ("concise", ""));
        assert_eq!(route("unknown"), ("detail", ""));
    }

    #[test]
    fn content_deltas_are_answers_and_control_frames_are_not() {
        let text = random_hex(6);
        let frame = Metaso
            .read(&json!({"choices": [{"delta": {"content": text}}]}))
            .unwrap()
            .unwrap();
        assert_eq!(frame.text.as_deref(), Some(text.as_str()));
        assert!(Metaso
            .read(&json!({"type": "heartbeat"}))
            .unwrap()
            .is_none());
        assert!(Metaso.read(&json!({"type": "error", "code": 429})).is_err());
    }
}
