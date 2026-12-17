//! MonkeyCode (长亭科技) — task creation plus a WebSocket ACP event stream.
//!
//! Reference: `aigw2/crates/aigw-relay/src/monkeycode.rs` (reverse-engineered).
//! One conversation is: `POST /api/v1/users/tasks` to create a task, then a
//! WebSocket at `/api/v1/users/tasks/stream?id=<task>&mode=new` carrying ACP
//! events from a coding agent inside the platform's VM. There is no HTTP
//! response body to read, which is why this is a distinct transport.
//!
//! Completion has four exits, and every one must produce an ending frame:
//! `task-ended` (clean), `task-error`, connection close/transport error, and
//! idle or total-time timeout. The platform pings every ten seconds, so an idle
//! timer alone never fires on a stuck task — a hard total budget is required too.
//!
//! This module holds the pure pieces (prompt shape, model lookup, event
//! accumulation). The host runs the hops in `OpenAiRelay::run_monkeycode`.

use super::{Frame, PlatformAdapter};
use base64::Engine as _;
use gateway_domain::CanonicalRequest;
use serde_json::{json, Value};

/// The platform pings every 10s, so silence means a dead stream.
pub(crate) const IDLE_TIMEOUT_SECS: u64 = 300;
/// A hard budget independent of heartbeats (a stuck task pings forever).
pub(crate) const MAX_TOTAL_SECS: u64 = 1800;
pub(crate) const UA: &str = "MonkeyCode/1.0";

pub(crate) fn total_budget_exceeded(elapsed_secs: u64) -> bool {
    elapsed_secs >= MAX_TOTAL_SECS
}

/// Fold the dialogue into a prompt plus at most one system prompt.
///
/// Client tools are deliberately not forwarded: the agent runs its own tool
/// loop inside the VM, and the task endpoint has no field for a caller's tools.
/// A caller sending tools (the common case) must therefore not be an error.
pub fn build_prompt(request: &CanonicalRequest) -> (String, Option<String>) {
    let mut system_prompt: Option<String> = None;
    let mut parts: Vec<String> = Vec::new();
    for message in &request.messages {
        let text = match &message.content {
            gateway_domain::MessageContent::Text(text) => text.trim().to_owned(),
            _ => String::new(),
        };
        if text.is_empty() {
            continue;
        }
        if message.role == "system" || message.role == "developer" {
            // Only the first non-empty system message is lifted out.
            if system_prompt.is_none() {
                system_prompt = Some(text);
            }
            continue;
        }
        let tag = if message.role == "assistant" {
            "[Assistant]"
        } else {
            "[User]"
        };
        parts.push(format!("{tag}\n{text}"));
    }
    if parts.is_empty() {
        return (String::new(), system_prompt);
    }
    (parts.join("\n\n"), system_prompt)
}

/// Resolve the task fields from the model catalogue: `(upstreamId, cliName)`.
pub fn task_target(models: &[Value], requested: &str) -> Option<(String, String)> {
    models
        .iter()
        .find(|model| {
            model
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| id.eq_ignore_ascii_case(requested))
        })
        .map(|model| {
            let upstream = model
                .get("upstreamId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let cli = model
                .get("cliName")
                .and_then(Value::as_str)
                .unwrap_or("opencode")
                .to_owned();
            (upstream, cli)
        })
}

pub(crate) fn task_body(
    prompt: &str,
    system_prompt: Option<&str>,
    model_id: &str,
    cli_name: &str,
) -> Value {
    json!({
        "content": prompt,
        "system_prompt": system_prompt.unwrap_or(""),
        "host_id": "public_host",
        "image_id": "",
        "model_id": model_id,
        "cli_name": cli_name,
    })
}

/// The `user-input` payload: the platform wants the prompt base64 encoded.
pub(crate) fn user_input_payload(prompt: &str) -> String {
    let encoded = base64::engine::general_purpose::STANDARD.encode(prompt.as_bytes());
    json!({"content": encoded, "attachments": []}).to_string()
}

// `reply_question_payload` used to live here and answered the remote agent's
// user question with `answers_json: ""` and `cancelled: false`. It was deleted
// rather than left unused: that payload tells a remote agent "proceed, no answer
// given", which is the gateway making the user's decision for them. A helper for
// it sitting in the tree invites someone to wire it back in.

/// Accumulated state of one ACP stream.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct AcpState {
    pub content: String,
    pub reasoning: String,
    pub tool_calls: Vec<Value>,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub done: bool,
    pub error: Option<String>,
}

impl AcpState {
    fn read_usage(&mut self, usage: &Value) {
        for key in [
            "inputTokens",
            "input_tokens",
            "prompt_tokens",
            "promptTokens",
        ] {
            if let Some(value) = usage.get(key).and_then(Value::as_i64) {
                // Only a non-zero report overrides: the platform sends partial
                // updates and a zero must not erase what it already reported.
                if value > 0 {
                    self.prompt_tokens = value as u64;
                }
            }
        }
        for key in [
            "outputTokens",
            "output_tokens",
            "completion_tokens",
            "completionTokens",
        ] {
            if let Some(value) = usage.get(key).and_then(Value::as_i64) {
                if value > 0 {
                    self.completion_tokens = value as u64;
                }
            }
        }
    }

    fn text_of(event: &Value) -> String {
        event
            .get("content")
            .and_then(|content| {
                content
                    .get("text")
                    .and_then(Value::as_str)
                    .or_else(|| content.as_str())
            })
            .or_else(|| event.get("text").and_then(Value::as_str))
            .unwrap_or("")
            .to_owned()
    }

    fn feed_acp(&mut self, event: &Value, out: &mut Vec<Value>) {
        let kind = event
            .get("sessionUpdate")
            .or_else(|| event.get("type"))
            .or_else(|| event.get("kind"))
            .and_then(Value::as_str)
            .unwrap_or("");
        match kind {
            "agent_message_chunk" => {
                let text = Self::text_of(event);
                if !text.is_empty() {
                    self.content.push_str(&text);
                    out.push(json!({"content": text}));
                }
            }
            "agent_thought_chunk" => {
                let text = Self::text_of(event);
                if !text.is_empty() {
                    self.reasoning.push_str(&text);
                    out.push(json!({"reasoning_content": text}));
                }
            }
            "tool_call" => {
                let call = json!({
                    "index": self.tool_calls.len(),
                    "id": event
                        .get("toolCallId")
                        .or_else(|| event.get("id"))
                        .and_then(Value::as_str)
                        .unwrap_or(""),
                    "type": "function",
                    "function": {
                        "name": event
                            .get("title")
                            .or_else(|| event.get("name"))
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                        "arguments": "{}",
                    },
                });
                self.tool_calls.push(call.clone());
                out.push(json!({"tool_calls": [call]}));
            }
            "tool_call_update" => {
                // Arguments arrive as a delta on rawInput/input.
                if let Some(arguments) =
                    event
                        .get("rawInput")
                        .or_else(|| event.get("input"))
                        .map(|value| {
                            if value.is_string() {
                                value.as_str().unwrap_or("{}").to_owned()
                            } else {
                                value.to_string()
                            }
                        })
                {
                    let index = self.tool_calls.len().saturating_sub(1);
                    out.push(json!({"tool_calls": [{
                        "index": index,
                        "function": {"arguments": arguments}
                    }]}));
                }
            }
            "usage_update" => {
                let usage = event.get("usage").unwrap_or(event);
                self.read_usage(usage);
            }
            _ => {}
        }
    }

    /// Apply one decoded WebSocket frame. Returns the deltas it produced.
    pub fn feed(&mut self, frame: &Value) -> Vec<Value> {
        let mut out = Vec::new();
        let kind = frame.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "task-ended" => self.done = true,
            "task-error" => {
                let message = frame
                    .get("message")
                    .or_else(|| frame.get("error"))
                    .and_then(Value::as_str)
                    .unwrap_or("task error");
                self.error = Some(message.to_owned());
                self.done = true;
            }
            "task-update" => {
                if let Some(event) = frame.get("data").or_else(|| frame.get("event")) {
                    self.feed_acp(event, &mut out);
                }
            }
            _ => {
                // A bare ACP event without an envelope is also accepted.
                self.feed_acp(frame, &mut out);
            }
        }
        out
    }
}

pub struct MonkeyCode;

impl PlatformAdapter for MonkeyCode {
    fn id(&self) -> &'static str {
        "monkeycode"
    }

    fn build(
        &self,
        _request: &CanonicalRequest,
        _secret: Option<&str>,
        _prepared: Option<&Value>,
    ) -> Result<Value, String> {
        // The runner creates a task and then opens a WebSocket.
        Err("USE_RUN_MONKEYCODE".to_owned())
    }

    fn read(&self, frame: &Value) -> Result<Option<Frame>, String> {
        let mut state = AcpState::default();
        let deltas = state.feed(frame);
        let mut text = String::new();
        for delta in deltas {
            if let Some(piece) = delta.get("content").and_then(Value::as_str) {
                text.push_str(piece);
            }
        }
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

    fn request() -> CanonicalRequest {
        CanonicalRequest {
            model: "monkeycode".into(),
            messages: vec![
                ChatMessage {
                    role: "system".into(),
                    content: MessageContent::Text("be careful".into()),
                    ..Default::default()
                },
                ChatMessage {
                    role: "user".into(),
                    content: MessageContent::Text("fix it".into()),
                    ..Default::default()
                },
                ChatMessage {
                    role: "assistant".into(),
                    content: MessageContent::Text("ok".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn the_prompt_labels_turns_and_lifts_one_system_prompt() {
        let (prompt, system) = build_prompt(&request());
        assert_eq!(system.as_deref(), Some("be careful"));
        assert_eq!(prompt, "[User]\nfix it\n\n[Assistant]\nok");
        assert!(build_prompt(&CanonicalRequest::default()).0.is_empty());
    }

    #[test]
    fn only_the_first_non_empty_system_message_is_lifted() {
        let mut with_two = request();
        with_two.messages.insert(
            1,
            ChatMessage {
                role: "system".into(),
                content: MessageContent::Text("second".into()),
                ..Default::default()
            },
        );
        let (prompt, system) = build_prompt(&with_two);
        assert_eq!(system.as_deref(), Some("be careful"));
        assert!(!prompt.contains("second"), "{prompt}");
    }

    #[test]
    fn the_catalogue_resolves_a_model_to_its_upstream_id_and_cli() {
        let models = vec![
            json!({"id": "claude-sonnet", "upstreamId": "uuid-1", "cliName": "claude"}),
            json!({"id": "opencode-model", "upstreamId": "uuid-2"}),
        ];
        assert_eq!(
            task_target(&models, "claude-sonnet"),
            Some(("uuid-1".to_owned(), "claude".to_owned()))
        );
        // A missing cliName falls back to opencode, matching the reference.
        assert_eq!(
            task_target(&models, "OPENCODE-MODEL"),
            Some(("uuid-2".to_owned(), "opencode".to_owned()))
        );
        assert_eq!(task_target(&models, "absent"), None);
    }

    #[test]
    fn the_user_input_payload_is_base64_encoded() {
        let prompt = "hello world";
        let payload: Value = serde_json::from_str(&user_input_payload(prompt)).unwrap();
        assert_eq!(payload["content"], "aGVsbG8gd29ybGQ=");
        assert_eq!(payload["attachments"], json!([]));
    }

    #[test]
    fn acp_events_accumulate_text_thought_tools_and_usage() {
        let mut state = AcpState::default();
        state.feed(&json!({"type": "task-update", "data": {"sessionUpdate": "agent_thought_chunk", "content": {"text": "thinking"}}}));
        state.feed(&json!({"type": "task-update", "data": {"sessionUpdate": "agent_message_chunk", "content": {"text": "answer"}}}));
        state.feed(&json!({"type": "task-update", "data": {"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "read"}}));
        state.feed(&json!({"type": "task-update", "data": {"sessionUpdate": "usage_update", "usage": {"inputTokens": 5, "outputTokens": 2}}}));
        assert_eq!(state.content, "answer");
        assert_eq!(state.reasoning, "thinking");
        assert_eq!(state.tool_calls.len(), 1);
        assert_eq!(state.prompt_tokens, 5);
        assert_eq!(state.completion_tokens, 2);
        assert!(!state.done);
    }

    #[test]
    fn a_zero_usage_report_does_not_erase_a_known_value() {
        let mut state = AcpState::default();
        state.feed(&json!({"sessionUpdate": "usage_update", "usage": {"inputTokens": 9}}));
        state.feed(&json!({"sessionUpdate": "usage_update", "usage": {"inputTokens": 0}}));
        assert_eq!(state.prompt_tokens, 9);
    }

    #[test]
    fn both_terminal_events_end_the_stream() {
        let mut ended = AcpState::default();
        ended.feed(&json!({"type": "task-ended"}));
        assert!(ended.done && ended.error.is_none());

        let mut failed = AcpState::default();
        failed.feed(&json!({"type": "task-error", "message": "boom"}));
        assert!(failed.done);
        assert_eq!(failed.error.as_deref(), Some("boom"));
    }

    #[test]
    fn the_total_budget_is_independent_of_heartbeats() {
        assert!(!total_budget_exceeded(MAX_TOTAL_SECS - 1));
        assert!(total_budget_exceeded(MAX_TOTAL_SECS));
    }
}
