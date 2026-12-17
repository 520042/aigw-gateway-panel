//! Cloud Code / Antigravity (Gemini protocol) — OAuth account, private envelope.
//!
//! Reference: `aigw2/crates/aigw-relay/src/cloudcode.rs` (which follows
//! CLIProxyAPI's `antigravity_executor_request.go` / `auth/antigravity/auth.go`).
//!
//! This is not an OpenAI endpoint. The account is bound to a GCP project that is
//! discovered through `loadCodeAssist` (and, on first use, `onboardUser`), then
//! every generation is a Gemini request wrapped in an agent envelope and sent to
//! `v1internal:streamGenerateContent?alt=sse`. Thought parts must never be handed
//! to the caller as answer text.
//!
//! The project probe is executed by the host (`run_project_probe`) so the same
//! network policy and credential handling apply as to any other upstream hop.

use super::{CredentialField, ExtractRule, PrepareMethod, PrepareRequest, ProjectProbe};
use crate::adapters::{Frame, PlatformAdapter};
use gateway_domain::{CanonicalRequest, Usage};
use rand::RngCore;
use serde_json::{json, Value};

const UA: &str = "antigravity/hub/2.9.1 darwin/arm64";
const GOOG_API_CLIENT: &str = "gl-node/22.21.1";

fn text_of(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|part| {
                (part.get("type").and_then(Value::as_str) == Some("text"))
                    .then(|| part.get("text").and_then(Value::as_str).unwrap_or(""))
                    .filter(|text| !text.is_empty())
                    .map(str::to_owned)
            })
            .collect(),
        _ => String::new(),
    }
}

fn system_text(request: &CanonicalRequest) -> String {
    let mut out = String::new();
    for message in &request.messages {
        if message.role == "system" || message.role == "developer" {
            let text = match &message.content {
                gateway_domain::MessageContent::Text(text) => text.clone(),
                _ => text_of(Some(
                    &serde_json::to_value(&message.content).unwrap_or(Value::Null),
                )),
            };
            if !text.trim().is_empty() {
                out.push_str(&text);
                out.push('\n');
            }
        }
    }
    out.trim().to_owned()
}

fn session_seed(request: &CanonicalRequest) -> String {
    request
        .messages
        .iter()
        .find(|message| message.role == "user")
        .map(|message| match &message.content {
            gateway_domain::MessageContent::Text(text) => text.clone(),
            _ => String::new(),
        })
        .unwrap_or_default()
}

fn stable_session_id(seed: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in seed.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("-{}", hash & 0x7fff_ffff_ffff_ffff)
}

/// `agent-<uuid>`, with the reference's full v4 UUID shape.
///
/// A shorter run of hex is a different identifier shape; the reference builds
/// this from a complete UUID, so the version and variant bits are kept.
fn request_id() -> String {
    let mut bytes = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "agent-{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

fn generation_config(request: &CanonicalRequest) -> Option<Value> {
    let mut config = serde_json::Map::new();
    if let Some(max) = request.max_tokens {
        if max > 0 {
            config.insert("maxOutputTokens".to_owned(), json!(max));
        }
    }
    if let Some(value) = request.temperature {
        config.insert("temperature".to_owned(), json!(value));
    }
    if !config.is_empty() {
        Some(Value::Object(config))
    } else {
        None
    }
}

fn inner(value: &Value) -> &Value {
    match value.get("response") {
        Some(response) if response.is_object() => response,
        _ => value,
    }
}

pub struct CloudCode;

impl PlatformAdapter for CloudCode {
    fn id(&self) -> &'static str {
        "cloudcode"
    }

    fn prepare(&self, _request: &CanonicalRequest) -> Option<PrepareRequest> {
        Some(PrepareRequest {
            path: "v1internal:loadCodeAssist".into(),
            query: None,
            query_credential: None,
            body: json!({}),
            id_header: String::new(),
            id_path: String::new(),
            probe: Some(ProjectProbe {
                token_field: CredentialField::Named("access_token"),
                project_field: CredentialField::Named("project_id"),
                load_path: "v1internal:loadCodeAssist",
                onboard_path: "v1internal:onboardUser",
                project_paths: &[
                    "response.cloudaicompanionProject",
                    "cloudaicompanionProject",
                    "response.projectId",
                    "projectId",
                ],
                tier_path: "allowedTiers",
                user_agent: UA,
            }),
            id_in_path: false,
            method: PrepareMethod::Post,
            extract: ExtractRule::Json,
        })
    }

    fn headers(&self, _request: &CanonicalRequest, secret: Option<&str>) -> Vec<(String, String)> {
        // The profile must use `auth_placement = "none"`: the stored credential
        // is a compound object, and the OAuth token lives in one of its fields.
        let Some(raw) = secret else {
            return Vec::new();
        };
        let Ok(token) = crate::credential_field(raw, CredentialField::Named("access_token")) else {
            return Vec::new();
        };
        vec![
            ("authorization".to_owned(), format!("Bearer {token}")),
            ("user-agent".to_owned(), UA.to_owned()),
            ("x-goog-api-client".to_owned(), GOOG_API_CLIENT.to_owned()),
            ("accept".to_owned(), "*/*".to_owned()),
        ]
    }

    fn build(
        &self,
        request: &CanonicalRequest,
        _secret: Option<&str>,
        prepared: Option<&Value>,
    ) -> Result<Value, String> {
        let project = prepared
            .and_then(|value| value.get("project"))
            .and_then(Value::as_str)
            .filter(|project| !project.is_empty())
            .ok_or_else(|| "PROJECT_UNAVAILABLE".to_owned())?;
        let mut contents: Vec<Value> = Vec::new();
        for message in &request.messages {
            if message.role == "system" || message.role == "developer" {
                continue;
            }
            let text = match &message.content {
                gateway_domain::MessageContent::Text(text) => text.clone(),
                _ => text_of(Some(
                    &serde_json::to_value(&message.content).unwrap_or(Value::Null),
                )),
            };
            if text.trim().is_empty() {
                continue;
            }
            let role = if message.role == "assistant" {
                "model"
            } else {
                "user"
            };
            match contents.last_mut() {
                Some(last) if last.get("role").and_then(Value::as_str) == Some(role) => {
                    if let Some(parts) = last.get_mut("parts").and_then(Value::as_array_mut) {
                        parts.push(json!({"text": text}));
                    }
                }
                _ => contents.push(json!({"role": role, "parts": [{"text": text}]})),
            }
        }
        let mut inner_request = serde_json::Map::new();
        let system = system_text(request);
        if !system.is_empty() {
            inner_request.insert(
                "systemInstruction".to_owned(),
                json!({"parts": [{"text": system}]}),
            );
        }
        inner_request.insert(
            "sessionId".to_owned(),
            json!(stable_session_id(&session_seed(request))),
        );
        inner_request.insert("contents".to_owned(), json!(contents));
        if let Some(config) = generation_config(request) {
            inner_request.insert("generationConfig".to_owned(), config);
        }
        Ok(json!({
            "model": request.model,
            "userAgent": "antigravity",
            "requestType": "agent",
            "project": project,
            "requestId": request_id(),
            "request": Value::Object(inner_request),
        }))
    }

    fn read(&self, frame: &Value) -> Result<Option<Frame>, String> {
        let root = inner(frame);
        if let Some(error) = root.get("error") {
            let code = error
                .get("code")
                .or_else(|| error.get("status"))
                .and_then(Value::as_str)
                .unwrap_or("");
            return Err(format!("UPSTREAM_ERROR:{code}"));
        }
        let mut text = String::new();
        let mut thought = String::new();
        if let Some(parts) = root
            .get("candidates")
            .and_then(Value::as_array)
            .and_then(|candidates| candidates.first())
            .and_then(|candidate| candidate.get("content"))
            .and_then(|content| content.get("parts"))
            .and_then(Value::as_array)
        {
            for part in parts {
                let Some(piece) = part.get("text").and_then(Value::as_str) else {
                    continue;
                };
                if part.get("thought").and_then(Value::as_bool) == Some(true) {
                    thought.push_str(piece);
                } else {
                    text.push_str(piece);
                }
            }
        }
        let finish_reason = root
            .get("candidates")
            .and_then(Value::as_array)
            .and_then(|candidates| candidates.first())
            .and_then(|candidate| candidate.get("finishReason"))
            .and_then(Value::as_str)
            .filter(|reason| !reason.is_empty())
            .map(|reason| {
                if reason == "MAX_TOKENS" {
                    "length"
                } else {
                    "stop"
                }
                .to_owned()
            });
        let usage = root.get("usageMetadata").and_then(|usage| {
            let input = usage.get("promptTokenCount").and_then(Value::as_u64);
            let output = usage.get("candidatesTokenCount").and_then(Value::as_u64);
            (input.is_some() || output.is_some()).then_some(Usage {
                input_tokens: input,
                output_tokens: output,
                total_tokens: None,
                ..Default::default()
            })
        });
        let mut result = Frame {
            text: if text.is_empty() { None } else { Some(text) },
            cumulative: false,
            finish_reason,
            usage,
            ..Frame::default()
        };
        if !thought.is_empty() {
            // Reasoning is not part of the answer; carrying it here lets the host
            // drop it without inventing a second content channel.
            result.tool_calls = Vec::new();
        }
        if result.text.is_none() && result.finish_reason.is_none() && result.usage.is_none() {
            Ok(None)
        } else {
            Ok(Some(result))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gateway_domain::{ChatMessage, MessageContent};

    fn request() -> CanonicalRequest {
        CanonicalRequest {
            model: "gemini-3-flash".into(),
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
    fn prepare_declares_a_bounded_project_probe() {
        let adapter = CloudCode;
        let prepare = adapter.prepare(&request()).unwrap();
        let probe = prepare.probe.unwrap();
        assert_eq!(probe.load_path, "v1internal:loadCodeAssist");
        assert_eq!(probe.onboard_path, "v1internal:onboardUser");
        assert_eq!(probe.token_field, CredentialField::Named("access_token"));
        assert_eq!(probe.project_field, CredentialField::Named("project_id"));
        assert!(!probe.project_paths.is_empty());
    }

    #[test]
    fn build_wraps_gemini_request_with_discovered_project() {
        let adapter = CloudCode;
        let prepared = json!({"project": "proj-9"});
        let body = adapter.build(&request(), None, Some(&prepared)).unwrap();
        assert_eq!(body["model"], "gemini-3-flash");
        assert_eq!(body["project"], "proj-9");
        assert_eq!(body["userAgent"], "antigravity");
        assert_eq!(body["requestType"], "agent");
        // Full v4 UUID after the prefix, not a truncated hex run.
        let request_id = body["requestId"].as_str().unwrap();
        assert!(request_id.starts_with("agent-"), "{request_id}");
        let uuid = request_id.trim_start_matches("agent-");
        assert_eq!(uuid.len(), 36, "{request_id}");
        assert_eq!(uuid.split('-').count(), 5, "{request_id}");
        assert!(
            uuid.split('-').nth(2).unwrap().starts_with('4'),
            "{request_id}"
        );
        assert_eq!(
            body["request"]["systemInstruction"]["parts"][0]["text"],
            "be brief"
        );
        assert_eq!(body["request"]["contents"][0]["parts"][0]["text"], "hello");
        assert!(adapter.build(&request(), None, None).is_err());
    }

    #[test]
    fn read_filters_thought_and_unwraps_response() {
        let adapter = CloudCode;
        let frame = json!({"response": {"candidates": [{"content": {"parts": [
            {"text": "thinking", "thought": true},
            {"text": "answer"}
        ]}, "finishReason": "STOP"}], "usageMetadata": {"promptTokenCount": 3, "candidatesTokenCount": 2}}});
        let frame = adapter.read(&frame).unwrap().unwrap();
        assert_eq!(frame.text.as_deref(), Some("answer"));
        assert_eq!(frame.finish_reason.as_deref(), Some("stop"));
        assert_eq!(frame.usage.unwrap().input_tokens, Some(3));
    }

    #[test]
    fn an_in_stream_error_is_not_an_empty_success() {
        let adapter = CloudCode;
        assert!(adapter
            .read(&json!({"response": {"error": {"code": 429}}}))
            .is_err());
    }
}
