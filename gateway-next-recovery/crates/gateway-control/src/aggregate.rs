//! Collect a streaming upstream answer into a single blocking response.
//!
//! Two entry points need this: the OpenAI chat endpoint (when the client asked
//! for one JSON body but the source only speaks SSE) and the Anthropic endpoint
//! (same situation, translated). Both must apply *identical* acceptance rules,
//! so the accumulation and — more importantly — the decision "was this stream
//! actually finished?" live here instead of being written twice.
//!
//! The rule that matters: receiving frames and then hitting a clean end-of-body
//! is **not** completion. An upstream that dies mid-answer (a dropped tunnel, a
//! proxy that closes early) still delivers whole frames before the socket ends.
//! Only an explicit terminal signal — a non-empty `finish_reason`, or a `[DONE]`
//! sentinel — proves the answer is complete. Without one the caller gets an
//! error, never a truncated answer dressed up as success.

use gateway_domain::Usage;
use gateway_relay::{
    inspect_chat_json, usage_from_openai, MAX_TOOL_ARGUMENT_BYTES, MAX_TOOL_CALLS,
};
use serde_json::{json, Value};

/// Ceiling for one aggregated answer. Individual SSE frames are already bounded
/// by the decoder; this bounds their *sum*, so a stream of many small deltas
/// cannot grow memory without limit or bypass the non-streaming body limit.
pub const MAX_AGGREGATE_BYTES: usize = 8 * 1024 * 1024;

/// Why an aggregate could not be produced. The string is the public error code;
/// callers turn it into their own error type (both use HTTP 502).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AggregateError(pub &'static str);

pub const INVALID_SSE: AggregateError = AggregateError("INVALID_SSE");
pub const STREAM_TRUNCATED: AggregateError = AggregateError("STREAM_TRUNCATED");
pub const AGGREGATE_TOO_LARGE: AggregateError = AggregateError("AGGREGATE_TOO_LARGE");
pub const INVALID_TOOL_CALL: AggregateError = AggregateError("INVALID_TOOL_CALL");

/// A finished streaming answer, in the shape the blocking paths need.
#[derive(Debug, Clone)]
pub struct Aggregated {
    pub id: String,
    pub model: String,
    pub created: u64,
    pub text: String,
    /// Complete calls only: id, name and parseable arguments are guaranteed.
    pub tool_calls: Vec<Value>,
    pub finish_reason: String,
    pub usage: Usage,
}

#[derive(Debug, Default)]
pub struct StreamAggregator {
    text: String,
    tool_calls: Vec<Value>,
    /// Bytes of accumulated text plus all tool-call argument fragments.
    bytes: usize,
    finish_reason: Option<String>,
    usage: Usage,
    model: String,
    id: String,
    created: u64,
    saw_frame: bool,
    saw_done: bool,
}

impl StreamAggregator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Fold one already-decoded SSE data frame into the answer.
    ///
    /// The `[DONE]` sentinel is itself a completion signal, so it is accepted
    /// here as well as a non-empty `finish_reason`.
    /// Record the `[DONE]` sentinel, which is a terminal signal on its own.
    pub fn mark_done(&mut self) {
        self.saw_done = true;
    }

    pub fn push(&mut self, frame: &str) -> Result<(), AggregateError> {
        if frame == "[DONE]" {
            self.saw_done = true;
            return Ok(());
        }
        let value: Value = serde_json::from_str(frame).map_err(|_| INVALID_SSE)?;
        self.push_value(&value)
    }

    /// Fold one frame a platform adapter has already interpreted.
    ///
    /// A platform with its own protocol reports what a frame means instead of
    /// exposing an OpenAI-shaped delta, so the frame-shape rules here do not apply
    /// — applying them would reject every frame of a working adapter source.
    ///
    /// `cumulative` decides whether `text` replaces the answer so far or extends
    /// it. Treating a snapshot as a delta duplicates text; treating a delta as a
    /// snapshot loses it.
    ///
    /// Returns the same errors the OpenAI-shaped path returns. It used to drop
    /// them: `charge(...).ok()` discarded the 8 MiB cap and tool calls were
    /// appended with no counting at all, so an adapter source could build an
    /// aggregate larger than any limit the passthrough path enforces. The two
    /// routes are meant to be one contract, and a cap only one of them honours is
    /// not a cap.
    pub fn push_frame(
        &mut self,
        frame: gateway_relay::adapters::Frame,
    ) -> Result<(), AggregateError> {
        self.saw_frame = true;
        if let Some(text) = frame.text {
            self.charge(text.len())?;
            if frame.cumulative {
                self.text = text;
            } else {
                self.text.push_str(&text);
            }
        }
        self.absorb_adapter_calls(frame.tool_calls)?;
        if frame.finish_reason.is_some() {
            self.finish_reason = frame.finish_reason;
        }
        if let Some(usage) = frame.usage {
            // Merge per field rather than replacing the whole struct. A platform
            // that reports prompt and completion counts in separate events (Anthropic
            // sends `input_tokens` on `message_start` and `output_tokens` on
            // `message_delta`) would otherwise have the later event erase the
            // earlier count: the caller saw `prompt_tokens: null` for every reply,
            // which is indistinguishable from "the platform reports no usage".
            self.usage.input_tokens = usage.input_tokens.or(self.usage.input_tokens);
            self.usage.output_tokens = usage.output_tokens.or(self.usage.output_tokens);
            self.usage.total_tokens = match (self.usage.input_tokens, self.usage.output_tokens) {
                (Some(input), Some(output)) => Some(input + output),
                _ => usage.total_tokens.or(self.usage.total_tokens),
            };
        }
        Ok(())
    }

    /// Count adapter-reported tool calls against the same limits as the
    /// OpenAI-shaped path.
    ///
    /// The shapes differ — a call arrives whole instead of as indexed
    /// name/arguments deltas — but the limits must not: the call count and the
    /// size of each call's serialized arguments are what bound the response. A
    /// frame that exceeds either is rejected here exactly as `push_value` would
    /// reject it.
    fn absorb_adapter_calls(&mut self, calls: Vec<Value>) -> Result<(), AggregateError> {
        for call in calls {
            // An adapter that streams tool-call fragments (Anthropic
            // `input_json_delta`) reports indexed deltas — the same shape the
            // OpenAI path uses — and they must be merged by index into one
            // call. A whole call reported once (no `index`) keeps the append
            // path it always had.
            if call.get("index").is_some() {
                self.absorb_calls(&[call])?;
                continue;
            }
            if self.tool_calls.len() >= MAX_TOOL_CALLS {
                return Err(INVALID_TOOL_CALL);
            }
            let size = serde_json::to_string(&call).map_or(0, |text| text.len());
            self.charge(size)?;
            self.tool_calls.push(call);
        }
        Ok(())
    }

    /// Fold one parsed frame. Frame-shape rules are the relay's: anything the
    /// streaming path would reject is rejected here too, so an aggregate can
    /// never accept a frame the passthrough path refuses.
    pub fn push_value(&mut self, value: &Value) -> Result<(), AggregateError> {
        inspect_chat_json(value).map_err(|_| INVALID_SSE)?;
        self.saw_frame = true;
        if self.model.is_empty() {
            if let Some(model) = value.get("model").and_then(Value::as_str) {
                self.model = model.to_owned();
            }
        }
        if self.id.is_empty() {
            if let Some(id) = value.get("id").and_then(Value::as_str) {
                self.id = id.to_owned();
            }
        }
        if let Some(created) = value.get("created").and_then(Value::as_u64) {
            self.created = created;
        }
        let frame_usage = usage_from_openai(value);
        if frame_usage.input_tokens.is_some() || frame_usage.output_tokens.is_some() {
            self.usage = frame_usage;
        }
        let Some(choices) = value.get("choices").and_then(Value::as_array) else {
            return Ok(());
        };
        for choice in choices {
            if let Some(delta) = choice.get("delta") {
                if let Some(part) = delta.get("content").and_then(Value::as_str) {
                    self.charge(part.len())?;
                    self.text.push_str(part);
                }
                if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
                    self.absorb_calls(calls)?;
                }
            }
            // An empty string means "not finished yet": several relays send it
            // on every frame. Only a non-empty reason is a terminal signal.
            if let Some(reason) = choice
                .get("finish_reason")
                .and_then(Value::as_str)
                .filter(|reason| !reason.is_empty())
            {
                self.finish_reason = Some(reason.to_owned());
            }
        }
        Ok(())
    }

    fn charge(&mut self, bytes: usize) -> Result<(), AggregateError> {
        self.bytes = self.bytes.saturating_add(bytes);
        if self.bytes > MAX_AGGREGATE_BYTES {
            return Err(AGGREGATE_TOO_LARGE);
        }
        Ok(())
    }

    fn absorb_calls(&mut self, calls: &[Value]) -> Result<(), AggregateError> {
        for call in calls {
            let index = call
                .get("index")
                .and_then(Value::as_u64)
                .unwrap_or(self.tool_calls.len() as u64) as usize;
            if index >= MAX_TOOL_CALLS {
                return Err(INVALID_TOOL_CALL);
            }
            if self.tool_calls.len() <= index {
                self.tool_calls.resize(index + 1, Value::Null);
            }
            self.merge_tool_call(index, call)?;
        }
        Ok(())
    }

    fn merge_tool_call(&mut self, index: usize, delta: &Value) -> Result<(), AggregateError> {
        let slot = &mut self.tool_calls[index];
        if slot.is_null() {
            *slot = json!({"type": "function", "function": {"name": "", "arguments": ""}});
        }
        if let Some(id) = delta.get("id").and_then(Value::as_str) {
            if !id.is_empty() {
                slot["id"] = json!(id);
            }
        }
        if let Some(kind) = delta.get("type").and_then(Value::as_str) {
            if !kind.is_empty() {
                slot["type"] = json!(kind);
            }
        }
        let Some(function) = delta.get("function") else {
            return Ok(());
        };
        if let Some(name) = function.get("name").and_then(Value::as_str) {
            if !name.is_empty() {
                slot["function"]["name"] = json!(name);
            }
        }
        let Some(args) = function.get("arguments").and_then(Value::as_str) else {
            return Ok(());
        };
        if args.is_empty() {
            return Ok(());
        }
        // Arguments stream in fragments: the per-fragment size is bounded by the
        // relay, but only this running total bounds the assembled call.
        let assembled = slot["function"]["arguments"].as_str().unwrap_or("").len() + args.len();
        if assembled > MAX_TOOL_ARGUMENT_BYTES {
            return Err(AGGREGATE_TOO_LARGE);
        }
        slot["function"]["arguments"] = json!(format!(
            "{}{}",
            slot["function"]["arguments"].as_str().unwrap_or(""),
            args
        ));
        self.charge(args.len())?;
        Ok(())
    }

    /// Finish the answer. Fails closed unless the upstream actually signalled
    /// completion and the assembled tool calls are structurally complete.
    pub fn finish(self) -> Result<Aggregated, AggregateError> {
        if !self.saw_frame {
            return Err(STREAM_TRUNCATED);
        }
        // The whole point of this module: frames alone do not prove the answer
        // ended. Without `finish_reason` or `[DONE]` the body simply stopped.
        if self.finish_reason.is_none() && !self.saw_done {
            return Err(STREAM_TRUNCATED);
        }
        // A hole means a later index arrived without its earlier siblings, so
        // the call list cannot be reassembled faithfully.
        if self.tool_calls.iter().any(Value::is_null) {
            return Err(INVALID_TOOL_CALL);
        }
        let calls = self
            .tool_calls
            .into_iter()
            .map(complete_tool_call)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Aggregated {
            id: self.id,
            model: self.model,
            created: self.created,
            text: self.text,
            tool_calls: calls,
            // `[DONE]` without a reason is a relay that omits it; `stop` is the
            // only claim consistent with "the upstream said it was done".
            finish_reason: self.finish_reason.unwrap_or_else(|| "stop".into()),
            usage: self.usage,
        })
    }
}

/// Validate one assembled call. Frame-level rules deliberately allow a
/// continuation fragment with no id or name; the assembled result must not.
fn complete_tool_call(call: Value) -> Result<Value, AggregateError> {
    let id = call
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or(INVALID_TOOL_CALL)?;
    let name = call
        .pointer("/function/name")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .ok_or(INVALID_TOOL_CALL)?;
    let arguments = call
        .pointer("/function/arguments")
        .and_then(Value::as_str)
        .unwrap_or("");
    // A tool with no parameters streams no arguments at all; OpenAI clients
    // expect a JSON object there, so normalize empty to `{}`. Anything else
    // must parse — half a JSON document is a broken call, not an empty one.
    let arguments = if arguments.is_empty() {
        "{}".to_owned()
    } else {
        match serde_json::from_str::<Value>(arguments) {
            Ok(Value::Object(_)) => arguments.to_owned(),
            _ => return Err(INVALID_TOOL_CALL),
        }
    };
    Ok(json!({
        "id": id,
        "type": "function",
        "function": {"name": name, "arguments": arguments},
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(content: &str, reason: Option<&str>) -> String {
        json!({
            "id": "chatcmpl-1",
            "object": "chat.completion.chunk",
            "created": 1,
            "model": "m",
            "choices": [{
                "index": 0,
                "delta": {"content": content},
                "finish_reason": reason,
            }],
        })
        .to_string()
    }

    #[test]
    fn usage_reported_across_two_frames_is_merged_not_replaced() {
        // Anthropic sends `input_tokens` on message_start and `output_tokens` on
        // message_delta. Replacing the whole struct on the second frame lost the
        // prompt count, and the caller saw `prompt_tokens: null` for every reply —
        // which reads as "the platform reports no usage" rather than as a bug here.
        let mut aggregator = StreamAggregator::new();
        aggregator
            .push_frame(gateway_relay::adapters::Frame {
                usage: Some(Usage {
                    input_tokens: Some(9),
                    output_tokens: Some(0),
                    total_tokens: None,
                    ..Default::default()
                }),
                ..Default::default()
            })
            .unwrap();
        aggregator
            .push_frame(gateway_relay::adapters::Frame {
                usage: Some(Usage {
                    input_tokens: None,
                    output_tokens: Some(6),
                    total_tokens: None,
                    ..Default::default()
                }),
                ..Default::default()
            })
            .unwrap();
        aggregator
            .push_frame(gateway_relay::adapters::Frame {
                text: Some("done".into()),
                finish_reason: Some("stop".into()),
                ..Default::default()
            })
            .unwrap();
        let answer = aggregator.finish().unwrap();
        assert_eq!(answer.usage.input_tokens, Some(9));
        assert_eq!(answer.usage.output_tokens, Some(6));
        // Derived from the two halves rather than left absent.
        assert_eq!(answer.usage.total_tokens, Some(15));
    }

    #[test]
    fn indexed_adapter_tool_deltas_are_joined_into_one_call() {
        // Anthropic streams a tool call as an announced head (id, name) plus
        // `input_json_delta` fragments keyed by index. They must merge into one
        // call; pushing each fragment as its own call produced three broken
        // tool calls with no id on the last two.
        let mut aggregator = StreamAggregator::new();
        aggregator
            .push_frame(gateway_relay::adapters::Frame {
                tool_calls: vec![json!({
                    "index": 0, "id": "toolu_1", "type": "function",
                    "function": {"name": "lookup", "arguments": ""}
                })],
                ..Default::default()
            })
            .unwrap();
        aggregator
            .push_frame(gateway_relay::adapters::Frame {
                tool_calls: vec![json!({"index": 0, "function": {"arguments": "{\"city\":"}})],
                ..Default::default()
            })
            .unwrap();
        aggregator
            .push_frame(gateway_relay::adapters::Frame {
                tool_calls: vec![json!({"index": 0, "function": {"arguments": "\"Paris\"}"}})],
                finish_reason: Some("tool_use".into()),
                ..Default::default()
            })
            .unwrap();
        let answer = aggregator.finish().unwrap();
        assert_eq!(answer.tool_calls.len(), 1);
        assert_eq!(answer.tool_calls[0]["id"], "toolu_1");
        assert_eq!(answer.tool_calls[0]["function"]["name"], "lookup");
        assert_eq!(
            answer.tool_calls[0]["function"]["arguments"],
            "{\"city\":\"Paris\"}"
        );
    }

    #[test]
    fn requires_an_explicit_terminal_signal() {
        // Frames then a clean end-of-body: the classic truncated answer.
        let mut aggregator = StreamAggregator::new();
        aggregator.push(&frame("partial", None)).unwrap();
        assert_eq!(aggregator.finish().unwrap_err(), STREAM_TRUNCATED);

        // A non-empty finish_reason completes it.
        let mut aggregator = StreamAggregator::new();
        aggregator.push(&frame("hello", None)).unwrap();
        aggregator.push(&frame(" world", Some("stop"))).unwrap();
        let answer = aggregator.finish().unwrap();
        assert_eq!(answer.text, "hello world");
        assert_eq!(answer.finish_reason, "stop");

        // So does the sentinel, for relays that omit the reason.
        let mut aggregator = StreamAggregator::new();
        aggregator.push(&frame("hello", None)).unwrap();
        aggregator.push("[DONE]").unwrap();
        assert_eq!(aggregator.finish().unwrap().finish_reason, "stop");
    }

    #[test]
    fn an_empty_finish_reason_is_not_completion() {
        let mut aggregator = StreamAggregator::new();
        aggregator.push(&frame("partial", Some(""))).unwrap();
        assert_eq!(aggregator.finish().unwrap_err(), STREAM_TRUNCATED);
    }

    #[test]
    fn bounds_the_sum_of_many_small_deltas() {
        let mut aggregator = StreamAggregator::new();
        let chunk = "x".repeat(64 * 1024);
        let mut error = None;
        // Each frame is small; the total is what must be refused.
        for _ in 0..(MAX_AGGREGATE_BYTES / chunk.len() + 2) {
            if let Err(failure) = aggregator.push(&frame(&chunk, None)) {
                error = Some(failure);
                break;
            }
        }
        assert_eq!(error, Some(AGGREGATE_TOO_LARGE));
    }

    #[test]
    fn bounds_assembled_tool_arguments() {
        let mut aggregator = StreamAggregator::new();
        let piece = "y".repeat(8 * 1024);
        let mut error = None;
        for _ in 0..(MAX_TOOL_ARGUMENT_BYTES / piece.len() + 2) {
            let value = json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
                "index": 0, "id": "call_1", "type": "function",
                "function": {"name": "f", "arguments": piece},
            }]}}]});
            if let Err(failure) = aggregator.push_value(&value) {
                error = Some(failure);
                break;
            }
        }
        assert_eq!(error, Some(AGGREGATE_TOO_LARGE));
    }

    #[test]
    fn assembles_fragmented_calls_and_rejects_incomplete_ones() {
        let mut aggregator = StreamAggregator::new();
        // A first frame names the call; continuation frames omit id and name
        // entirely (sending them as null is what the relay rejects).
        let first = json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0,
            "id": "call_1",
            "type": "function",
            "function": {"name": "read", "arguments": "{\"path\":"},
        }]}}]});
        let continuation = json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0,
            "function": {"arguments": "\"a.txt\"}"},
        }]}, "finish_reason": "tool_calls"}]});
        aggregator.push_value(&first).unwrap();
        aggregator.push_value(&continuation).unwrap();
        let answer = aggregator.finish().unwrap();
        assert_eq!(answer.tool_calls[0]["id"], "call_1");
        assert_eq!(answer.tool_calls[0]["function"]["name"], "read");
        assert_eq!(
            answer.tool_calls[0]["function"]["arguments"],
            "{\"path\":\"a.txt\"}"
        );

        // A call that never received an id or a name is not a tool call.
        let mut aggregator = StreamAggregator::new();
        let value = json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0, "function": {"arguments": "{}"},
        }]}, "finish_reason": "tool_calls"}]});
        aggregator.push_value(&value).unwrap();
        assert_eq!(aggregator.finish().unwrap_err(), INVALID_TOOL_CALL);

        // Half a JSON document is a broken call, not an empty one.
        let mut aggregator = StreamAggregator::new();
        let value = json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0, "id": "call_2", "type": "function",
            "function": {"name": "f", "arguments": "{\"a\":"},
        }]}, "finish_reason": "tool_calls"}]});
        aggregator.push_value(&value).unwrap();
        assert_eq!(aggregator.finish().unwrap_err(), INVALID_TOOL_CALL);
    }

    #[test]
    fn rejects_an_index_hole_in_the_assembled_calls() {
        let mut aggregator = StreamAggregator::new();
        let value = json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 1, "id": "call_2", "type": "function",
            "function": {"name": "f", "arguments": "{}"},
        }]}, "finish_reason": "tool_calls"}]});
        aggregator.push_value(&value).unwrap();
        assert_eq!(aggregator.finish().unwrap_err(), INVALID_TOOL_CALL);
    }

    #[test]
    fn normalizes_missing_arguments_to_an_empty_object() {
        let mut aggregator = StreamAggregator::new();
        let value = json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0, "id": "call_3", "type": "function", "function": {"name": "ping"},
        }]}, "finish_reason": "tool_calls"}]});
        aggregator.push_value(&value).unwrap();
        assert_eq!(
            aggregator.finish().unwrap().tool_calls[0]["function"]["arguments"],
            "{}"
        );
    }
}

#[cfg(test)]
mod adapter_frame_tests {
    use super::*;
    use gateway_relay::adapters::Frame;

    fn text_frame(text: &str) -> Frame {
        Frame {
            text: Some(text.to_owned()),
            cumulative: false,
            tool_calls: Vec::new(),
            finish_reason: None,
            usage: None,
        }
    }

    #[test]
    fn an_adapter_frame_obeys_the_same_size_cap_as_a_json_frame() {
        // The adapter path used to call `charge(...).ok()`, so an oversized
        // aggregate built from adapter frames was accepted while the same content
        // through the OpenAI-shaped path was rejected. One contract, one cap.
        let mut aggregator = StreamAggregator::new();
        let chunk = "x".repeat(1024 * 1024);
        let mut saw_limit = false;
        for _ in 0..12 {
            if aggregator.push_frame(text_frame(&chunk)).is_err() {
                saw_limit = true;
                break;
            }
        }
        assert!(saw_limit, "adapter frames must hit MAX_AGGREGATE_BYTES");
    }

    #[test]
    fn adapter_tool_calls_are_counted_against_the_call_limit() {
        // Tool calls arriving whole were appended with no counting at all, so a
        // frame could carry more calls than the OpenAI path allows.
        let mut aggregator = StreamAggregator::new();
        let call = json!({"type":"function","function":{"name":"n","arguments":"{}"}});
        let mut rejected = false;
        for _ in 0..(MAX_TOOL_CALLS + 1) {
            let frame = Frame {
                text: None,
                cumulative: false,
                tool_calls: vec![call.clone()],
                finish_reason: None,
                usage: None,
            };
            if aggregator.push_frame(frame).is_err() {
                rejected = true;
                break;
            }
        }
        assert!(rejected, "adapter tool calls must hit MAX_TOOL_CALLS");
    }

    #[test]
    fn a_normal_adapter_stream_still_aggregates() {
        let mut aggregator = StreamAggregator::new();
        aggregator.push_frame(text_frame("he")).unwrap();
        aggregator.push_frame(text_frame("llo")).unwrap();
        aggregator
            .push_frame(Frame {
                text: None,
                cumulative: false,
                tool_calls: Vec::new(),
                finish_reason: Some("stop".into()),
                usage: None,
            })
            .unwrap();
        let aggregated = aggregator.finish().unwrap();
        assert_eq!(aggregated.text, "hello");
        assert_eq!(aggregated.finish_reason, "stop");
    }
}
