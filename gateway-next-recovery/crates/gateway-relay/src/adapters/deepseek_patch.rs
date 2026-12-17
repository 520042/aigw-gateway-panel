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
pub fn apply_frame(state: &mut PatchState, data: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    // A patch frame that is not JSON is corruption, not a heartbeat: silently
    // returning an empty delta let the stream keep accumulating with content
    // missing and still reach a finished state, so the caller saw a successful
    // answer with a hole in it. Empty and comment-only payloads are the benign
    // cases and are still skipped.
    let value: Value = match serde_json::from_str(data) {
        Ok(value) => value,
        Err(_) if data.trim().is_empty() || data.trim_start().starts_with(':') => {
            return Ok(out);
        }
        Err(_) => return Err("deepseek_patch_frame_invalid".to_owned()),
    };
    let path = value.get("p").and_then(Value::as_str).unwrap_or("");
    let operation = value.get("o").and_then(Value::as_str).unwrap_or("");
    let val = value.get("v");

    if path.is_empty() {
        let Some(val) = val else { return Ok(out) };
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
            return Ok(out);
        }
        if let Some(text) = val.as_str() {
            push_delta(state, &mut out, text);
        }
        return Ok(out);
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
        return Ok(out);
    }

    if path == "response/status" {
        if val.and_then(Value::as_str) == Some("FINISHED") {
            state.finished = true;
        }
        return Ok(out);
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
        return Ok(out);
    }

    if path.ends_with("/content") && (operation == "APPEND" || operation.is_empty()) {
        if let Some(text) = val.and_then(Value::as_str) {
            push_delta(state, &mut out, text);
        }
    }
    Ok(out)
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
        ).unwrap());
        all.extend(apply_frame(
            &mut state,
            r#"{"p":"response/fragments","o":"APPEND","v":[{"type":"RESPONSE","content":"Hello"}]}"#,
        ).unwrap());
        all.extend(apply_frame(
            &mut state,
            r#"{"p":"response/fragments","o":"APPEND","v":[{"type":"RESPONSE","content":" world"}]}"#,
        ).unwrap());
        all.extend(apply_frame(
            &mut state,
            r#"{"p":"response","o":"BATCH","v":[{"p":"quasi_status","v":"FINISHED"},{"p":"accumulated_token_usage","v":9}]}"#,
        ).unwrap());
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
        )
        .unwrap();
        apply_frame(&mut state, r#"{"v":"partial"}"#).unwrap();
        let restored = PatchState::from_wire(&state.to_wire());
        assert_eq!(restored, state);
    }

    #[test]
    fn a_corrupt_frame_is_an_error_not_a_silent_gap() {
        // Content missing from an answer while the stream still reports success is
        // the failure this guards: a broken frame used to look like a heartbeat.
        let mut state = PatchState::default();
        assert!(apply_frame(&mut state, "{not json").is_err());
        // The benign cases stay benign.
        assert!(apply_frame(&mut state, "").is_ok());
        assert!(apply_frame(&mut state, ": keep-alive").is_ok());
    }
}
