//! DeepSeek web "object patch" stream decoder.
//!
//! Reference: `aigw2/crates/aigw-relay/src/deepseek.rs` (from Chat2API).
//! DeepSeek does not stream OpenAI deltas. Each SSE `data:` frame is a patch:
//! `p` is a JSON path, `o` an operation (APPEND/SET/BATCH), `v` the value.
//! Reasoning arrives as `THINK` fragments and must never be presented as the
//! answer. State is kept per request by the caller (serialized into the wire
//! buffer the host owns), never in a shared adapter singleton.

use serde_json::{json, Value};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PatchState {
    pub kind: String,
    pub content: String,
    pub reasoning: String,
    pub usage: u64,
    pub finished: bool,
    pub saw_any: bool,
}

impl PatchState {
    pub fn to_wire(&self) -> Vec<u8> {
        json!({
            "kind": self.kind,
            "content": self.content,
            "reasoning": self.reasoning,
            "usage": self.usage,
            "finished": self.finished,
            "saw_any": self.saw_any,
        })
        .to_string()
        .into_bytes()
    }

    pub fn from_wire(bytes: &[u8]) -> Self {
        if bytes.is_empty() {
            return Self::default();
        }
        let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
            return Self::default();
        };
        Self {
            kind: value
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            content: value
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            reasoning: value
                .get("reasoning")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            usage: value.get("usage").and_then(Value::as_u64).unwrap_or(0),
            finished: value
                .get("finished")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            saw_any: value
                .get("saw_any")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }
    }
}

fn fragment_kind(kind: &str) -> &'static str {
    if kind.eq_ignore_ascii_case("THINK") {
        "reasoning_content"
    } else {
        "content"
    }
}

fn push_delta(state: &mut PatchState, out: &mut Vec<(String, String)>, text: &str) {
    if text.is_empty() {
        return;
    }
    let kind = if state.kind.is_empty() {
        "content"
    } else {
        state.kind.as_str()
    };
    state.saw_any = true;
    if kind == "reasoning_content" {
        state.reasoning.push_str(text);
    } else {
        state.content.push_str(text);
    }
    out.push((kind.to_owned(), text.to_owned()));
}

/// Apply one decoded patch frame. Returns `(kind, delta)` pairs for this frame.
pub fn apply_frame(state: &mut PatchState, data: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Ok(value) = serde_json::from_str::<Value>(data) else {
        return out;
    };
    let path = value.get("p").and_then(Value::as_str).unwrap_or("");
    let operation = value.get("o").and_then(Value::as_str).unwrap_or("");
    let val = value.get("v");

    if path.is_empty() {
        let Some(val) = val else { return out };
        if let Some(response) = val.get("response") {
            if let Some(fragments) = response.get("fragments").and_then(Value::as_array) {
                for fragment in fragments {
                    let kind = fragment
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or("RESPONSE");
                    state.kind = fragment_kind(kind).to_owned();
                    let content = fragment
                        .get("content")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    push_delta(state, &mut out, content);
                }
            }
            if let Some(usage) = response
                .get("accumulated_token_usage")
                .and_then(Value::as_u64)
            {
                if usage > 0 {
                    state.usage = usage;
                }
            }
            return out;
        }
        if let Some(text) = val.as_str() {
            push_delta(state, &mut out, text);
        }
        return out;
    }

    if path == "response" && operation == "BATCH" {
        if let Some(items) = val.and_then(Value::as_array) {
            for item in items {
                let inner_path = item.get("p").and_then(Value::as_str).unwrap_or("");
                let inner_value = item.get("v");
                if inner_path == "accumulated_token_usage" {
                    if let Some(usage) = inner_value.and_then(Value::as_u64) {
                        if usage > 0 {
                            state.usage = usage;
                        }
                    }
                } else if inner_path == "quasi_status"
                    && inner_value.and_then(Value::as_str) == Some("FINISHED")
                {
                    state.finished = true;
                }
            }
        }
        return out;
    }

    if path == "response/status" {
        if val.and_then(Value::as_str) == Some("FINISHED") {
            state.finished = true;
        }
        return out;
    }

    if path == "response/fragments" && (operation == "APPEND" || operation == "SET") {
        if let Some(items) = val.and_then(Value::as_array) {
            for fragment in items {
                let kind = fragment
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("RESPONSE");
                state.kind = fragment_kind(kind).to_owned();
                let content = fragment
                    .get("content")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                push_delta(state, &mut out, content);
            }
        }
        return out;
    }

    if path.ends_with("/content") && (operation == "APPEND" || operation.is_empty()) {
        if let Some(text) = val.and_then(Value::as_str) {
            push_delta(state, &mut out, text);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_append_and_batch_assemble_one_answer() {
        let mut state = PatchState::default();
        let mut all = Vec::new();
        all.extend(apply_frame(
            &mut state,
            r#"{"v":{"response":{"fragments":[{"type":"THINK","content":"thinking"}],"accumulated_token_usage":5}}}"#,
        ));
        all.extend(apply_frame(
            &mut state,
            r#"{"p":"response/fragments","o":"APPEND","v":[{"type":"RESPONSE","content":"Hello"}]}"#,
        ));
        all.extend(apply_frame(
            &mut state,
            r#"{"p":"response/fragments","o":"APPEND","v":[{"type":"RESPONSE","content":" world"}]}"#,
        ));
        all.extend(apply_frame(
            &mut state,
            r#"{"p":"response","o":"BATCH","v":[{"p":"quasi_status","v":"FINISHED"},{"p":"accumulated_token_usage","v":9}]}"#,
        ));
        assert_eq!(state.content, "Hello world");
        assert_eq!(state.reasoning, "thinking");
        assert_eq!(state.usage, 9);
        assert!(state.finished);
        assert!(all.iter().any(|(kind, _)| kind == "reasoning_content"));
        assert!(all.iter().any(|(_, text)| text == " world"));
    }

    #[test]
    fn state_survives_a_serialize_round_trip() {
        let mut state = PatchState::default();
        apply_frame(
            &mut state,
            r#"{"p":"response","o":"BATCH","v":[{"p":"quasi_status","v":"FINISHED"}]}"#,
        );
        apply_frame(&mut state, r#"{"v":"partial"}"#);
        let restored = PatchState::from_wire(&state.to_wire());
        assert_eq!(restored, state);
    }
}
