//! Kiro (AWS CodeWhisperer / Amazon Q Developer) — binary event-stream protocol.
//!
//! Reference: `aigw2/crates/aigw-relay/src/kiro.rs` (from AIClient2API's
//! `kiro-oauth.js` / `claude-kiro.js`). There is no OpenAI endpoint: the call goes
//! to `generateAssistantResponse`, and the answer arrives as AWS Event Stream
//! binary frames, not SSE or JSON. Each frame carries an `:event-type` header and
//! a JSON payload; `assistantResponseEvent` is the answer and
//! `reasoningContentEvent` is thought.
//!
//! The binary decoder lives here, not in the host: it turns frames into SSE text
//! so every downstream rule (terminal signals, truncation, aggregation) stays the
//! same. Frames may span HTTP chunks, so the decoder buffers partial input.

use super::{Frame, PlatformAdapter};
use crate::adapters::random_hex;
use gateway_domain::CanonicalRequest;
use serde_json::{json, Value};

const TARGET: &str = "AmazonCodeWhispererStreamingService.GenerateAssistantResponse";
const UA: &str = "aws-sdk-rust/1.3.15 ua/2.1 api/codewhispererstreaming/0.1.17593 os/linux lang/rust/1.92.0 md/appVersion-2.10.0 app/AmazonQ-For-CLI";
const X_AMZ_UA: &str = "aws-sdk-rust/1.3.15 ua/2.1 api/codewhispererstreaming/0.1.17593 os/linux lang/rust/1.92.0 m/F app/AmazonQ-For-CLI";

/// Decode AWS Event Stream frames from a byte buffer.
///
/// Frame layout: 4B totalLen | 4B headersLen | 4B preludeCRC | headers |
/// payload | 4B messageCRC. A malformed length resynchronizes one byte at a
/// time; a partial frame is left in the buffer for the next chunk.
fn decode_frames(buffer: &mut Vec<u8>) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    loop {
        if buffer.len() < 12 {
            break;
        }
        let total = u32::from_be_bytes([buffer[0], buffer[1], buffer[2], buffer[3]]) as usize;
        let headers_len = u32::from_be_bytes([buffer[4], buffer[5], buffer[6], buffer[7]]) as usize;
        if !(16..=16 * 1024 * 1024).contains(&total) || headers_len > total - 16 {
            buffer.drain(..1);
            continue;
        }
        if buffer.len() < total {
            break;
        }
        let frame: Vec<u8> = buffer.drain(..total).collect();
        let event = event_type(&frame[12..12 + headers_len]);
        if let Ok(value) = serde_json::from_slice::<Value>(&frame[12 + headers_len..total - 4]) {
            out.push((event, value));
        }
    }
    out
}

/// Read the `:event-type` header from an AWS Event Stream header block.
fn event_type(headers: &[u8]) -> String {
    let mut position = 0usize;
    while position < headers.len() {
        let name_len = headers[position] as usize;
        position += 1;
        if position + name_len > headers.len() {
            break;
        }
        let name = String::from_utf8_lossy(&headers[position..position + name_len]).to_string();
        position += name_len;
        if position >= headers.len() {
            break;
        }
        let value_type = headers[position];
        position += 1;
        let value = match value_type {
            0..=2 => {
                if position >= headers.len() {
                    break;
                }
                position += 1;
                continue;
            }
            3 => {
                if position + 2 > headers.len() {
                    break;
                }
                position += 2;
                continue;
            }
            4 => {
                if position + 4 > headers.len() {
                    break;
                }
                position += 4;
                continue;
            }
            5 | 8 => {
                if position + 8 > headers.len() {
                    break;
                }
                position += 8;
                continue;
            }
            9 => {
                if position + 16 > headers.len() {
                    break;
                }
                position += 16;
                continue;
            }
            6 | 7 => {
                if position + 2 > headers.len() {
                    break;
                }
                let length =
                    u16::from_be_bytes([headers[position], headers[position + 1]]) as usize;
                position += 2;
                if position + length > headers.len() {
                    break;
                }
                let text =
                    String::from_utf8_lossy(&headers[position..position + length]).to_string();
                position += length;
                text
            }
            _ => break,
        };
        if name == ":event-type" {
            return value;
        }
    }
    String::new()
}

fn credential_field(raw: &str, keys: &[&str]) -> Option<String> {
    let object: Value = serde_json::from_str(raw).ok()?;
    keys.iter().find_map(|key| {
        object
            .get(*key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    })
}

fn normalize_model(model: &str) -> String {
    let trimmed = model.trim();
    if let Some(rest) = trimmed.strip_prefix("claude-") {
        for family in ["haiku", "sonnet", "opus"] {
            if let Some(version) = rest.strip_prefix(&format!("{family}-")) {
                let dotted = version.replace('-', ".");
                if !dotted.is_empty()
                    && dotted
                        .chars()
                        .all(|character| character.is_ascii_digit() || character == '.')
                {
                    return format!("claude-{family}-{dotted}");
                }
            }
        }
    }
    trimmed.to_owned()
}

fn placeholder_tool() -> Value {
    json!({
        "toolSpecification": {
            "name": "no_tool_available",
            "description": "Internal no-op placeholder. Never call any tool in this turn; answer directly in natural language.",
            "inputSchema": {"json": {"type": "object", "properties": {}}},
        }
    })
}

#[derive(Default)]
pub struct Kiro;

impl PlatformAdapter for Kiro {
    fn id(&self) -> &'static str {
        "kiro"
    }

    fn eof_completes_stream(&self) -> bool {
        true
    }

    fn extra_content_types(&self) -> &'static [&'static str] {
        &["application/vnd.amazon.eventstream"]
    }

    fn transform_chunk(&self, chunk: &[u8], buffer: &mut Vec<u8>) -> Result<Vec<u8>, String> {
        buffer.extend_from_slice(chunk);
        let frames = decode_frames(buffer);
        let mut out = Vec::new();
        for (event, payload) in frames {
            let wrapped = json!({"__event": event, "payload": payload});
            out.extend_from_slice(b"data: ");
            out.extend_from_slice(wrapped.to_string().as_bytes());
            out.extend_from_slice(b"\n\n");
        }
        Ok(out)
    }

    fn transform_finish(&self, buffer: &mut Vec<u8>) -> Result<Vec<u8>, String> {
        if buffer.is_empty() {
            Ok(Vec::new())
        } else {
            // Underlying transport framing must be byte-aligned; leftover bytes
            // mean the body stopped inside a frame.
            Err("STREAM_TRUNCATED".to_owned())
        }
    }

    fn headers(&self, _request: &CanonicalRequest, secret: Option<&str>) -> Vec<(String, String)> {
        let Some(raw) = secret else {
            return Vec::new();
        };
        let Some(token) = credential_field(raw, &["accessToken", "access_token", "token"]) else {
            return Vec::new();
        };
        vec![
            ("authorization".to_owned(), format!("Bearer {token}")),
            ("content-type".to_owned(), "application/json".to_owned()),
            ("accept".to_owned(), "application/json".to_owned()),
            ("x-amz-target".to_owned(), TARGET.to_owned()),
            ("amz-sdk-invocation-id".to_owned(), random_hex(32)),
            ("amz-sdk-request".to_owned(), "attempt=1; max=3".to_owned()),
            ("x-amz-user-agent".to_owned(), X_AMZ_UA.to_owned()),
            ("user-agent".to_owned(), UA.to_owned()),
        ]
    }

    fn build(
        &self,
        request: &CanonicalRequest,
        secret: Option<&str>,
        _prepared: Option<&Value>,
    ) -> Result<Value, String> {
        let model = normalize_model(&request.model);
        let mut system = String::new();
        let mut turns: Vec<(String, String)> = Vec::new();
        for message in &request.messages {
            let text = match &message.content {
                gateway_domain::MessageContent::Text(text) => text.clone(),
                _ => String::new(),
            };
            match message.role.as_str() {
                "system" | "developer" => {
                    if !system.is_empty() {
                        system.push_str("\n\n");
                    }
                    system.push_str(&text);
                }
                "assistant" => turns.push(("assistant".to_owned(), text)),
                _ => turns.push(("user".to_owned(), text)),
            }
        }
        let mut current = String::new();
        let mut index = turns.len();
        while index > 0 {
            index -= 1;
            if turns[index].0 == "user" {
                current = turns.remove(index).1;
                break;
            }
        }
        let mut history = Vec::new();
        for (role, text) in turns {
            if role == "assistant" {
                history.push(json!({"assistantResponseMessage": {"content": text}}));
            } else {
                history.push(json!({"userInputMessage": {
                    "content": text, "modelId": model, "origin": "AI_EDITOR"
                }}));
            }
        }
        if current.trim().is_empty() {
            current = "Continue".to_owned();
        }
        if !system.is_empty() {
            current = format!("{system}\n\n{current}");
        }
        let mut state = json!({
            "agentTaskType": "vibe",
            "chatTriggerType": "MANUAL",
            "conversationId": random_hex(32),
            "currentMessage": {"userInputMessage": {
                "content": current,
                "modelId": model,
                "origin": "AI_EDITOR",
                // CodeWhisperer rejects an empty tools list; the placeholder
                // forbids calling anything and is never executed by the gateway.
                "userInputMessageContext": {"tools": [placeholder_tool()]},
            }},
        });
        if !history.is_empty() {
            state["history"] = Value::Array(history);
        }
        let mut body = json!({"conversationState": state});
        if let Some(arn) =
            secret.and_then(|raw| credential_field(raw, &["profileArn", "profile_arn"]))
        {
            body["profileArn"] = json!(arn);
        }
        Ok(body)
    }

    fn read(&self, frame: &Value) -> Result<Option<Frame>, String> {
        let event = frame.get("__event").and_then(Value::as_str).unwrap_or("");
        let payload = frame.get("payload").unwrap_or(frame);
        let mut text = String::new();
        let mut thought = String::new();
        match event {
            "assistantResponseEvent" => {
                if let Some(content) = payload.get("content").and_then(Value::as_str) {
                    text.push_str(content);
                }
            }
            "reasoningContentEvent" => {
                if let Some(content) = payload.get("text").and_then(Value::as_str) {
                    thought.push_str(content);
                }
            }
            _ => {
                // A usage event is metadata, not an answer. Unknown events with
                // recognizable fields follow the platform's own convention.
                if payload.get("contextUsagePercentage").is_some() {
                    return Ok(None);
                }
                if let Some(content) = payload.get("content").and_then(Value::as_str) {
                    text.push_str(content);
                } else if let Some(content) = payload.get("text").and_then(Value::as_str) {
                    thought.push_str(content);
                }
            }
        }
        let _ = thought; // reasoning is intentionally not surfaced as answer text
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
    use gateway_domain::{ChatMessage, MessageContent};

    fn encode_frame(event: &str, payload: &Value) -> Vec<u8> {
        let mut headers = Vec::new();
        for (name, value) in [
            (":message-type", "event"),
            (":event-type", event),
            (":content-type", "application/json"),
        ] {
            headers.push(name.len() as u8);
            headers.extend_from_slice(name.as_bytes());
            headers.push(7);
            headers.extend_from_slice(&(value.len() as u16).to_be_bytes());
            headers.extend_from_slice(value.as_bytes());
        }
        let body = payload.to_string().into_bytes();
        let total = 12 + headers.len() + body.len() + 4;
        let mut frame = Vec::with_capacity(total);
        frame.extend_from_slice(&(total as u32).to_be_bytes());
        frame.extend_from_slice(&(headers.len() as u32).to_be_bytes());
        frame.extend_from_slice(&[0u8; 4]);
        frame.extend_from_slice(&headers);
        frame.extend_from_slice(&body);
        frame.extend_from_slice(&[0u8; 4]);
        frame
    }

    #[test]
    fn binary_frames_become_sse_across_chunk_boundaries() {
        let adapter = Kiro;
        let all = [
            encode_frame("assistantResponseEvent", &json!({"content": "你"})),
            encode_frame("reasoningContentEvent", &json!({"text": "思"})),
            encode_frame("assistantResponseEvent", &json!({"content": "好"})),
        ]
        .concat();
        let mut sse = Vec::new();
        let mut buffer = Vec::new();
        for byte in &all {
            sse.extend_from_slice(&adapter.transform_chunk(&[*byte], &mut buffer).unwrap());
        }
        assert!(adapter.transform_finish(&mut buffer).is_ok());
        assert!(buffer.is_empty());
        let text = String::from_utf8(sse).unwrap();
        assert!(text.contains("assistantResponseEvent"), "{text}");
        assert!(text.contains("reasoningContentEvent"), "{text}");
        let answer = adapter
            .read(&json!({"__event": "assistantResponseEvent", "payload": {"content": "你"}}))
            .unwrap()
            .unwrap();
        assert_eq!(answer.text.as_deref(), Some("你"));
    }

    #[test]
    fn build_normalizes_model_and_embeds_profile() {
        let adapter = Kiro;
        let request = CanonicalRequest {
            model: "claude-sonnet-4-5".into(),
            messages: vec![
                ChatMessage {
                    role: "system".into(),
                    content: MessageContent::Text("be brief".into()),
                    ..Default::default()
                },
                ChatMessage {
                    role: "user".into(),
                    content: MessageContent::Text("hi".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        // Runtime-generated values: no usable credential literal in the tree.
        let token = random_hex(16);
        let arn = format!("arn:profile/{}", random_hex(4));
        let secret = json!({"accessToken": token, "profileArn": arn}).to_string();
        let body = adapter.build(&request, Some(&secret), None).unwrap();
        assert_eq!(body["profileArn"], json!(arn));
        let message = &body["conversationState"]["currentMessage"]["userInputMessage"];
        assert_eq!(message["modelId"], "claude-sonnet-4.5");
        assert_eq!(message["content"], "be brief\n\nhi");
        assert_eq!(
            message["userInputMessageContext"]["tools"][0]["toolSpecification"]["name"],
            "no_tool_available"
        );
    }

    #[test]
    fn headers_carry_bearer_and_official_client_identity() {
        let adapter = Kiro;
        let token = random_hex(16);
        let secret = json!({"accessToken": token}).to_string();
        let headers = adapter.headers(&CanonicalRequest::default(), Some(&secret));
        let authorization = headers
            .iter()
            .find(|(name, _)| name == "authorization")
            .map(|(_, value)| value.as_str());
        let expected = format!("Bearer {}", token);
        assert_eq!(authorization, Some(expected.as_str()));
        assert!(headers
            .iter()
            .any(|(name, value)| name == "x-amz-target" && value == TARGET));
        assert!(headers
            .iter()
            .any(|(name, _)| name == "amz-sdk-invocation-id"));
    }
}
