//! Bounded, opt-in projection of a first-party descriptor's JSON completion.

use crate::GatewayContext;
use gateway_domain::{now_ms, Source};
use gateway_plugin_api::ResponseFieldMap;
use gateway_relay::{inspect_chat_completion, inspect_error, RelayError};
use serde_json::{json, Map, Value};

pub(crate) fn for_source<'a>(
    state: &'a GatewayContext,
    source: &Source,
) -> Option<&'a ResponseFieldMap> {
    state
        .plugins
        .get(&source.plugin_id)?
        .descriptor
        .protocol_profile
        .response_fields
        .as_ref()
}

pub(crate) fn is_json(mime: &str) -> bool {
    mime.split(';')
        .next()
        .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("application/json"))
}

/// Call only after status, media type and the existing body size limit have
/// been checked. The manifest can read only the response body, not headers,
/// credentials, or request data. Unmapped vendor fields are not forwarded.
pub(crate) fn decode_completion(
    value: Value,
    fields: Option<&ResponseFieldMap>,
    request_id: &str,
    model: &str,
) -> Result<Value, RelayError> {
    let value = match fields {
        None => value,
        Some(fields) => {
            // Do not let a map turn a 200-with-error envelope into a success.
            inspect_error(&value)?;
            project(&value, fields, request_id, model).ok_or_else(|| RelayError {
                code: "upstream_invalid_response".into(),
                status: 502,
                retryable: false,
            })?
        }
    };
    inspect_chat_completion(&value)?;
    Ok(value)
}

fn project(
    value: &Value,
    fields: &ResponseFieldMap,
    request_id: &str,
    model: &str,
) -> Option<Value> {
    let choices = value.pointer(&fields.choices)?.as_array()?;
    if choices.is_empty() || choices.len() > 128 {
        return None;
    }
    let mut mapped = Vec::with_capacity(choices.len());
    for (index, choice) in choices.iter().enumerate() {
        choice.as_object()?;
        let text = choice.pointer(&fields.content)?.as_str()?;
        // A non-streaming result must carry a terminal reason. Do not turn an
        // unknown vendor enum or a missing reason into a successful `stop`.
        let finish = choice.pointer(&fields.finish_reason)?.as_str()?;
        if !matches!(finish, "stop" | "length" | "content_filter") {
            return None;
        }
        mapped.push(json!({
            "index": index,
            "message": {"role": "assistant", "content": text},
            "finish_reason": finish,
        }));
    }
    let mut usage = Map::new();
    for (key, path) in [
        ("prompt_tokens", &fields.prompt_tokens),
        ("completion_tokens", &fields.completion_tokens),
        ("total_tokens", &fields.total_tokens),
    ] {
        if let Some(counter) = path
            .as_deref()
            .and_then(|path| value.pointer(path))
            .filter(|v| !v.is_null())
        {
            usage.insert(key.into(), Value::from(counter.as_u64()?));
        }
    }
    let mut result = json!({
        "id": format!("chatcmpl-{}", request_id.trim_start_matches("req_")),
        "object": "chat.completion",
        "created": now_ms() / 1000,
        "model": model,
        "choices": mapped,
    });
    if !usage.is_empty() {
        result["usage"] = Value::Object(usage);
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields() -> ResponseFieldMap {
        ResponseFieldMap {
            choices: "/data/results".into(),
            content: "/parts/0/text".into(),
            finish_reason: "/finished".into(),
            prompt_tokens: Some("/tokens/in".into()),
            completion_tokens: Some("/tokens/out".into()),
            total_tokens: Some("/tokens/total".into()),
        }
    }

    fn upstream() -> Value {
        json!({
            "data": {"results": [
                {"parts": [{"text": "一"}], "finished": "length"},
                {"parts": [{"text": "two"}], "finished": "stop"}
            ]},
            "tokens": {"in": 0, "out": 2, "total": null},
            "internal": {"trace": "unmapped"},
        })
    }

    #[test]
    fn projects_each_choice_and_only_reported_counters() {
        let mapped =
            decode_completion(upstream(), Some(&fields()), "req_fixture", "model").unwrap();
        assert_eq!(mapped["id"], "chatcmpl-fixture");
        assert_eq!(mapped["model"], "model");
        assert_eq!(
            mapped["choices"],
            json!([
                {"index": 0, "message": {"role": "assistant", "content": "一"}, "finish_reason": "length"},
                {"index": 1, "message": {"role": "assistant", "content": "two"}, "finish_reason": "stop"}
            ])
        );
        assert_eq!(
            mapped["usage"],
            json!({"prompt_tokens": 0, "completion_tokens": 2})
        );
        assert!(mapped.get("internal").is_none());
        let mut no_counters = upstream();
        no_counters.as_object_mut().unwrap().remove("tokens");
        assert!(
            decode_completion(no_counters, Some(&fields()), "req_fixture", "model")
                .unwrap()
                .get("usage")
                .is_none()
        );
    }

    #[test]
    fn rejects_malformed_slots_even_when_other_choices_are_valid() {
        for (path, bad) in [
            ("/data/results", json!([])),
            ("/data/results", json!({})),
            ("/data/results/1/parts", json!([])),
            ("/data/results/1/parts/0/text", Value::Null),
            ("/data/results/1/finished", json!("")),
            ("/data/results/1/finished", json!("vendor_done")),
            ("/tokens/out", json!(-1)),
            ("/tokens/out", json!(2.1)),
            ("/tokens/out", json!("2")),
        ] {
            let mut value = upstream();
            *value.pointer_mut(path).unwrap() = bad;
            let error =
                decode_completion(value, Some(&fields()), "req_fixture", "model").unwrap_err();
            assert_eq!(
                (error.code.as_str(), error.status, error.retryable),
                ("upstream_invalid_response", 502, false),
                "{path}"
            );
        }
    }

    #[test]
    fn upstream_errors_are_classified_before_projection() {
        let mut value = upstream();
        value["error"] = json!({"type": "rate_limit_error", "message": "not public"});
        let error = decode_completion(value, Some(&fields()), "req_fixture", "model").unwrap_err();
        assert_eq!(
            (error.code.as_str(), error.status),
            ("upstream_rate_limited", 429)
        );
        assert!(!format!("{error:?}").contains("not public"));
    }
}
