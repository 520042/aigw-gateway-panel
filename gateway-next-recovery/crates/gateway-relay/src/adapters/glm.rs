//! ZhiPu QingYan (`chatglm.cn`) — the first non-passthrough platform adapter.
//!
//! Reference: the main project's `aigw2/crates/aigw-relay/src/glm.rs`, itself a
//! port of `glm2api`. Three things make this a different protocol rather than a
//! different endpoint:
//!
//! 1. **The request body is not a chat completion request.** It carries
//!    `assistant_id`, `conversation_id` and `prompt`, and the conversation is a
//!    flat list of `{role, content}` strings — system messages are dropped by the
//!    platform, so the adapter drops them too instead of sending something it
//!    would ignore.
//! 2. **Model variants are suffixes, not names.** `glm-4-think` means "glm-4 with
//!    thinking enabled"; the suffix has to be split off and moved into the body.
//! 3. **The stream is cumulative.** Each `parts` entry is the whole answer so far,
//!    not the newest fragment. Treating it as a delta duplicates text; treating a
//!    delta as a snapshot loses it. This is the single most common incompatibility
//!    among the platforms this gateway covers, which is why [`Frame`] states it
//!    explicitly.
//!
//! Signing and token refresh are not here: they are transport concerns the relay
//! already owns (request signing and subscription refresh), and duplicating them
//! inside an adapter would give two places to get the signature wrong.

use super::{Frame, PlatformAdapter};
use gateway_domain::CanonicalRequest;
use serde_json::{json, Value};

/// The assistant the web client talks to. A protocol constant, not a credential.
const ASSISTANT_ID: &str = "65940acff94777010aa6b796";

const UA_CHROME: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

pub struct Glm;

/// Split a model name into its modifiers and the name the platform knows.
///
/// `-think` and `-search` are modifiers on the web client, not separate models.
/// Returns `(thinking, search, base_model)`.
pub fn model_variants(model: &str) -> (bool, bool, String) {
    let mut thinking = false;
    let mut search = false;
    let mut base = model.to_owned();
    // Order matters: `-think-search` must lose both suffixes, so the check is
    // repeated until nothing matches rather than done once.
    loop {
        if let Some(stripped) = base.strip_suffix("-think") {
            thinking = true;
            base = stripped.to_owned();
        } else if let Some(stripped) = base.strip_suffix("-search") {
            search = true;
            base = stripped.to_owned();
        } else {
            break;
        }
    }
    (thinking, search, base)
}

/// The last non-empty `parts` entry, which is the answer so far.
///
/// The platform sends the whole answer on every frame, split into parts; earlier
/// parts can be empty while a later one has content, so the *last non-empty* is
/// the current answer, not the last element.
pub fn parts_content(value: &Value) -> Option<String> {
    let parts = value.get("parts")?.as_array()?;
    let mut last = String::new();
    for part in parts {
        // `content` is a **block array** of typed blocks, not a string:
        //
        //   {"content":[{"type":"text","text":"OK","tool_calls":{}}]}
        //
        // Verified live 2026-11-22 against a real guest session. The older string
        // shape is still accepted because the platform has answered both ways, and a
        // reader that knew only one of them produced an empty answer with HTTP 200 —
        // the worst kind of failure, since nothing looks wrong.
        let text = match part.get("content") {
            Some(Value::String(text)) => text.clone(),
            Some(Value::Array(blocks)) => blocks
                .iter()
                .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|block| block.get("text").and_then(Value::as_str))
                .collect::<String>(),
            // A bare string part: an older shape that carried the text directly.
            Some(_) => continue,
            None => match part.as_str() {
                Some(text) => text.to_owned(),
                None => continue,
            },
        };
        if !text.is_empty() {
            last = text;
        }
    }
    (!last.is_empty()).then_some(last)
}

/// Signature key published inside the web client. It identifies the client and
/// authorises nothing on its own; the account credential is separate.
const SIGN_SECRET: &str = "8a1317a7468aa3ad86e997d08f3f31cb";

/// The three headers the platform checks, derived from the current time.
///
/// The timestamp carries a check digit: the second-to-last digit is replaced by
/// the sum of all digits minus itself, modulo ten. That is not decoration — a
/// plain timestamp is rejected, and the reference implementation reproduces it.
fn sign_headers(now_ms: u128) -> (String, String, String) {
    let digits: Vec<u64> = now_ms
        .to_string()
        .chars()
        .filter_map(|c| c.to_digit(10).map(u64::from))
        .collect();
    let timestamp = if digits.len() < 3 {
        // Too short to carry a check digit; pass through rather than panic.
        now_ms.to_string()
    } else {
        let sum: u64 = digits.iter().sum();
        let check = (sum - digits[digits.len() - 2]) % 10;
        let text = now_ms.to_string();
        format!(
            "{}{}{}",
            &text[..text.len() - 2],
            check,
            &text[text.len() - 1..]
        )
    };
    let nonce = crate::adapters::random_hex(32);
    let signature = super::md5::hex(format!("{timestamp}-{nonce}-{SIGN_SECRET}").as_bytes());
    (signature, nonce, timestamp)
}

impl PlatformAdapter for Glm {
    fn id(&self) -> &'static str {
        "glm"
    }

    fn eof_completes_stream(&self) -> bool {
        // The wire format is GLM snapshot frames, not OpenAI chunks. Forwarding it verbatim would hand the
        // caller frames it cannot parse, so every request goes through the
        // adapter's read path and is re-emitted as OpenAI frames.
        true
    }

    fn headers(&self, _request: &CanonicalRequest, _secret: Option<&str>) -> Vec<(String, String)> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis())
            .unwrap_or(0);
        let (sign, nonce, timestamp) = sign_headers(now);
        // The signature covers only the nonce and timestamp, so the client identity
        // headers are independent of it — but the upstream still wants them, and it
        // serves a stream only when Accept says so.
        //
        // `X-Device-Id` and `X-Request-Id` are **not** optional. Verified live
        // 2026-11-22: a request carrying only `Authorization`, `Referer` and the
        // signature trio is answered `40001 bad request`, the same code a missing
        // signature produces — so their absence reads as a signing bug rather than a
        // missing header. Both are fresh identifiers per request, not credentials.
        let fresh_id = || {
            let mut buffer = [0u8; 16];
            rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut buffer);
            buffer
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        };
        vec![
            ("accept".to_owned(), "text/event-stream".to_owned()),
            ("user-agent".to_owned(), UA_CHROME.to_owned()),
            ("X-Sign".to_owned(), sign),
            ("X-Nonce".to_owned(), nonce),
            ("X-Timestamp".to_owned(), timestamp),
            ("X-Device-Id".to_owned(), fresh_id()),
            ("X-Request-Id".to_owned(), fresh_id()),
            // The client build the web app reports. Constant, not per-request.
            ("X-App-Fr".to_owned(), "default".to_owned()),
            ("X-App-Platform".to_owned(), "pc".to_owned()),
            ("X-App-Version".to_owned(), "0.0.1".to_owned()),
            ("X-Lang".to_owned(), "zh".to_owned()),
        ]
    }

    fn build(
        &self,
        request: &CanonicalRequest,
        _secret: Option<&str>,
        _prepared: Option<&Value>,
    ) -> Result<Value, String> {
        let (thinking, search, model) = model_variants(&request.model);
        // Image models are a different endpoint entirely. Saying so is better than
        // sending a request the platform answers with an unrelated error.
        if model.contains("image") || model.contains("cogview") {
            return Err("IMAGE_MODEL_UNSUPPORTED".into());
        }
        // The platform keeps only user and assistant turns. Dropping system
        // messages here mirrors what it would do anyway, and keeps the request
        // honest about what is actually being sent.
        //
        // Each turn's content is a **block array**, not a string.
        //
        // Verified live 2026-11-22: `{"role":"user","content":"say OK"}` is answered
        // `400 {"status":400,"message":"invalid param"}` while
        // `{"role":"user","content":[{"type":"text","text":"say OK"}]}` is accepted and
        // streams. The two errors differ from a signature failure (`40001`), so a
        // string here reads as "the request shape is wrong" without saying which field.
        let conversation: Vec<Value> = request
            .messages
            .iter()
            .filter(|message| message.role == "user" || message.role == "assistant")
            .map(|message| {
                json!({
                    "role": message.role,
                    "content": [{
                        "type": "text",
                        // A message whose content is not plain text contributes
                        // nothing the platform can use, so it becomes an empty turn
                        // rather than a malformed one.
                        "text": match &message.content {
                            gateway_domain::MessageContent::Text(text) => text.clone(),
                            _ => String::new(),
                        },
                    }],
                })
            })
            .collect();
        let mut body = json!({
            "assistant_id": ASSISTANT_ID,
            // A new conversation per request: this adapter does not track
            // sessions, and an empty id is what the web client sends for one.
            "conversation_id": "",
            "messages": conversation,
            // The web client always sends this envelope. Verified live: the platform
            // answers 200 with or without it, but it is what the client sends, so it
            // stays rather than being guessed away.
            "meta_data": {
                "channel": "",
                "chat_mode": "",
                "draft_id": "",
            },
            // The base model with modifiers stripped. The platform ignores this field
            // (the suffix on the request's model name is what selects the variant), but
            // sending it costs nothing and matches the client's own body.
            "model": model,
            "stream": true,
            "prompt": "",
        });
        if thinking {
            body["thinking"] = json!({"type": "enabled"});
        }
        if search {
            body["search"] = json!({"enable": true});
        }
        Ok(body)
    }

    fn read(&self, frame: &Value) -> Result<Option<Frame>, String> {
        // Some frames are status or error envelopes. A frame with no `parts` at
        // all contributes nothing rather than being an error: the platform sends
        // those during setup.
        let text = parts_content(frame);
        let finish_reason = frame
            .get("status")
            .and_then(Value::as_str)
            .filter(|status| *status == "finish")
            .map(|_| "stop".to_owned());
        let usage = frame.get("usage").and_then(|usage| {
            let input = usage.get("input_tokens").and_then(Value::as_u64);
            let output = usage.get("output_tokens").and_then(Value::as_u64);
            (input.is_some() || output.is_some()).then_some(gateway_domain::Usage {
                input_tokens: input,
                output_tokens: output,
                total_tokens: None,
                ..Default::default()
            })
        });
        if text.is_none() && finish_reason.is_none() && usage.is_none() {
            return Ok(None);
        }
        Ok(Some(Frame {
            text,
            // The platform sends the whole answer on every frame.
            cumulative: true,
            // The web protocol has no tool calls; a manifest that declares
            // `tool_calling` would be lying about this adapter.
            tool_calls: Vec::new(),
            finish_reason,
            usage,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gateway_domain::{ChatMessage, MessageContent};

    fn request(model: &str, messages: Vec<(&str, &str)>) -> CanonicalRequest {
        CanonicalRequest {
            model: model.into(),
            messages: messages
                .into_iter()
                .map(|(role, content)| ChatMessage {
                    role: role.into(),
                    content: MessageContent::Text(content.into()),
                    ..Default::default()
                })
                .collect(),
            stream: false,
            ..Default::default()
        }
    }

    #[test]
    fn model_suffixes_become_body_flags() {
        assert_eq!(model_variants("glm-4"), (false, false, "glm-4".to_owned()));
        assert_eq!(
            model_variants("glm-4-think"),
            (true, false, "glm-4".to_owned())
        );
        assert_eq!(
            model_variants("glm-4-search"),
            (false, true, "glm-4".to_owned())
        );
        // Both suffixes at once, in either order.
        assert_eq!(
            model_variants("glm-4-think-search"),
            (true, true, "glm-4".to_owned())
        );
        assert_eq!(
            model_variants("glm-4-search-think"),
            (true, true, "glm-4".to_owned())
        );
    }

    #[test]
    fn the_body_is_the_platform_shape_not_a_chat_request() {
        let body = Glm
            .build(
                &request(
                    "glm-4-think",
                    vec![
                        ("system", "be terse"),
                        ("user", "hello"),
                        ("assistant", "hi"),
                    ],
                ),
                None,
                None,
            )
            .unwrap();
        // The platform's own fields.
        assert_eq!(body["assistant_id"], ASSISTANT_ID);
        assert_eq!(body["conversation_id"], "");
        assert_eq!(body["prompt"], "");
        // The modifiers moved out of the model name.
        assert_eq!(body["model"], "glm-4");
        assert_eq!(body["thinking"]["type"], "enabled");
        // A system message is dropped rather than sent to be ignored.
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0]["role"], "user");
        assert_eq!(messages[1]["role"], "assistant");
        // Each turn's content is a typed block array. A plain string is answered
        // `400 {"status":400,"message":"invalid param"}` (verified live 2026-11-22),
        // which is a different code from a signature failure — so a regression here
        // would look like a request-shape problem with no field named.
        assert_eq!(messages[0]["content"][0]["type"], "text");
        assert_eq!(messages[0]["content"][0]["text"], "hello");
        // And nothing OpenAI-specific leaked through.
        assert!(body.get("max_tokens").is_none());
        assert!(body.get("tools").is_none());
    }

    #[test]
    fn a_stream_frame_is_a_cumulative_snapshot() {
        let frame = json!({
            "parts": [{"content": "Hel"}, {"content": "Hello wor"}],
            "status": "generating"
        });
        let read = Glm.read(&frame).unwrap().unwrap();
        // The last non-empty part is the answer so far, not a delta.
        assert_eq!(read.text.as_deref(), Some("Hello wor"));
        assert!(read.cumulative, "the caller must treat this as a snapshot");
        assert!(read.finish_reason.is_none());

        // A later frame with more text replaces the earlier one.
        let later = json!({"parts": [{"content": "Hello world"}], "status": "generating"});
        assert_eq!(
            Glm.read(&later).unwrap().unwrap().text.as_deref(),
            Some("Hello world")
        );

        // An empty snapshot contributes nothing rather than erasing the answer.
        let empty = json!({"parts": [{"content": ""}], "status": "generating"});
        assert!(Glm.read(&empty).unwrap().is_none());
    }

    #[test]
    fn a_finish_status_is_terminal_and_usage_is_read() {
        let frame = json!({
            "parts": [{"content": "done"}],
            "status": "finish",
            "usage": {"input_tokens": 12, "output_tokens": 3}
        });
        let read = Glm.read(&frame).unwrap().unwrap();
        assert_eq!(read.finish_reason.as_deref(), Some("stop"));
        let usage = read.usage.unwrap();
        assert_eq!(usage.input_tokens, Some(12));
        assert_eq!(usage.output_tokens, Some(3));
    }

    #[test]
    fn an_image_model_is_refused_with_a_reason() {
        // The platform serves images on another endpoint; sending a chat request
        // there produces an error that says nothing useful.
        assert!(Glm
            .build(&request("cogview-4", vec![("user", "draw")]), None, None)
            .unwrap_err()
            .contains("IMAGE_MODEL"));
    }
}
