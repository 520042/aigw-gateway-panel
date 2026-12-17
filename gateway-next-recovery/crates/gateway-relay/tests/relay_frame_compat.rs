//! Regression: a real agent-client relay (WorkBuddy/CodeBuddy `/v2`) streams
//! frames whose shape differs from stock OpenAI in three harmless ways that
//! used to reject an otherwise valid answer:
//!
//! * `function_call: null` on every delta,
//! * `tool_calls: []` (empty array) on text frames,
//! * `finish_reason: ""` on non-final frames.
//!
//! The frame below is copied from a captured response (identifiers shortened).

use serde_json::Value;

fn relay_frame() -> Value {
    serde_json::json!({
        "id": "gen-1",
        "model": "hy3",
        "object": "chat.completion.chunk",
        "created": 1,
        "choices": [{
            "index": 0,
            "delta": {
                "role": "assistant",
                "content": "OK",
                "reasoning_content": "",
                "function_call": null,
                "refusal": "",
                "tool_calls": [],
                "extra_fields": null
            },
            "logprobs": null,
            "finish_reason": ""
        }],
        "usage": null
    })
}

#[test]
fn real_relay_text_frame_is_accepted() {
    let result = gateway_relay::inspect_chat_json(&relay_frame());
    assert!(result.is_ok(), "text frame rejected: {result:?}");
}

#[test]
fn placeholder_function_call_is_not_a_legacy_call() {
    // The terminal frame carries an empty legacy-call object as a placeholder.
    let mut frame = relay_frame();
    frame["choices"][0]["delta"]["function_call"] =
        serde_json::json!({"name": "", "arguments": ""});
    frame["choices"][0]["finish_reason"] = serde_json::json!("stop");
    assert!(gateway_relay::inspect_chat_json(&frame).is_ok());

    // A real legacy call must still be rejected: this gateway does not carry it.
    frame["choices"][0]["delta"]["function_call"] =
        serde_json::json!({"name": "lookup", "arguments": "{}"});
    assert!(gateway_relay::inspect_chat_json(&frame).is_err());
}

#[test]
fn empty_finish_reason_means_unfinished_not_malformed() {
    let mut frame = relay_frame();
    frame["choices"][0]["finish_reason"] = serde_json::json!("");
    assert!(gateway_relay::inspect_chat_json(&frame).is_ok());
    frame["choices"][0]["finish_reason"] = Value::Null;
    assert!(gateway_relay::inspect_chat_json(&frame).is_ok());
    frame["choices"][0]["finish_reason"] = serde_json::json!("stop");
    assert!(gateway_relay::inspect_chat_json(&frame).is_ok());
    // A non-string reason is still malformed.
    frame["choices"][0]["finish_reason"] = serde_json::json!(42);
    assert!(gateway_relay::inspect_chat_json(&frame).is_err());
}
