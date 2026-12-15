//! Explicit, one-model check through the same execution path as Chat.
use crate::{chat, ApiError, GatewayContext};
use axum::{
    extract::{rejection::JsonRejection, Path, State},
    http::header,
    Json,
};
use gateway_domain::{CanonicalRequest, ChatMessage, MessageContent};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::{Duration, Instant};

pub(crate) const ROUTE: &str = "/api/v1/provider-connections/:id/model-check";
const LIMIT: usize = 8 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CheckInput {
    model: String,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Available,
    Failed,
    Inconclusive,
}

#[derive(Serialize)]
pub(crate) struct CheckResult {
    model: String,
    outcome: Outcome,
    duration_ms: u64,
    request_id: Option<String>,
    code: Option<String>,
}

pub(crate) async fn check(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
    input: Result<Json<CheckInput>, JsonRejection>,
) -> Result<Json<CheckResult>, ApiError> {
    let invalid = || ApiError::new(400, "INVALID_MODEL_CHECK");
    let Json(CheckInput { model }) = input.map_err(|_| invalid())?;
    // Only a Provider id can become an explicit route selector. The request
    // cannot supply an alias, group, URL, prompt or arbitrary chat parameters.
    if !id.strip_prefix("pc_").is_some_and(|part| {
        !part.is_empty()
            && part
                .bytes()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
    }) || model.trim().is_empty()
        || model.len() > 256
        || model.chars().any(char::is_control)
    {
        return Err(invalid());
    }
    let request = CanonicalRequest {
        model: format!("{model}@{id}"),
        messages: vec![ChatMessage {
            role: "user".into(),
            content: MessageContent::Text("Reply with OK.".into()),
            ..Default::default()
        }],
        max_tokens: Some(32),
        ..Default::default()
    };
    let started = Instant::now();
    let execution = async {
        let response = chat::execute_attributed(
            state,
            request,
            None,
            None,
            chat::EntryContext {
                route: ROUTE,
                hook_failed: false,
                labels: crate::attribution::RequestLabels {
                    purpose: Some("model_check".into()),
                    ..Default::default()
                },
                plan: Default::default(),
            },
        )
        .await;
        let response = match response {
            Ok(response) => response,
            Err(mut error) if !error.logged_by_journal => {
                error.body.error.message = error.body.error.code.clone();
                return Err(error);
            }
            Err(error) => {
                // This diagnostic endpoint never returns the vendor's body,
                // including when the normal client path carries a detail.
                let detail = error.body.error;
                return Ok((Outcome::Failed, Some(detail.request_id), Some(detail.code)));
            }
        };
        let request_id = response
            .headers()
            .get("x-gateway-request-id")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let usable = response.status().is_success()
            && response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .is_some_and(crate::response_fields::is_json)
            && axum::body::to_bytes(response.into_body(), LIMIT)
                .await
                .ok()
                .and_then(|body| serde_json::from_slice::<Value>(&body).ok())
                .is_some_and(has_text);
        Ok(if usable {
            (Outcome::Available, request_id, None)
        } else {
            (
                Outcome::Inconclusive,
                request_id,
                Some("MODEL_CHECK_NO_TEXT".into()),
            )
        })
    };
    let (outcome, request_id, code) =
        match tokio::time::timeout(Duration::from_secs(30), execution).await {
            Ok(result) => result?,
            Err(_) => (
                Outcome::Inconclusive,
                None,
                Some("MODEL_CHECK_TIMEOUT".into()),
            ),
        };
    Ok(Json(CheckResult {
        model,
        outcome,
        duration_ms: started.elapsed().as_millis() as u64,
        request_id,
        code,
    }))
}

fn has_text(value: Value) -> bool {
    gateway_relay::inspect_chat_completion(&value).is_ok()
        && value["choices"].as_array().is_some_and(|choices| {
            choices.iter().any(|choice| {
                choice
                    .pointer("/message/content")
                    .and_then(Value::as_str)
                    .is_some_and(|text| !text.trim().is_empty())
            })
        })
}
