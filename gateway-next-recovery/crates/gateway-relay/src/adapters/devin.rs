//! Devin (Cognition) — a session-based agent, not a chat endpoint.
//!
//! Reference: `aigw2/crates/aigw-relay/src/devin.rs`.
//!
//! Devin has no `/v1/chat/completions`. One call creates a cloud agent session,
//! then the result is polled until `status_enum` reaches a terminal state, and
//! the last `devin_message` becomes the answer. The host owns the polling loop
//! (see `run_task` in the relay) so timeouts, cancellation and network policy
//! are identical for every task platform.
//!
//! Cost note, kept here because the operator must see it: **every request
//! creates a new session and consumes quota**. The manifest declares only one
//! model name (`devin`), and routing requires an explicit `devin@<source>` so a
//! bare chat call never starts a session by accident.

use super::PlatformAdapter;
use gateway_domain::{CanonicalRequest, MessageContent};
use serde_json::{json, Value};

const UA: &str = "aigw-panel/1.0";

/// Read one field from a JSON credential, if the credential is JSON at all.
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

pub struct Devin;

/// Flatten a canonical chat into the single prompt Devin accepts.
fn flatten_prompt(request: &CanonicalRequest) -> String {
    let mut system = String::new();
    let mut turns: Vec<(&str, &str)> = Vec::new();
    for message in &request.messages {
        let MessageContent::Text(text) = &message.content else {
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        if message.role == "system" || message.role == "developer" {
            if !system.is_empty() {
                system.push_str("\n\n");
            }
            system.push_str(text);
        } else {
            turns.push((&message.role, text));
        }
    }
    let single = turns.len() <= 1;
    let mut output = String::new();
    if !system.is_empty() {
        output.push_str(&system);
        output.push_str("\n\n");
    }
    for (role, text) in turns {
        if !single {
            output.push_str(if role == "assistant" {
                "Assistant: "
            } else {
                "User: "
            });
        }
        output.push_str(text);
        output.push('\n');
    }
    output.trim().to_owned()
}

impl PlatformAdapter for Devin {
    fn id(&self) -> &'static str {
        "devin"
    }

    fn is_task(&self) -> bool {
        true
    }

    fn task_start_path(&self) -> &'static str {
        "sessions"
    }

    fn task_poll_path(&self) -> &'static str {
        "sessions/{id}"
    }

    fn headers(&self, _request: &CanonicalRequest, secret: Option<&str>) -> Vec<(String, String)> {
        // The token is placed by the relay's bearer profile, so it is not
        // repeated. The client identity and JSON accept header are still needed,
        // and an organisation key carries its org id in a header.
        let mut headers = vec![
            ("content-type".to_owned(), "application/json".to_owned()),
            ("accept".to_owned(), "application/json".to_owned()),
            ("user-agent".to_owned(), UA.to_owned()),
        ];
        if let Some(raw) = secret.filter(|value| !value.is_empty()) {
            if let Some(org) = credential_field(raw, &["org_id", "orgId"]) {
                headers.push(("x-org-id".to_owned(), org));
            }
        }
        headers
    }

    fn build(
        &self,
        request: &CanonicalRequest,
        _secret: Option<&str>,
        _prepared: Option<&Value>,
    ) -> Result<Value, String> {
        let prompt = flatten_prompt(request);
        if prompt.is_empty() {
            return Err("EMPTY_PROMPT".into());
        }
        Ok(json!({"prompt": prompt}))
    }

    fn read(&self, _frame: &Value) -> Result<Option<crate::adapters::Frame>, String> {
        // Devin is polled as a task, never decoded as a chat stream. If this is
        // reached, the source was wired to the wrong transport; fail loudly
        // instead of turning an agent session into an empty answer.
        Err("TASK_ADAPTER_NOT_A_STREAM".into())
    }

    fn task_reply(&self, reply: &Value) -> Option<String> {
        let messages = reply.get("messages")?.as_array()?;
        for message in messages.iter().rev() {
            if message.get("type").and_then(Value::as_str) == Some("devin_message") {
                if let Some(text) = message.get("message").and_then(Value::as_str) {
                    if !text.trim().is_empty() {
                        return Some(text.to_owned());
                    }
                }
            }
        }
        // Fallback: the last non-user message, if the platform changed its type.
        for message in messages.iter().rev() {
            let role = message.get("role").and_then(Value::as_str).unwrap_or("");
            if role == "user" {
                continue;
            }
            for key in ["message", "content", "text"] {
                if let Some(text) = message.get(key).and_then(Value::as_str) {
                    if !text.trim().is_empty() {
                        return Some(text.to_owned());
                    }
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gateway_domain::{ChatMessage, MessageContent};

    fn request() -> CanonicalRequest {
        CanonicalRequest {
            model: "devin".into(),
            messages: vec![
                ChatMessage {
                    role: "system".into(),
                    content: MessageContent::Text("be careful".into()),
                    ..Default::default()
                },
                ChatMessage {
                    role: "user".into(),
                    content: MessageContent::Text("fix the bug".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn it_is_a_task_with_a_single_guarded_model() {
        assert!(Devin.is_task());
        assert_eq!(Devin.task_start_path(), "sessions");
        assert_eq!(Devin.task_poll_path(), "sessions/{id}");
        assert_eq!(Devin.task_poll_secs(), 3);
        assert_eq!(Devin.task_timeout_secs(), 300);
    }

    #[test]
    fn the_prompt_is_flattened_in_order() {
        let body = Devin.build(&request(), None, None).unwrap();
        assert_eq!(body["prompt"], "be careful\n\nfix the bug");
        assert!(body.get("messages").is_none());
    }

    #[test]
    fn the_reply_is_the_last_devin_message() {
        let session = json!({
            "status_enum": "finished",
            "messages": [
                {"type": "devin_message", "message": "first"},
                {"type": "user_message", "message": "ignored"},
                {"type": "devin_message", "message": "final answer"}
            ]
        });
        assert_eq!(Devin.task_reply(&session).as_deref(), Some("final answer"));
        assert!(Devin.task_finished(&session));
        assert!(!Devin.task_finished(&json!({"status_enum": "working"})));
        assert!(Devin.task_reply(&json!({"messages": []})).is_none());
    }
}
