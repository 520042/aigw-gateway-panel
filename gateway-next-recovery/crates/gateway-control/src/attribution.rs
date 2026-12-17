//! Client-key attribution for `/v1` traffic.
//!
//! This layer only records *which* access key issued a request, so the request
//! journal can attribute usage. It deliberately enforces no quota: this gateway
//! is single-user tooling for checking endpoint and model availability, and
//! per-key rate limits would be unused complexity.
//!
//! Admin console calls carry no client token and are skipped.

use crate::GatewayContext;
use axum::{
    extract::{Request, State},
    http::header,
    middleware::Next,
    response::Response,
};

/// Which client key is responsible for the current request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientIdentity {
    pub key_id: String,
    /// The key's label, for `ctx.key.name` in a request hook. Never the token.
    pub key_name: String,
}

/// The caller's own labels for one request: `X-Magpie-Agent` and
/// `X-Magpie-Purpose`.
///
/// Magpie's agents send the first and some tools the second (a cache keep-alive,
/// a probe). They are recorded as-is after bounds, never parsed into behaviour.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RequestLabels {
    pub agent: Option<String>,
    pub purpose: Option<String>,
}

impl RequestLabels {
    pub fn from_headers(headers: &axum::http::HeaderMap) -> Self {
        Self {
            agent: header_label(headers, "x-magpie-agent"),
            purpose: header_label(headers, "x-magpie-purpose"),
        }
    }
}

/// A label a caller supplied, bounded and stripped.
///
/// 64 bytes, no control characters, non-empty: a value that is not a label is
/// dropped rather than stored, because the console renders these next to every
/// model and a newline would break the row.
fn header_label(headers: &axum::http::HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| {
            !value.is_empty() && value.len() <= 64 && value.chars().all(|ch| !ch.is_control())
        })
        .map(str::to_owned)
}

pub async fn attribute(
    State(state): State<GatewayContext>,
    mut request: Request,
    next: Next,
) -> Response {
    if request.uri().path().starts_with("/v1/") {
        let raw = request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .unwrap_or("");
        // Authentication already ran; a lookup failure here only means we cannot
        // attribute the call, which must not block an authorized request.
        if let Ok(Some((key_id, key_name))) = state.store.key_identity_for_token(raw) {
            request
                .extensions_mut()
                .insert(ClientIdentity { key_id, key_name });
        }
    }
    next.run(request).await
}
