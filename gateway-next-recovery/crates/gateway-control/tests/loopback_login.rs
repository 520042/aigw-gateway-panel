//! A loopback login, end to end: start, browser redirect, code exchange, account.
//!
//! Several platforms pin the OAuth callback to `http://127.0.0.1:<port>/<path>` and
//! refuse to render a login page for anything else — verified live against Trae. The
//! gateway therefore binds a port itself and receives the redirect there, which this
//! test drives with a real HTTP client against a simulated platform.
//!
//! What is proven here, and what is not: the *shape* is proven — the listener is
//! bound, the authorize URL carries the declared callback under the declared name, the
//! browser's redirect is captured, the code is exchanged once, and the resulting
//! account is stored. It is **not** evidence that any real platform accepts these
//! values; that needs a real login against each platform.

use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    response::IntoResponse,
    routing::post,
    Json, Router,
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_plugin_registry::providers::load_provider_dir;
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::Store;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

/// Tokens are generated per run so no credential literal appears in this file.
fn nonce() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 6];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Percent-decode a form value, the way a real form parser would.
///
/// The client encodes what it sends; a mock that compared the raw wire form would
/// assert against its own encoding bug rather than the value the platform receives.
fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok();
                match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                    Some(byte) => {
                        out.push(byte);
                        index += 3;
                    }
                    None => {
                        out.push(b'%');
                        index += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

type Exchanges = Arc<Mutex<Vec<Value>>>;

fn context(dir: &std::path::Path, providers: &std::path::Path) -> GatewayContext {
    GatewayContext {
        store: Arc::new(Store::open(&dir.join("db.sqlite")).unwrap()),
        data_dir: None,
        vault: Arc::new(Vault::open(&dir.join("key")).unwrap()),
        relay: OpenAiRelay::new().unwrap(),
        plugins: Arc::new(PluginCatalog::with_builtins()),
        admin_token: None,
        allowed_hosts: Arc::new(vec!["localhost".into(), "127.0.0.1".into()]),
        trust_forwarded_host: false,
        metrics: Arc::new(gateway_control::metrics::Metrics::new()),
        lanes: Arc::new(gateway_control::lanes::LaneRegistry::default()),
        first_byte: Arc::new(gateway_control::first_byte::FirstByteTimeout::default()),
        subscription_refresh: Arc::default(),
        renew_backoff: Arc::default(),
        checkin_ledger: Arc::default(),
        auth_flows: Arc::default(),
        login_flows: Arc::default(),
        loopbacks: Arc::default(),
        providers: Arc::new(load_provider_dir(providers).unwrap()),
        allowances: Arc::default(),
        routing_cursors: Arc::default(),
        progress: Arc::default(),
        otlp: None,
    }
}

/// A simulated platform: one token endpoint that accepts a form or a JSON body.
///
/// The endpoint records what it was sent, so "the exchange happened once with the
/// right verifier" is asserted from the platform's side rather than from ours. It
/// parses both encodings because the manifest decides which one is correct, and a
/// wrongly-encoded request must fail here rather than pass silently.
async fn simulated_platform(token: String) -> (String, Exchanges) {
    let seen: Exchanges = Arc::default();
    let sink = Arc::clone(&seen);
    let app = Router::new().route(
        "/token",
        post(
            move |headers: axum::http::HeaderMap, body: axum::body::Bytes| {
                let sink = Arc::clone(&sink);
                let token = token.clone();
                async move {
                    let content_type = headers
                        .get("content-type")
                        .and_then(|value| value.to_str().ok())
                        .unwrap_or("")
                        .to_owned();
                    let text = String::from_utf8_lossy(&body).into_owned();
                    let parsed = if content_type.starts_with("application/json") {
                        serde_json::from_str::<Value>(&text).ok()
                    } else {
                        let mut map = serde_json::Map::new();
                        for pair in text.split('&').filter(|pair| !pair.is_empty()) {
                            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                            map.insert(key.to_owned(), Value::String(percent_decode(value)));
                        }
                        (!map.is_empty()).then_some(Value::Object(map))
                    };
                    let Some(parsed) = parsed else {
                        return (StatusCode::BAD_REQUEST, "unreadable body").into_response();
                    };
                    sink.lock().unwrap().push(parsed);
                    Json(json!({
                        "access_token": token,
                        "refresh_token": format!("r-{token}"),
                    }))
                    .into_response()
                }
            },
        ),
    );
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (base, seen)
}

/// Write a provider manifest into a directory and return that directory.
fn manifest(
    dir: &std::path::Path,
    id: &str,
    token_endpoint: &str,
    extra: &str,
) -> std::path::PathBuf {
    let root = dir.join("providers");
    let folder = root.join(id);
    std::fs::create_dir_all(&folder).unwrap();
    let text = format!(
        r#"
id = "{id}"
name = {{ default = "Simulated" }}
group = "client"
login = "device"
base_url = "https://example.invalid"
login_url = "https://example.invalid/login"
plugin_id = "openai-compatible"

[login_params]
loopback_path = "/authorize"
redirect_param_names = ["redirect_uri"]
authorize_endpoint = "https://example.invalid/authorization"
client_id = "simulated-client"
token_endpoint = "{token_endpoint}"
pkce = true
{extra}
"#
    );
    std::fs::write(folder.join("provider.toml"), text).unwrap();
    root
}

/// POST the login start and return the JSON body.
async fn start(state: &GatewayContext, id: &str) -> Value {
    start_targeted(state, id, None).await
}

async fn start_targeted(state: &GatewayContext, id: &str, connection: Option<&str>) -> Value {
    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/subscriptions/login")
        .header("host", "127.0.0.1:8080")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "platform": id, "name": "simulated account", "connection_id": connection })
                .to_string(),
        ))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    let value: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    assert_eq!(status, StatusCode::OK, "start failed: {value}");
    value
}

/// Poll a started login, returning the JSON body whatever the status.
async fn poll(state: &GatewayContext, id: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("GET")
        .uri(format!("/api/v1/subscriptions/login/{id}"))
        .header("host", "127.0.0.1:8080")
        .body(Body::empty())
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

/// Drive the browser's half: GET the loopback URL the flow declared.
///
/// This is what a real browser does after the operator signs in, so it goes over a
/// real socket rather than calling into the listener's internals.
async fn browser_follows_redirect(redirect_uri: &str, query: &str) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let host = redirect_uri
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap()
        .to_owned();
    let path = redirect_uri.trim_start_matches("http://");
    let path = path
        .split_once('/')
        .map(|(_, rest)| format!("/{rest}"))
        .unwrap();
    let mut socket = tokio::net::TcpStream::connect(&host).await.unwrap();
    socket
        .write_all(format!("GET {path}?{query} HTTP/1.1\r\nHost: {host}\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut reply = Vec::new();
    let _ = socket.read_to_end(&mut reply).await;
    let reply = String::from_utf8_lossy(&reply);
    assert!(reply.contains("200 OK"), "browser saw: {reply}");
}

fn temp_root(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("gw-loopback-{name}-{}", nonce()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[tokio::test]
async fn a_loopback_login_finishes_after_the_browser_arrives() {
    let dir = temp_root("happy");
    let token = format!("tok-{}", nonce());
    let (platform, seen) = simulated_platform(token.clone()).await;
    let providers = manifest(&dir, "sim-loopback", &format!("{platform}/token"), "");
    let state = context(&dir, &providers);

    for (id, site) in [("pc_selected", "selected"), ("pc_other", "other")] {
        state
            .store
            .create_provider_connection(
                &gateway_domain::ProviderConnection {
                    id: id.into(),
                    provider_id: "sim-loopback".into(),
                    display_name: site.into(),
                    site: Some(site.into()),
                    implementation_kind: "first_party".into(),
                    implementation_id: Some("openai-compatible".into()),
                    package_name: None,
                    package_version: None,
                    package_sha256: None,
                    execution_fingerprint: None,
                    base_url: None,
                    allow_private: false,
                    auth_kind: "oauth".into(),
                    credential_ref: None,
                    capabilities: vec![],
                    enabled: true,
                    checkin_enabled: false,
                    status: "unconfigured".into(),
                    last_error: None,
                    revision: 1,
                    created_at: 1,
                    updated_at: 1,
                },
                None,
            )
            .unwrap();
    }
    let started = start_targeted(&state, "sim-loopback", Some("pc_selected")).await;
    let id = started["login_id"].as_str().unwrap().to_owned();
    let authorize_url = started["authorize_url"].as_str().unwrap().to_owned();
    // The authorize URL must carry the loopback callback under the declared name —
    // Trae validates `auth_callback_url` with a regex, so the spelling is the protocol.
    assert!(
        authorize_url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A"),
        "authorize URL lacks the callback: {authorize_url}"
    );
    assert!(authorize_url.contains("code_challenge_method=S256"));
    let redirect_uri = started["detail"]["redirect_uri"]
        .as_str()
        .expect("the start response must disclose the callback it declared")
        .to_owned();

    // Before the browser arrives the console is told to keep polling, not that the
    // login failed.
    let (_, pending) = poll(&state, &id).await;
    assert_eq!(pending["status"], "pending", "poll said: {pending}");
    assert!(
        seen.lock().unwrap().is_empty(),
        "nothing may be exchanged before the operator finishes"
    );

    // The browser reaches the listener with a code and the state the flow issued.
    let state_param = authorize_url
        .split("state=")
        .nth(1)
        .and_then(|rest| rest.split('&').next())
        .expect("the authorize URL carries a state")
        .to_owned();
    browser_follows_redirect(&redirect_uri, &format!("code=AUTHCODE&state={state_param}")).await;

    let (status, authorized) = poll(&state, &id).await;
    assert_eq!(status, StatusCode::OK, "poll failed: {authorized}");
    assert_eq!(
        authorized["status"], "authorized",
        "poll said: {authorized}"
    );
    assert_eq!(authorized["account"]["platform"], "sim-loopback");
    let selected = state
        .store
        .provider_connection("pc_selected")
        .unwrap()
        .unwrap();
    let other = state
        .store
        .provider_connection("pc_other")
        .unwrap()
        .unwrap();
    assert_eq!(
        selected.credential_ref.as_deref(),
        authorized["account"]["id"].as_str()
    );
    assert_eq!(selected.revision, 2);
    assert!(other.credential_ref.is_none());
    assert_eq!(other.revision, 1);

    // Exactly one exchange, with the declared verifier and the same redirect URI the
    // authorize URL carried — a token endpoint that sees a different one rejects it.
    let exchanges = seen.lock().unwrap().clone();
    assert_eq!(
        exchanges.len(),
        1,
        "the code must be exchanged exactly once"
    );
    let sent = &exchanges[0];
    assert_eq!(sent["code"], "AUTHCODE");
    assert_eq!(sent["grant_type"], "authorization_code");
    assert_eq!(sent["redirect_uri"], redirect_uri.as_str());
    assert_eq!(sent["client_id"], "simulated-client");
    assert!(
        sent["code_verifier"]
            .as_str()
            .is_some_and(|v| !v.is_empty()),
        "the PKCE verifier must be presented"
    );

    // The stored account carries a credential, and it is the ciphertext rather than the
    // token: the rule is that no usable credential is ever at rest in the clear.
    let accounts = state.store.subscription_accounts().unwrap();
    assert_eq!(accounts.len(), 1);
    let (_, encrypted) = state
        .store
        .subscription_credential(&accounts[0].id)
        .unwrap()
        .expect("the credential must be stored");
    assert!(
        !encrypted.contains(&token),
        "the access token must not be stored in the clear"
    );

    // An edited target must not be overwritten by a callback that started earlier.
    // A login with no target must not infer one from the provider name either.
    for target in [Some("pc_selected"), None] {
        let started = start_targeted(&state, "sim-loopback", target).await;
        if target.is_some() {
            assert!(state
                .store
                .update_provider_connection(
                    "pc_selected",
                    &[],
                    false,
                    None,
                    None,
                    false,
                    "disabled",
                    2,
                )
                .unwrap());
        }
        let flow = url::Url::parse(started["authorize_url"].as_str().unwrap()).unwrap();
        let state_param = flow
            .query_pairs()
            .find(|(name, _)| name == "state")
            .unwrap()
            .1;
        browser_follows_redirect(
            started["detail"]["redirect_uri"].as_str().unwrap(),
            &format!("code=AUTHCODE&state={state_param}"),
        )
        .await;
        let (status, response) = poll(&state, started["login_id"].as_str().unwrap()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(response["status"], "authorized");
        if target.is_some() {
            assert_eq!(
                response["account"]["connection_sync"]["connections"][0]["status"],
                "bind_failed"
            );
        } else {
            assert!(response["account"]["connection_sync"].is_null());
        }
        let unchanged = state
            .store
            .provider_connection("pc_selected")
            .unwrap()
            .unwrap();
        assert_eq!(unchanged.credential_ref, selected.credential_ref);
        assert_eq!(unchanged.revision, 3);
        assert!(!unchanged.enabled);
        let other = state
            .store
            .provider_connection("pc_other")
            .unwrap()
            .unwrap();
        assert!(other.credential_ref.is_none());
        assert_eq!(other.revision, 1);
    }

    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn a_callback_for_another_login_is_refused() {
    let dir = temp_root("state");
    let token = format!("tok-{}", nonce());
    let (platform, seen) = simulated_platform(token).await;
    let providers = manifest(&dir, "sim-loopback", &format!("{platform}/token"), "");
    let state = context(&dir, &providers);

    let started = start(&state, "sim-loopback").await;
    let id = started["login_id"].as_str().unwrap().to_owned();
    let redirect_uri = started["detail"]["redirect_uri"]
        .as_str()
        .unwrap()
        .to_owned();

    // A callback carrying a state this flow never issued: the code is an attacker's,
    // and exchanging it would store their account as the operator's.
    browser_follows_redirect(&redirect_uri, "code=STOLEN&state=not-mine").await;
    let (status, refused) = poll(&state, &id).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(refused["status"], "pending");
    let warning = refused["warning"].as_str().unwrap_or("");
    assert!(
        warning.contains("state did not match"),
        "the poll must say why: {refused}"
    );
    assert!(
        seen.lock().unwrap().is_empty(),
        "a mismatched state must not reach the platform"
    );

    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn a_platform_refusal_is_reported_rather_than_hidden() {
    let dir = temp_root("refused");
    let token = format!("tok-{}", nonce());
    let (platform, seen) = simulated_platform(token).await;
    let providers = manifest(&dir, "sim-loopback", &format!("{platform}/token"), "");
    let state = context(&dir, &providers);

    let started = start(&state, "sim-loopback").await;
    let id = started["login_id"].as_str().unwrap().to_owned();
    let authorize_url = started["authorize_url"].as_str().unwrap().to_owned();
    let redirect_uri = started["detail"]["redirect_uri"]
        .as_str()
        .unwrap()
        .to_owned();
    let state_param = authorize_url
        .split("state=")
        .nth(1)
        .and_then(|rest| rest.split('&').next())
        .unwrap()
        .to_owned();

    // The platform answers the *redirect* with an error instead of a code — the shape
    // a declined consent takes.
    browser_follows_redirect(
        &redirect_uri,
        &format!("error=access_denied&state={state_param}"),
    )
    .await;
    let (status, refused) = poll(&state, &id).await;
    assert_eq!(status, StatusCode::OK);
    let warning = refused["warning"].as_str().unwrap_or("");
    assert!(
        warning.contains("access_denied"),
        "the platform's own reason must reach the console: {refused}"
    );
    assert!(seen.lock().unwrap().is_empty());

    // The same reason is reported again rather than a second, different-looking
    // failure: re-sending a spent code would read as a new error.
    let (_, again) = poll(&state, &id).await;
    assert_eq!(
        again["warning"].as_str().unwrap_or(""),
        warning,
        "a recorded failure must be stable across polls"
    );

    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn cancelling_a_login_releases_its_port() {
    let dir = temp_root("cancel");
    let token = format!("tok-{}", nonce());
    let (platform, _seen) = simulated_platform(token).await;
    let providers = manifest(&dir, "sim-loopback", &format!("{platform}/token"), "");
    let state = context(&dir, &providers);

    let started = start(&state, "sim-loopback").await;
    let id = started["login_id"].as_str().unwrap().to_owned();
    let redirect_uri = started["detail"]["redirect_uri"]
        .as_str()
        .unwrap()
        .to_owned();
    let port: u16 = redirect_uri
        .trim_start_matches("http://127.0.0.1:")
        .split('/')
        .next()
        .unwrap()
        .parse()
        .unwrap();

    let request = Request::builder()
        .method("DELETE")
        .uri(format!("/api/v1/subscriptions/login/{id}"))
        .header("host", "127.0.0.1:8080")
        .body(Body::empty())
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    // The port must be free again: a cancelled login that kept it bound would still
    // answer a redirect, telling the browser a dead login had finished.
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    let rebind = tokio::net::TcpListener::bind(("127.0.0.1", port)).await;
    assert!(rebind.is_ok(), "port {port} was not released on cancel");

    std::fs::remove_dir_all(&dir).ok();
}

// ── Pasting the callback back ───────────────────────────────────────────────
//
// The listener is only reachable from the machine the gateway runs on. On a server,
// a phone, or in a container the redirect lands on the operator's own loopback and
// dies there — but the address bar still holds the whole callback, so the console
// takes it as a paste. These tests cover that path, because it is the one that makes
// the feature usable on a deployment that is not a laptop.

/// POST a pasted callback URL to the submitted-callback endpoint.
async fn submit(state: &GatewayContext, id: &str, callback_url: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("POST")
        .uri(format!("/api/v1/subscriptions/login/{id}/callback"))
        .header("host", "127.0.0.1:8080")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "callback_url": callback_url }).to_string(),
        ))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[tokio::test]
async fn a_pasted_callback_finishes_a_login_the_browser_could_not_reach() {
    let dir = temp_root("pasted");
    let token = format!("tok-{}", nonce());
    let (platform, seen) = simulated_platform(token).await;
    let providers = manifest(&dir, "sim-loopback", &format!("{platform}/token"), "");
    let state = context(&dir, &providers);

    let started = start(&state, "sim-loopback").await;
    let id = started["login_id"].as_str().unwrap().to_owned();
    let authorize_url = started["authorize_url"].as_str().unwrap().to_owned();
    let redirect_uri = started["detail"]["redirect_uri"]
        .as_str()
        .unwrap()
        .to_owned();
    let state_param = authorize_url
        .split("state=")
        .nth(1)
        .and_then(|rest| rest.split('&').next())
        .unwrap()
        .to_owned();

    // What the operator's browser shows after signing in on a *different* machine:
    // the platform's redirect to their own loopback, which this process never saw.
    let pasted = format!("{redirect_uri}?code=PASTED&state={state_param}");
    let (status, body) = submit(&state, &id, &pasted).await;
    assert_eq!(status, StatusCode::OK, "submit failed: {body}");
    assert_eq!(body["status"], "received", "submit said: {body}");

    // The same completion the socket path uses: one exchange, then an account.
    let (status, authorized) = poll(&state, &id).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        authorized["status"], "authorized",
        "poll said: {authorized}"
    );
    assert_eq!(authorized["account"]["platform"], "sim-loopback");

    let exchanges = seen.lock().unwrap().clone();
    assert_eq!(exchanges.len(), 1, "the pasted code must be exchanged once");
    assert_eq!(exchanges[0]["code"], "PASTED");
    assert_eq!(exchanges[0]["redirect_uri"], redirect_uri.as_str());

    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn a_second_paste_does_not_replace_the_first_callback() {
    let dir = temp_root("paste-twice");
    let token = format!("tok-{}", nonce());
    let (platform, seen) = simulated_platform(token).await;
    let providers = manifest(&dir, "sim-loopback", &format!("{platform}/token"), "");
    let state = context(&dir, &providers);

    let started = start(&state, "sim-loopback").await;
    let id = started["login_id"].as_str().unwrap().to_owned();
    let authorize_url = started["authorize_url"].as_str().unwrap().to_owned();
    let redirect_uri = started["detail"]["redirect_uri"]
        .as_str()
        .unwrap()
        .to_owned();
    let state_param = authorize_url
        .split("state=")
        .nth(1)
        .and_then(|rest| rest.split('&').next())
        .unwrap()
        .to_owned();

    let first = format!("{redirect_uri}?code=FIRST&state={state_param}");
    let second = format!("{redirect_uri}?code=SECOND&state={state_param}");
    let (_, one) = submit(&state, &id, &first).await;
    assert_eq!(one["status"], "received");
    // The operator pastes again — an old tab, two clicks. The flow must keep the code
    // it already has: replacing it would present a grant the platform never issued
    // against the verifier this flow holds.
    let (status, two) = submit(&state, &id, &second).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        two["status"], "already_received",
        "a second paste must be reported as ignored, not as accepted: {two}"
    );

    let (_, authorized) = poll(&state, &id).await;
    assert_eq!(authorized["status"], "authorized", "{authorized}");
    let exchanges = seen.lock().unwrap().clone();
    assert_eq!(exchanges.len(), 1);
    assert_eq!(
        exchanges[0]["code"], "FIRST",
        "the first callback must win, not the second"
    );

    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn a_paste_without_a_query_is_refused() {
    let dir = temp_root("paste-bare");
    let token = format!("tok-{}", nonce());
    let (platform, _seen) = simulated_platform(token).await;
    let providers = manifest(&dir, "sim-loopback", &format!("{platform}/token"), "");
    let state = context(&dir, &providers);
    let started = start(&state, "sim-loopback").await;
    let id = started["login_id"].as_str().unwrap().to_owned();

    // The authorize page itself, not the post-login redirect. Accepting this would
    // leave the flow waiting for a callback that will never be exchanged.
    let (status, body) = submit(&state, &id, "http://127.0.0.1:51234/authorize").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "LOGIN_CALLBACK_URL_INVALID");

    // Not a URL at all.
    let (status, body) = submit(&state, &id, "   ").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "LOGIN_CALLBACK_INCOMPLETE");

    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn a_pasted_callback_for_another_login_is_refused() {
    let dir = temp_root("paste-state");
    let token = format!("tok-{}", nonce());
    let (platform, seen) = simulated_platform(token).await;
    let providers = manifest(&dir, "sim-loopback", &format!("{platform}/token"), "");
    let state = context(&dir, &providers);
    let started = start(&state, "sim-loopback").await;
    let id = started["login_id"].as_str().unwrap().to_owned();
    let redirect_uri = started["detail"]["redirect_uri"]
        .as_str()
        .unwrap()
        .to_owned();

    // Pasting must not be a way around the state check: someone else's callback is
    // still someone else's.
    let (status, body) = submit(
        &state,
        &id,
        &format!("{redirect_uri}?code=NOTMINE&state=someone-elses"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "received");

    let (_, refused) = poll(&state, &id).await;
    assert_eq!(refused["status"], "pending");
    assert!(
        refused["warning"]
            .as_str()
            .unwrap_or("")
            .contains("state did not match"),
        "the refusal must name the reason: {refused}"
    );
    assert!(
        seen.lock().unwrap().is_empty(),
        "a mismatched state must never reach the platform"
    );

    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn pasting_into_a_finished_login_is_refused() {
    let dir = temp_root("paste-expired");
    let token = format!("tok-{}", nonce());
    let (platform, _seen) = simulated_platform(token).await;
    let providers = manifest(&dir, "sim-loopback", &format!("{platform}/token"), "");
    let state = context(&dir, &providers);
    let started = start(&state, "sim-loopback").await;
    let id = started["login_id"].as_str().unwrap().to_owned();

    // Cancel first: the listener is gone, so "paste it again" would be a lie.
    let request = Request::builder()
        .method("DELETE")
        .uri(format!("/api/v1/subscriptions/login/{id}"))
        .header("host", "127.0.0.1:8080")
        .body(Body::empty())
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let (status, body) = submit(&state, &id, "http://127.0.0.1:1/authorize?code=x").await;
    assert_eq!(status, StatusCode::GONE, "{body}");
    assert_eq!(body["error"]["code"], "LOGIN_EXPIRED");

    std::fs::remove_dir_all(&dir).ok();
}
