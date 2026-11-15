use crate::{ApiError, GatewayContext};
use axum::{
    extract::{Request, State},
    http::{header, Method},
    middleware::Next,
    response::Response,
};
use subtle::ConstantTimeEq;

pub async fn guard(
    State(state): State<GatewayContext>,
    request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| ApiError::new(403, "INVALID_HOST"))?;
    let parsed = url::Url::parse(&format!("http://{host}"))
        .map_err(|_| ApiError::new(403, "INVALID_HOST"))?;
    let hostname = parsed.host_str().unwrap_or("").trim_matches(['[', ']']);
    if !state.allowed_hosts.iter().any(|h| h == hostname) {
        return Err(ApiError::new(403, "INVALID_HOST"));
    }
    // The OAuth2 callback is reached by the *provider's redirect* inside a
    // browser. Two consequences, both deliberate and both scoped to this one
    // path: it cannot carry the admin header (protected by the single-use,
    // expiring `state` instead), and the browser may send the provider's own
    // Origin/Referer. Every other /api/ path keeps the same-origin rule.
    let is_oauth_callback = request.method() == Method::GET
        && request.uri().path() == "/api/v1/subscriptions/oauth/callback";
    if !is_oauth_callback {
        // A foreign website must not be able to drive a loopback admin API.
        for header_name in [header::ORIGIN, header::REFERER] {
            if let Some(origin) = request.headers().get(header_name) {
                let origin = origin
                    .to_str()
                    .ok()
                    .and_then(|s| url::Url::parse(s).ok())
                    .ok_or_else(|| ApiError::new(403, "INVALID_ORIGIN"))?;
                if !matches!(origin.scheme(), "http" | "https")
                    || origin.host_str() != parsed.host_str()
                    || origin.port() != parsed.port()
                {
                    return Err(ApiError::new(403, "INVALID_ORIGIN"));
                }
            }
        }
    }
    if request.uri().path().starts_with("/api/") {
        if is_oauth_callback {
            // Host check above still applies; the handler validates the
            // single-use state and PKCE verifier before doing anything.
            return Ok(next.run(request).await);
        }
        if let Some(token) = &state.admin_token {
            let supplied = request
                .headers()
                .get("x-gateway-admin")
                .and_then(|h| h.to_str().ok())
                .unwrap_or("");
            if !bool::from(supplied.as_bytes().ct_eq(token.as_bytes())) {
                return Err(ApiError::new(401, "ADMIN_AUTH_REQUIRED"));
            }
        }
        if matches!(
            *request.method(),
            Method::POST | Method::PUT | Method::PATCH
        ) && !request
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|h| h.to_str().ok())
            .is_some_and(|h| {
                h.split(';')
                    .next()
                    .is_some_and(|v| v.trim() == "application/json")
            })
        {
            return Err(ApiError::new(415, "JSON_REQUIRED"));
        }
    } else {
        let raw = request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or("");
        if !state.store.verify_key(raw).map_err(ApiError::storage)? {
            return Err(ApiError::new(401, "ACCESS_KEY_REQUIRED"));
        }
    }
    Ok(next.run(request).await)
}
