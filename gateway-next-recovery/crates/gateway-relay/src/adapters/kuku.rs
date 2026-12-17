//! Kuku (Baidu GenFlowPro, kuku.baidu.com) — three-hop desktop-client protocol.
//!
//! Reference: `aigw2/crates/aigw-relay/src/kuku.rs`. The credential is two
//! cookies (`BDUSS` + `STOKEN`). One turn is:
//! 1. `POST /wenchain/genflow/idallochstr` **twice**: the first reply carries the
//!    chat id, the second the reply id;
//! 2. `POST /wenchain/genflowpro/sendmsg` with an outer `chat_create` envelope;
//! 3. `POST /wenchain/genflowpro/sse/getchatcontent` and read the SSE frames:
//!    `TEXT_BLOCK_DELTA` is the answer, `THINKING_BLOCK_DELTA` is thought,
//!    `MODEL_CALL_END` carries usage and the finish reason.
//!
//! Business failures arrive as HTTP 200 with `status.code`/`errno` set, so the
//! HTTP status alone is not a verdict. The host owns the hop sequence in
//! `OpenAiRelay::run_kuku`; this module holds the pure protocol pieces.

use super::{Frame, PlatformAdapter};
use crate::adapters::random_hex;
use gateway_domain::CanonicalRequest;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const APP_ID: &str = "123971023";
const CLIENT_TYP: &str = "401";
const VERSION: &str = "1.6.5.130";
const UA: &str = "genflow;1.6.5;PC;PC-Windows;10.0.26200;GenFlowPro";
const CLIENT_CHANNEL: &str = "kuku_pc_genflowpro_v1";
const PROTOCOL_VERSION: &str = "cd1755270722192e4536f605";
const QUIET_CHANNEL: &str = "00000000000000000000000000000000";

pub(crate) const PATH_ID_ALLOC: &str = "wenchain/genflow/idallochstr";
pub(crate) const PATH_SENDMSG: &str = "wenchain/genflowpro/sendmsg";
pub(crate) const PATH_SSE: &str = "wenchain/genflowpro/sse/getchatcontent";

/// Parse `BDUSS` / `STOKEN` from a Cookie transcript or a JSON object.
pub fn parse_credential(secret: &str) -> Result<(String, String), String> {
    let trimmed = secret.trim();
    if trimmed.starts_with('{') {
        if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            let get = |keys: &[&str]| -> String {
                keys.iter()
                    .find_map(|key| {
                        value
                            .get(*key)
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|text| !text.is_empty())
                            .map(str::to_owned)
                    })
                    .unwrap_or_default()
            };
            let bduss = get(&["bduss", "BDUSS"]);
            let stoken = get(&["stoken", "STOKEN"]);
            if !bduss.is_empty() && !stoken.is_empty() {
                return Ok((bduss, stoken));
            }
        }
    }
    let mut bduss = String::new();
    let mut stoken = String::new();
    for part in trimmed.split(';') {
        let part = part.trim();
        if let Some(value) = part
            .strip_prefix("BDUSS=")
            .or_else(|| part.strip_prefix("BDUSS_BFESS="))
        {
            if bduss.is_empty() {
                bduss = value.to_owned();
            }
        } else if let Some(value) = part
            .strip_prefix("STOKEN=")
            .or_else(|| part.strip_prefix("STOKEN_BFESS="))
        {
            if stoken.is_empty() {
                stoken = value.to_owned();
            }
        }
    }
    if bduss.is_empty() || stoken.is_empty() {
        return Err("COOKIE_MISSING_BDUSS_STOKEN".to_owned());
    }
    Ok((bduss, stoken))
}

/// Stable device id derived from the account credential.
fn device_id(bduss: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("kuku-device:{bduss}").as_bytes());
    let digest = hasher.finalize();
    let number = u64::from_be_bytes(digest[..8].try_into().unwrap_or([0u8; 8])) % 10_000_000_000;
    if number == 0 {
        "1".to_owned()
    } else {
        number.to_string()
    }
}

fn log_id() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    let noise = u64::from_str_radix(&random_hex(4), 16).unwrap_or(0) % 90_000 + 1_000;
    // Base64 of "seconds,noise", the shape the client sends.
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(format!("{seconds},{noise}"))
}

/// Protocol query parameters every kuku hop carries.
pub(crate) fn query() -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = [
        ("app_id", APP_ID),
        ("clienttype", CLIENT_TYP),
        ("channel", QUIET_CHANNEL),
        ("version", VERSION),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value.to_owned()))
    .collect();
    pairs.push(("logid".to_owned(), log_id()));
    pairs
}

pub(crate) fn headers(bduss: &str, stoken: &str) -> Vec<(String, String)> {
    vec![
        (
            "cookie".to_owned(),
            format!("BDUSS={bduss}; STOKEN={stoken}; gfprotpl=genflowpro"),
        ),
        ("user-agent".to_owned(), UA.to_owned()),
        ("accept".to_owned(), "*/*".to_owned()),
        ("content-type".to_owned(), "application/json".to_owned()),
    ]
}

/// Business-code check: a non-zero `status.code` or `errno` is a failure even on
/// HTTP 200.
pub(crate) fn check_envelope(value: &Value) -> Result<Option<Value>, String> {
    let (code, message) = if let Some(status) = value.get("status") {
        (
            status.get("code").and_then(Value::as_i64).unwrap_or(0),
            status.get("msg").and_then(Value::as_str).unwrap_or(""),
        )
    } else if let Some(errno) = value.get("errno") {
        (
            errno.as_i64().unwrap_or(0),
            value.get("show_msg").and_then(Value::as_str).unwrap_or(""),
        )
    } else {
        (0, "")
    };
    if code != 0 {
        return Err(format!("KUKU_{code}"));
    }
    let _ = message;
    Ok(value.get("data").cloned())
}

/// Map a business code to the error class the host understands.
pub(crate) fn error_is_auth(code: &str) -> bool {
    matches!(
        code,
        "KUKU_1000004" | "KUKU_200001" | "KUKU_-6" | "KUKU_-7" | "KUKU_-8"
    )
}

fn text_block(text: &str) -> Value {
    json!({
        "id": "textId",
        "version": "1.0",
        "type": "text",
        "text": text,
        "data": {"content": text},
    })
}

/// Fold the dialogue into one prompt plus the system instructions.
pub fn build_prompt(request: &CanonicalRequest) -> Result<(String, String), String> {
    let mut visible = Vec::new();
    let mut instructions: Vec<String> = Vec::new();
    let mut last_user = String::new();
    for message in &request.messages {
        let text = match &message.content {
            gateway_domain::MessageContent::Text(text) => text.trim().to_owned(),
            _ => String::new(),
        };
        if text.is_empty() {
            continue;
        }
        let role = message.role.as_str();
        if role == "system" || role == "developer" {
            instructions.push(text.clone());
        }
        if role == "user" {
            last_user = text.clone();
        }
        visible.push(json!({"role": role, "content": text}));
    }
    if last_user.trim().is_empty() {
        return Err("MISSING_USER_MESSAGE".to_owned());
    }
    let text = if visible.len() > 1 {
        format!(
            "Answer the latest user message using this complete conversation and its system/developer instructions. Do not assume files exist on this computer.\nCONVERSATION_JSON: {}",
            serde_json::to_string(&visible).unwrap_or_default()
        )
    } else {
        last_user
    };
    Ok((text, instructions.join("\n\n")))
}

/// A prepared turn: the two allocated ids plus the assembled prompt.
#[derive(Debug, Clone, PartialEq)]
pub struct Turn {
    pub session_id: String,
    pub reply_id: String,
    pub client_session_id: String,
    pub device_id: String,
    pub text: String,
    pub custom: String,
}

/// Thinking level from the model name.
///
/// The reference reads `reasoning_effort` from the caller's JSON. This gateway's
/// canonical request has no such field — it is not part of the OpenAI-compatible
/// surface the relay accepts — so the model name is the only signal available.
/// Callers therefore pick a tier by model name (`kuku-think`, `kuku-think-high`)
/// instead of by request field; the levels themselves match the reference.
fn think_mode(request: &CanonicalRequest) -> i64 {
    let model = request.model.to_ascii_lowercase();
    if model.contains("think-high") || model.contains("xhigh") {
        4
    } else if model.contains("think") {
        3
    } else if model.contains("reason") {
        2
    } else {
        0
    }
}

pub(crate) fn sendmsg_envelope(turn: &Turn, model: &str, think: i64) -> Value {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0);
    json!({
        "type": "message",
        "sub_type": "chat_create",
        "client_session_id": turn.client_session_id,
        "session_id": turn.session_id,
        "reply_id": turn.reply_id,
        "uk": "",
        "cid": 0,
        "channel": CLIENT_CHANNEL,
        "device_type": CLIENT_TYP.parse::<i64>().unwrap_or(401),
        "created_at": now_ms,
        "msg_type": 1,
        "sync_type": 0,
        "sync_id": "",
        "v": PROTOCOL_VERSION,
        "data": {
            "project_type": 1,
            "text": turn.text,
            "rich_input_params": [text_block(&turn.text)],
            "fsid": [],
            "quotes": [],
            "skills": [],
            "experts": [],
            "model_name": model,
            "model_display_name": model,
            "think_mode": think,
            "show_text": "",
            "device_id": turn.device_id,
            "premake_data": {},
            "custom_instructions": turn.custom,
            "memory_sign": false,
            "skill_dig_sign": false,
            "client_added": {
                "client_session_id": turn.client_session_id,
                "permission_type": 0,
                "clienttype": CLIENT_TYP.parse::<i64>().unwrap_or(401),
                "version": VERSION,
                "device_os": "windows",
            },
        },
    })
}

pub(crate) fn sse_payload(turn: &Turn, model: &str, think: i64) -> Value {
    json!({
        "project_type": 1,
        "text": turn.text,
        "rich_input_params": [text_block(&turn.text)],
        "fsid": [],
        "quotes": [],
        "skills": [],
        "experts": [],
        "model_name": model,
        "model_display_name": model,
        "think_mode": think,
        "show_text": "",
        "device_id": turn.device_id,
        "premake_data": {},
        "session_id": turn.session_id,
        "custom_instructions": turn.custom,
        "memory_sign": false,
        "skill_dig_sign": false,
        "msg_type": 1,
        "reply_id": turn.reply_id,
        "client_session_id": turn.client_session_id,
        "traceparent": "",
    })
}

/// One kuku SSE frame -> (text, thought, finish, usage).
pub fn frame_delta(value: &Value) -> (String, String, Option<String>, Option<(u64, u64)>) {
    let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
    let inner = value.get("data").cloned().unwrap_or(json!({}));
    match kind {
        "TEXT_BLOCK_DELTA" => (
            inner
                .get("delta")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            String::new(),
            None,
            None,
        ),
        "THINKING_BLOCK_DELTA" => (
            String::new(),
            inner
                .get("delta")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            None,
            None,
        ),
        "MODEL_CALL_END" => {
            let input = inner
                .get("input_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let output = inner
                .get("output_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let mut finish = inner
                .get("finished_reason")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            if finish.is_empty() {
                if let Some(reason) = inner
                    .get("finish_reasons")
                    .and_then(Value::as_array)
                    .and_then(|reasons| reasons.first())
                    .and_then(Value::as_str)
                {
                    finish = reason.to_owned();
                }
            }
            if finish.is_empty() || finish == "completed" {
                finish = "stop".to_owned();
            }
            (
                String::new(),
                String::new(),
                Some(finish),
                Some((input, output)),
            )
        }
        _ => (String::new(), String::new(), None, None),
    }
}

pub struct Kuku;

impl Kuku {
    /// Assemble a turn once the host has allocated both ids.
    pub(crate) fn turn(
        request: &CanonicalRequest,
        secret: &str,
        session_id: String,
        reply_id: String,
    ) -> Result<Turn, String> {
        let (bduss, _stoken) = parse_credential(secret)?;
        let (text, custom) = build_prompt(request)?;
        Ok(Turn {
            session_id,
            reply_id,
            client_session_id: uuid_like(),
            device_id: device_id(&bduss),
            text,
            custom,
        })
    }

    pub(crate) fn think_mode(request: &CanonicalRequest) -> i64 {
        think_mode(request)
    }
}

fn uuid_like() -> String {
    let raw = random_hex(32);
    format!(
        "{}-{}-4{}-a{}-{}",
        &raw[0..8],
        &raw[8..12],
        &raw[13..16],
        &raw[17..20],
        &raw[20..32]
    )
}

impl PlatformAdapter for Kuku {
    fn id(&self) -> &'static str {
        "kuku"
    }

    fn eof_completes_stream(&self) -> bool {
        // The turn ends with a MODEL_CALL_END frame; there is no sentinel.
        true
    }

    fn build(
        &self,
        _request: &CanonicalRequest,
        _secret: Option<&str>,
        _prepared: Option<&Value>,
    ) -> Result<Value, String> {
        // The three-hop runner assembles each hop body itself.
        Err("USE_RUN_KUKU".to_owned())
    }

    fn read(&self, frame: &Value) -> Result<Option<Frame>, String> {
        let (text, _thought, finish, usage) = frame_delta(frame);
        if text.is_empty() && finish.is_none() {
            return Ok(None);
        }
        Ok(Some(Frame {
            text: if text.is_empty() { None } else { Some(text) },
            cumulative: false,
            finish_reason: finish,
            usage: usage.map(|(input, output)| gateway_domain::Usage {
                input_tokens: Some(input),
                output_tokens: Some(output),
                total_tokens: Some(input + output),
                ..Default::default()
            }),
            ..Frame::default()
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::random_hex;
    use gateway_domain::{ChatMessage, MessageContent};

    fn request() -> CanonicalRequest {
        CanonicalRequest {
            model: "kuku".into(),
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
    fn credentials_parse_from_cookie_and_json_with_both_spellings() {
        let bduss = random_hex(8);
        let stoken = random_hex(8);
        let cookie = format!("other=1; BDUSS={bduss}; STOKEN={stoken}");
        assert_eq!(
            parse_credential(&cookie).unwrap(),
            (bduss.clone(), stoken.clone())
        );
        let json = json!({"BDUSS": bduss, "STOKEN": stoken}).to_string();
        assert_eq!(
            parse_credential(&json).unwrap(),
            (bduss.clone(), stoken.clone())
        );
        assert!(parse_credential("BDUSS=only").is_err());
    }

    #[test]
    fn device_id_is_stable_and_derived_from_the_account() {
        let bduss = random_hex(8);
        assert_eq!(device_id(&bduss), device_id(&bduss));
        assert_ne!(device_id(&bduss), device_id(&random_hex(8)));
        assert!(!device_id(&bduss).is_empty());
    }

    #[test]
    fn a_single_turn_uses_the_raw_text_and_a_multi_turn_folds_history() {
        // A lone user turn is sent verbatim; the system instruction travels
        // separately as `custom_instructions`.
        let (text, instructions) = build_prompt(&CanonicalRequest {
            model: "kuku".into(),
            messages: vec![ChatMessage {
                role: "user".into(),
                content: MessageContent::Text("hello".into()),
                ..Default::default()
            }],
            ..Default::default()
        })
        .unwrap();
        assert_eq!(text, "hello");
        assert!(instructions.is_empty());

        // Adding a system turn makes the visible list longer than one, so the
        // reference folds the whole dialogue into CONVERSATION_JSON.
        let (folded, instructions) = build_prompt(&request()).unwrap();
        assert!(folded.contains("CONVERSATION_JSON"));
        assert!(folded.contains("be brief"));
        assert_eq!(instructions, "be brief");
        let mut multi = request();
        multi.messages.push(ChatMessage {
            role: "assistant".into(),
            content: MessageContent::Text("hi".into()),
            ..Default::default()
        });
        multi.messages.push(ChatMessage {
            role: "user".into(),
            content: MessageContent::Text("again".into()),
            ..Default::default()
        });
        let (folded, _) = build_prompt(&multi).unwrap();
        assert!(folded.contains("CONVERSATION_JSON"));
        assert!(folded.contains("again"));
    }

    #[test]
    fn a_business_error_envelope_is_not_success() {
        let failed = json!({"status": {"code": 1000004, "msg": "auth"}});
        assert_eq!(check_envelope(&failed), Err("KUKU_1000004".to_owned()));
        assert!(error_is_auth("KUKU_1000004"));
        assert!(!error_is_auth("KUKU_500"));
        let ok = json!({"status": {"code": 0}, "data": {"chat_id": "c1"}});
        assert_eq!(check_envelope(&ok).unwrap().unwrap()["chat_id"], "c1");
    }

    #[test]
    fn text_and_thought_and_end_frames_are_separated() {
        let text = random_hex(6);
        let (piece, thought, finish, usage) =
            frame_delta(&json!({"type": "TEXT_BLOCK_DELTA", "data": {"delta": text}}));
        assert_eq!(piece, text);
        assert!(thought.is_empty() && finish.is_none() && usage.is_none());

        let (piece, thought, _, _) =
            frame_delta(&json!({"type": "THINKING_BLOCK_DELTA", "data": {"delta": "hidden"}}));
        assert!(piece.is_empty());
        assert_eq!(thought, "hidden");

        let (_, _, finish, usage) = frame_delta(&json!({
            "type": "MODEL_CALL_END",
            "data": {"input_tokens": 3, "output_tokens": 2, "finished_reason": "completed"}
        }));
        assert_eq!(finish.as_deref(), Some("stop"));
        assert_eq!(usage, Some((3, 2)));
    }

    #[test]
    fn the_read_frame_never_exposes_thought_as_text() {
        let frame = Kuku
            .read(&json!({"type": "THINKING_BLOCK_DELTA", "data": {"delta": "hidden"}}))
            .unwrap();
        assert!(frame.is_none());
        let answered = Kuku
            .read(&json!({"type": "TEXT_BLOCK_DELTA", "data": {"delta": "ok"}}))
            .unwrap()
            .unwrap();
        assert_eq!(answered.text.as_deref(), Some("ok"));
    }
}
