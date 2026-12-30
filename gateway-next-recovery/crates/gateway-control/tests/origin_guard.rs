// The same-origin guard has to reject a foreign page while accepting the console
// when it sits behind a TLS-terminating proxy.
//
// Those two requirements pull in opposite directions, and the comparison used to
// satisfy only the first: it demanded the Origin port and the Host port be equal.
// A browser sends `Origin: https://host` (implicitly 443) while a proxy forwards
// `Host: host` or `Host: host:18815`, so the console rejected itself — which is
// exactly what happened over the tunnel.
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use gateway_control::{metrics, router, GatewayContext};
use gateway_storage::Store;
use std::{path::Path, sync::Arc};
use tower::ServiceExt;

fn context(dir: &Path) -> GatewayContext {
    // The default context faces clients directly, so the proxy headers are ignored.
    context_with(dir, false)
}

fn context_with(dir: &Path, trust_forwarded_host: bool) -> GatewayContext {
    GatewayContext {
        store: Arc::new(Store::open(&dir.join("db.sqlite")).unwrap()),
        data_dir: None,
        vault: Arc::new(gateway_credentials::Vault::open(&dir.join("key")).unwrap()),
        relay: gateway_relay::OpenAiRelay::new().unwrap(),
        plugins: Arc::new(gateway_plugin_registry::PluginCatalog::with_builtins()),
        admin_token: Some(Arc::new("admin-token-for-tests-0123456789".into())),
        allowed_hosts: Arc::new(vec!["console.example".into(), "127.0.0.1".into()]),
        trust_forwarded_host,
        metrics: Arc::new(metrics::Metrics::new()),
        lanes: Arc::default(),
        first_byte: Arc::default(),
        subscription_refresh: Arc::default(),
        renew_backoff: Arc::default(),
        checkin_ledger: Arc::default(),
        auth_flows: Arc::default(),
        login_flows: Arc::default(),
        loopbacks: Arc::default(),
        providers: Arc::new(gateway_plugin_registry::providers::ProviderCatalog::default()),
        allowances: Arc::default(),
        routing_cursors: Arc::default(),
        progress: Arc::default(),
        otlp: None,
    }
}

async fn status(
    state: &GatewayContext,
    host: &str,
    origin: Option<&str>,
    referer: Option<&str>,
) -> StatusCode {
    let mut request = Request::get("/api/v1/health")
        .header("host", host)
        .header("x-gateway-admin", "admin-token-for-tests-0123456789");
    if let Some(origin) = origin {
        request = request.header("origin", origin);
    }
    if let Some(referer) = referer {
        request = request.header("referer", referer);
    }
    router(state.clone())
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn the_console_behind_a_tls_proxy_accepts_its_own_origin() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    // What a browser actually sends through a TLS-terminating proxy: https origin
    // with no explicit port, and a Host that may or may not carry the backend port.
    assert_eq!(
        status(
            &state,
            "console.example",
            Some("https://console.example"),
            None
        )
        .await,
        StatusCode::OK
    );
    assert_eq!(
        status(
            &state,
            "console.example:18815",
            Some("https://console.example"),
            None
        )
        .await,
        StatusCode::OK
    );
    // A plain http origin is the direct-loopback case.
    assert_eq!(
        status(
            &state,
            "127.0.0.1:8830",
            Some("http://127.0.0.1:8830"),
            None
        )
        .await,
        StatusCode::OK
    );
    // Referer is checked the same way, since a form post may carry it instead.
    assert_eq!(
        status(
            &state,
            "console.example",
            None,
            Some("https://console.example/app/")
        )
        .await,
        StatusCode::OK
    );
}

#[tokio::test]
async fn a_foreign_origin_is_still_refused() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    // Different host: this is the case the guard exists for.
    assert_eq!(
        status(
            &state,
            "console.example",
            Some("https://evil.example"),
            None
        )
        .await,
        StatusCode::FORBIDDEN
    );
    // A different host on any port is refused, which is the case the guard exists
    // for. The port itself is deliberately not part of the decision: a proxy may
    // terminate TLS or forward on any port, and requiring the two to agree is
    // exactly what broke the console behind a tunnel.
    assert_eq!(
        status(
            &state,
            "console.example:18815",
            Some("https://evil.example:9999"),
            None
        )
        .await,
        StatusCode::FORBIDDEN
    );
    // A non-http scheme is not an origin this gateway serves, even for an
    // allow-listed host.
    assert_eq!(
        status(
            &state,
            "console.example",
            Some("file://console.example"),
            None
        )
        .await,
        StatusCode::FORBIDDEN
    );
    // An unlisted host is refused before the origin is even considered.
    assert_eq!(
        status(&state, "other.example", Some("https://other.example"), None).await,
        StatusCode::FORBIDDEN
    );
}

/// A tunnel rewrites `Host` to the backend it forwards to. Trusting the
/// forwarded header is what lets the console keep working when that address is
/// not in the allow-list by itself.
async fn status_forwarded(
    state: &GatewayContext,
    host: &str,
    forwarded: &str,
    origin: &str,
) -> StatusCode {
    router(state.clone())
        .oneshot(
            Request::get("/api/v1/health")
                .header("host", host)
                .header("x-forwarded-host", forwarded)
                .header("origin", origin)
                .header("x-gateway-admin", "admin-token-for-tests-0123456789")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn a_trusted_proxy_may_restore_the_public_host() {
    let dir = tempfile::tempdir().unwrap();
    let state = context_with(dir.path(), true);
    // The proxy rewrote Host to an address nobody allow-listed, and says what the
    // client actually asked for. Only the forwarded reading can pass, so this
    // pins that the header is the one consulted.
    assert_eq!(
        status_forwarded(
            &state,
            "10.0.0.9:18815",
            "console.example",
            "https://console.example"
        )
        .await,
        StatusCode::OK
    );
    // Trusting the header does not widen the allow-list: a forwarded name that
    // nobody configured is still refused.
    assert_eq!(
        status_forwarded(
            &state,
            "10.0.0.9:18815",
            "evil.example",
            "https://evil.example"
        )
        .await,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn an_untrusted_proxy_header_cannot_widen_the_allow_list() {
    let dir = tempfile::tempdir().unwrap();
    let state = context_with(dir.path(), false);
    // Without a trusted proxy in front, this header is just something the caller
    // typed. Honouring it would let anyone reach the API from an unlisted host,
    // which is exactly what this refuses.
    assert_eq!(
        status_forwarded(
            &state,
            "10.0.0.9:18815",
            "console.example",
            "https://console.example"
        )
        .await,
        StatusCode::FORBIDDEN
    );
}
