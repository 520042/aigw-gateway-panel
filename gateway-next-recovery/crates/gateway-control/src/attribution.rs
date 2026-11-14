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
        if let Ok(Some(key_id)) = state.store.key_id_for_token(raw) {
            request.extensions_mut().insert(ClientIdentity { key_id });
        }
    }
    next.run(request).await
}
