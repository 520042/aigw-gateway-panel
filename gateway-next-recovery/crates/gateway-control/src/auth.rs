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
    let (host, from_forwarded) = effective_host(&state, request.headers(), request.uri().host());
    let Some(host) = host else {
        return Err(ApiError::new(403, "INVALID_HOST"));
    };
    let hostname = host_name(&host).ok_or_else(|| ApiError::new(403, "INVALID_HOST"))?;
    if !state.allowed_hosts.iter().any(|h| h == &hostname) {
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
                // The port is not compared: a proxy may terminate TLS on 443 or
                // pass plain http on another port, and the host is what carries
                // the security here.
                let origin_host = origin.host_str().unwrap_or("").trim_matches(['[', ']']);
                // Two shapes, because the request does not always say which name
                // the browser used.
                //
                // When a trusted proxy told us (via `Forwarded` or
                // `X-Forwarded-Host`), that name *is* the one the client asked
                // for, so plain same-origin is both required and sufficient.
                //
                // When it did not — a direct request, or a proxy that rewrites
                // `Host` to its backend and forwards no such header, which is what
                // the DevBridge tunnel does — the public name is simply absent
                // from the request. There the allow-list is the gate: an origin
                // this deployment answers on cannot be a foreign page, and a
                // rebinding page is separately stopped by the `Host` check above.
                // Requiring equality here is what rejected the tunnel's own
                // console.
                let accepted = if from_forwarded {
                    origin_host == hostname
                } else {
                    state.allowed_hosts.iter().any(|h| h == origin_host)
                };
                if !matches!(origin.scheme(), "http" | "https") || !accepted {
                    eprintln!(
                        "origin_rejected host={:?} forwarded={:?} origin={:?} origin_host={:?}",
                        host,
                        header_str(request.headers(), "x-forwarded-host"),
                        origin.as_str(),
                        origin_host
                    );
                    return Err(ApiError::new(403, "INVALID_ORIGIN"));
                }
            }
        }
    }
    // A community page's frame is neither an admin call nor a client API call:
    // an iframe cannot send either header. Its random path token authorises it,
    // and the handler checks that token before it reads a byte. The host check
    // above still applies.
    if request.uri().path().starts_with("/pkg-page/") {
        return Ok(next.run(request).await);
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

/// The host a request was addressed to, honouring forwarder headers only when the
/// operator said there is a trusted proxy in front.
///
/// A reverse proxy connects to the backend over its own address and sends that in
/// `Host`, so the public name arrives only in `X-Forwarded-Host` (or `Forwarded`).
/// Without this the allow-list could never match behind a proxy, which is the
/// shape a tunnel or a load balancer produces.
fn effective_host(
    state: &GatewayContext,
    headers: &axum::http::HeaderMap,
    uri_authority: Option<&str>,
) -> (Option<String>, bool) {
    if state.trust_forwarded_host {
        // `Forwarded` is the standard form; `X-Forwarded-Host` is what most proxies
        // actually send. Standard first, then the de-facto header. Both may carry a
        // comma-separated chain: the first entry is the one the client's request
        // named, the rest were added by intermediate hops.
        if let Some(value) = header_str(headers, "forwarded") {
            if let Some(host) = forwarded_host(value) {
                return (Some(host), true);
            }
        }
        if let Some(value) = header_str(headers, "x-forwarded-host") {
            if let Some(first) = value.split(',').next().map(str::trim) {
                if !first.is_empty() {
                    return (Some(first.to_owned()), true);
                }
            }
        }
    }
    let host = header_str(headers, "host")
        .map(str::to_owned)
        .or_else(|| uri_authority.map(str::to_owned));
    (host, false)
}

fn header_str<'a>(headers: &'a axum::http::HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

/// Extract `host=` from an RFC 7239 `Forwarded` value.
///
/// Only the first element is read, and the value may be quoted with escapes. A
/// malformed element yields `None` so the caller falls back rather than trusting
/// a partially understood header.
fn forwarded_host(value: &str) -> Option<String> {
    let first = value.split(',').next()?.trim();
    for pair in first.split(';') {
        let pair = pair.trim();
        let Some((key, raw)) = pair.split_once('=') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("host") {
            continue;
        }
        let raw = raw.trim();
        let unquoted = if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
            raw[1..raw.len() - 1].replace("\\\"", "\"")
        } else {
            raw.to_owned()
        };
        if unquoted.is_empty() {
            return None;
        }
        return Some(unquoted);
    }
    None
}

/// Host part of a `host[:port]` value, without brackets around an IPv6 literal.
fn host_name(value: &str) -> Option<String> {
    let parsed = url::Url::parse(&format!("http://{value}")).ok()?;
    let host = parsed.host_str()?.trim_matches(['[', ']']).to_owned();
    if host.is_empty() {
        None
    } else {
        Some(host)
    }
}
