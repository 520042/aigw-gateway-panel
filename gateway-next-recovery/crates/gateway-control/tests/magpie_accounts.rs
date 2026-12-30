//! `GET /v1/magpie/accounts` and exact account pins on all three public entries.
//!
//! Advertised pins are identifiers, not credentials. A pinned call may only
//! reach the selected connection, even if another connection could serve it.
use axum::{
    body::{to_bytes, Body},
    http::{header::AUTHORIZATION, HeaderMap, Method, Request, StatusCode, Uri},
    response::IntoResponse,
    Json, Router,
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_domain::{new_id, ProviderConnection, ProviderConnectionModel, SubscriptionAccount};
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::Store;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::{net::TcpListener, task::JoinHandle};
use tower::ServiceExt;

fn context(dir: &std::path::Path) -> GatewayContext {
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
        providers: Arc::new(gateway_plugin_registry::providers::ProviderCatalog::default()),
        allowances: Arc::default(),
        routing_cursors: Arc::default(),
        progress: Arc::default(),
        otlp: None,
    }
}

fn connection(
    id: &str,
    provider: &str,
    auth_kind: &str,
    credential_ref: Option<&str>,
) -> ProviderConnection {
    ProviderConnection {
        id: id.into(),
        provider_id: provider.into(),
        display_name: id.into(),
        site: None,
        implementation_kind: "first_party".into(),
        implementation_id: Some("openai-compatible".into()),
        package_name: None,
        package_version: None,
        package_sha256: None,
        execution_fingerprint: None,
        base_url: None,
        allow_private: false,
        auth_kind: auth_kind.into(),
        credential_ref: credential_ref.map(str::to_owned),
        capabilities: vec!["chat".into(), "models".into()],
        enabled: true,
        status: "ready".into(),
        last_error: None,
        revision: 1,
        created_at: 1,
        updated_at: 1,
        checkin_enabled: true,
    }
}

fn seed_subscription(state: &GatewayContext, id: &str, label: &str, token: &str) {
    let credential = json!({"platform": "demo", "access_token": token}).to_string();
    state
        .store
        .create_subscription(
            &SubscriptionAccount {
                id: id.into(),
                platform: "demo".into(),
                name: label.into(),
                status: "active".into(),
                expires_at: None,
                last_refresh_at: None,
                last_refresh_error: None,
                linked_sources: 0,
                linked_source_ids: vec![],
                created_at: 1,
                updated_at: 1,
            },
            state.vault.encrypt(&credential, id).unwrap(),
        )
        .unwrap();
}

fn seed_connection(state: &GatewayContext, connection: &ProviderConnection, key: Option<&str>) {
    let encrypted = key.map(|key| state.vault.encrypt(key, &connection.id).unwrap());
    state
        .store
        .create_provider_connection(connection, encrypted.as_deref())
        .unwrap();
    seed_model(state, &connection.id);
}

fn seed_model(state: &GatewayContext, id: &str) {
    state
        .store
        .replace_provider_connection_models(
            id,
            &[ProviderConnectionModel {
                model: "m".into(),
                display_name: None,
                owned_by: None,
                context_window: None,
                max_output_tokens: None,
                modalities: vec!["text".into()],
                reasoning: false,
                free: false,
                rate: 0.0,
                cost: None,
                status: "available".into(),
                fetched_at: Some(1),
                first_seen_at: 1,
                last_seen_at: 1,
            }],
        )
        .unwrap();
}

async fn list_accounts(state: &GatewayContext) -> Value {
    let (status, body) =
        send_with_pins(state, "GET", "/v1/magpie/accounts", None, None, None).await;
    assert_eq!(status, StatusCode::OK);
    body
}

async fn send_with_pins(
    state: &GatewayContext,
    method: &str,
    uri: &str,
    body: Option<Value>,
    magpie: Option<&str>,
    legacy: Option<&str>,
) -> (StatusCode, Value) {
    let key = state.store.create_key("accounts-test").unwrap().1;
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "localhost")
        .header("authorization", format!("Bearer {key}"));
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    if let Some(pin) = magpie {
        builder = builder.header("x-magpie-account", pin);
    }
    if let Some(pin) = legacy {
        builder = builder.header("x-gateway-account", pin);
    }
    let response = router(state.clone())
        .oneshot(
            builder
                .body(Body::from(
                    body.map(|value| value.to_string()).unwrap_or_default(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn the_list_names_accounts_keys_and_the_anonymous_lane_without_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let token = new_id("loopback-token-");
    let key = new_id("loopback-key-");
    let key_upstream = MockUpstream::start(StatusCode::OK, Some(&key)).await;
    let anonymous_upstream = MockUpstream::start(StatusCode::OK, None).await;
    let account_upstream = MockUpstream::start(StatusCode::OK, Some(&token)).await;
    seed_subscription(&state, "acct_main", "Main account", &token);
    seed_connection(
        &state,
        &account_upstream.connection("pc_account", "oauth", Some("acct_main")),
        None,
    );
    seed_connection(
        &state,
        &key_upstream.connection("pc_key", "api_key", None),
        Some(&key),
    );
    seed_connection(
        &state,
        &anonymous_upstream.connection("pc_none", "none", None),
        None,
    );
    let body = list_accounts(&state).await;
    let accounts = body["accounts"].as_array().unwrap();
    assert_eq!(accounts.len(), 3);
    // The subscription account is listed as an account, with magpie's pin form.
    let account = listed_account(&body, "acct_main");
    assert_eq!(account["kind"], "account");
    assert_eq!(account["pin"], "demo/acct_main");
    assert_eq!(account["label"], "Main account");
    assert_eq!(account["on"], true);
    // A connection with its own credential is a key, named by its id.
    let listed_key = listed_account(&body, "pc_key");
    assert_eq!(listed_key["kind"], "key");
    assert_eq!(listed_key["pin"], "demo/pc_key");
    // The anonymous lane is listed and needs no credential.
    assert_eq!(listed_account(&body, "pc_none")["kind"], "none");
    let text = body.to_string();
    assert!(
        !text.contains(key.as_str()),
        "inventory exposed the direct key"
    );
    assert!(
        !text.contains(token.as_str()),
        "inventory exposed the account token"
    );
}

#[tokio::test]
async fn a_pin_copied_from_the_list_is_accepted() {
    let pair = AccountPair::start(StatusCode::OK, true).await;
    let list = list_accounts(&pair.state).await;
    let pin = listed_account(&list, "acct_a")["pin"].as_str().unwrap();
    let (status, body) = Entry::Chat
        .call(&pair.state, "m@pc_a", None, Some(pin))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    pair.a.assert_calls(1, "legacy pin, connection A");
    pair.b.assert_calls(0, "legacy pin, connection B");
}

#[tokio::test]
async fn a_pin_naming_another_provider_is_still_refused() {
    let pair = AccountPair::start(StatusCode::OK, true).await;
    let (status, body) = Entry::Chat
        .call(&pair.state, "m@pc_a", None, Some("someoneelse/acct_a"))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "ACCOUNT_PIN_UNAVAILABLE", "{body}");
    pair.a.assert_calls(0, "foreign legacy pin, connection A");
    pair.b.assert_calls(0, "foreign legacy pin, connection B");
}

fn listed_account<'a>(body: &'a Value, id: &str) -> &'a Value {
    body["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == id)
        .unwrap_or_else(|| panic!("missing advertised account {id}"))
}

struct MockUpstream {
    base_url: String,
    // Count every hit, including any request with the wrong route or credential.
    // Keep only the result of the check, never credentials or request headers.
    calls: Arc<Mutex<Vec<bool>>>,
    task: JoinHandle<()>,
}

impl MockUpstream {
    async fn start(status: StatusCode, credential: Option<&str>) -> Self {
        let calls: Arc<Mutex<Vec<bool>>> = Arc::default();
        let recorded = calls.clone();
        let expected_auth = credential.map(|value| format!("Bearer {value}"));
        let app = Router::new().fallback(move |method: Method, uri: Uri, headers: HeaderMap| {
            let recorded = recorded.clone();
            let expected_auth = expected_auth.clone();
            async move {
                let auth_matches = match expected_auth.as_deref() {
                    Some(expected) => {
                        headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()) == Some(expected)
                    }
                    None => !headers.contains_key(AUTHORIZATION),
                };
                let valid =
                    method == Method::POST && uri.path() == "/v1/chat/completions" && auth_matches;
                recorded.lock().unwrap().push(valid);
                if !valid {
                    return (StatusCode::BAD_REQUEST, "unexpected route or credential")
                        .into_response();
                }
                if status != StatusCode::OK {
                    return (
                        status,
                        Json(json!({"error": {"message": "loopback refusal"}})),
                    )
                        .into_response();
                }
                Json(json!({
                    "id": "chatcmpl-loopback",
                    "object": "chat.completion",
                    "model": "m",
                    "choices": [{
                        "index": 0,
                        "message": {"role": "assistant", "content": "loopback response"},
                        "finish_reason": "stop"
                    }],
                    "usage": {"prompt_tokens": 2, "completion_tokens": 1, "total_tokens": 3}
                }))
                .into_response()
            }
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self {
            base_url,
            calls,
            task,
        }
    }

    fn connection(&self, id: &str, auth: &str, account: Option<&str>) -> ProviderConnection {
        let mut connection = connection(id, "demo", auth, account);
        connection.base_url = Some(self.base_url.clone());
        connection.allow_private = true;
        connection
    }

    fn assert_calls(&self, expected: usize, case: &str) {
        let calls = self.calls.lock().unwrap();
        assert_eq!(calls.len(), expected, "{case}: upstream calls");
        assert!(
            calls.iter().all(|&valid| valid),
            "{case}: wrong upstream route or credential"
        );
    }
}

impl Drop for MockUpstream {
    fn drop(&mut self) {
        self.task.abort();
    }
}

const PIN_A: &str = "demo/acct_a";
const PIN_B: &str = "demo/acct_b";
const GROUP_MODEL: &str = "group/pin-fallback";

struct AccountPair {
    state: GatewayContext,
    a: MockUpstream,
    b: MockUpstream,
    _dir: tempfile::TempDir,
}

impl AccountPair {
    async fn start(a_status: StatusCode, a_enabled: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let state = context(dir.path());
        let token_a = new_id("loopback-a-");
        let token_b = new_id("loopback-b-");
        let a = MockUpstream::start(a_status, Some(&token_a)).await;
        let b = MockUpstream::start(StatusCode::OK, Some(&token_b)).await;
        seed_subscription(&state, "acct_a", "Account A", &token_a);
        seed_subscription(&state, "acct_b", "Account B", &token_b);
        let mut conn_a = a.connection("pc_a", "oauth", Some("acct_a"));
        conn_a.enabled = a_enabled;
        if !a_enabled {
            conn_a.status = "disabled".into();
        }
        seed_connection(&state, &conn_a, None);
        seed_connection(&state, &b.connection("pc_b", "oauth", Some("acct_b")), None);
        Self {
            state,
            a,
            b,
            _dir: dir,
        }
    }

    fn group(&self, connection_order: [&str; 2]) {
        self.state
            .store
            .save_route_group(
                "pin-fallback",
                None,
                Some("order"),
                &connection_order.map(|id| (id.into(), "m".into(), 1)),
                1,
            )
            .unwrap();
    }
}

#[derive(Clone, Copy, Debug)]
enum Entry {
    Chat,
    Messages,
    Responses,
}

impl Entry {
    const ALL: [Self; 3] = [Self::Chat, Self::Messages, Self::Responses];

    async fn call(
        self,
        state: &GatewayContext,
        model: &str,
        magpie: Option<&str>,
        legacy: Option<&str>,
    ) -> (StatusCode, Value) {
        let messages = json!([{"role": "user", "content": "hi"}]);
        let (uri, body) = match self {
            Self::Chat => (
                "/v1/chat/completions",
                json!({"model": model, "messages": messages}),
            ),
            Self::Messages => (
                "/v1/messages",
                json!({"model": model, "messages": messages, "max_tokens": 16}),
            ),
            Self::Responses => ("/v1/responses", json!({"model": model, "input": "hi"})),
        };
        send_with_pins(state, "POST", uri, Some(body), magpie, legacy).await
    }
}

#[tokio::test]
async fn magpie_pin_selects_a_for_duplicate_bare_models_and_groups() {
    let pair = AccountPair::start(StatusCode::OK, true).await;
    // B would be tried first without the pin.
    pair.group(["pc_b", "pc_a"]);
    let mut expected_a = 0;
    for entry in Entry::ALL {
        let (status, body) = entry.call(&pair.state, "m", None, None).await;
        assert_eq!(
            status,
            StatusCode::CONFLICT,
            "{entry:?}, unpinned duplicate: {body}"
        );
        assert_eq!(
            body["error"]["code"], "AMBIGUOUS_MODEL",
            "{entry:?}: {body}"
        );
        pair.a
            .assert_calls(expected_a, "unpinned duplicate, connection A");
        pair.b.assert_calls(0, "unpinned duplicate, connection B");

        for model in ["m", GROUP_MODEL] {
            let case = format!("{entry:?} {model}");
            let (status, body) = entry.call(&pair.state, model, Some(PIN_A), None).await;
            assert_eq!(status, StatusCode::OK, "{case}: {body}");
            expected_a += 1;
            pair.a.assert_calls(expected_a, &case);
            pair.b.assert_calls(0, &case);
        }
    }
}

#[tokio::test]
async fn unavailable_pinned_connection_never_falls_back_for_bare_models_or_groups() {
    let pair = AccountPair::start(StatusCode::OK, false).await;
    pair.group(["pc_a", "pc_b"]);
    for entry in Entry::ALL {
        for model in ["m", GROUP_MODEL] {
            let case = format!("{entry:?} {model}, disabled A");
            let (status, body) = entry.call(&pair.state, model, Some(PIN_A), None).await;
            assert_eq!(status, StatusCode::CONFLICT, "{case}: {body}");
            assert_eq!(
                body["error"]["code"], "ACCOUNT_PIN_UNAVAILABLE",
                "{case}: {body}"
            );
            pair.a.assert_calls(0, &case);
            pair.b.assert_calls(0, &case);
        }
    }

    // The exact same requests without the pin succeed, proving B is eligible.
    let mut expected_b = 0;
    for entry in Entry::ALL {
        for model in ["m", GROUP_MODEL] {
            let case = format!("{entry:?} {model}, unpinned control");
            let (status, body) = entry.call(&pair.state, model, None, None).await;
            assert_eq!(status, StatusCode::OK, "{case}: {body}");
            expected_b += 1;
            pair.b.assert_calls(expected_b, &case);
        }
    }
}

#[tokio::test]
async fn rate_limited_or_unavailable_upstream_never_fails_over_to_another_account() {
    for entry in Entry::ALL {
        for upstream_status in [
            StatusCode::TOO_MANY_REQUESTS,
            StatusCode::SERVICE_UNAVAILABLE,
        ] {
            // Fresh routing state per request: a previous 429/503 may cool down A.
            let pair = AccountPair::start(upstream_status, true).await;
            pair.group(["pc_a", "pc_b"]);
            let case = format!("{entry:?} group, A returned {upstream_status}");
            let (status, body) = entry
                .call(&pair.state, GROUP_MODEL, Some(PIN_A), None)
                .await;
            pair.a.assert_calls(1, &case);
            pair.b.assert_calls(0, &case);
            assert!(
                status.is_client_error() || status.is_server_error(),
                "{case}: {status} {body}"
            );

            let (status, body) = entry.call(&pair.state, GROUP_MODEL, None, None).await;
            assert_eq!(status, StatusCode::OK, "{case}, unpinned control: {body}");
            pair.b.assert_calls(1, &case);
        }
    }
}

#[tokio::test]
async fn account_headers_agree_or_are_rejected_without_sending_upstream() {
    let pair = AccountPair::start(StatusCode::OK, true).await;
    for (previous_a, entry) in Entry::ALL.into_iter().enumerate() {
        let case = format!("{entry:?}");
        for (magpie, legacy, code) in [
            (Some(PIN_A), Some(PIN_B), "ACCOUNT_PIN_CONFLICT"),
            (Some("demo/"), None, "INVALID_ACCOUNT_PIN"),
        ] {
            let (status, body) = entry.call(&pair.state, "m", magpie, legacy).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{case} {code}: {body}");
            assert_eq!(body["error"]["code"], code, "{case}: {body}");
            pair.a.assert_calls(previous_a, &case);
            pair.b.assert_calls(0, &case);
        }

        let (status, body) = entry.call(&pair.state, "m", Some(PIN_A), Some(PIN_A)).await;
        assert_eq!(status, StatusCode::OK, "{case} matching headers: {body}");
        pair.a.assert_calls(previous_a + 1, &case);
        pair.b.assert_calls(0, &case);
    }
}

#[tokio::test]
async fn magpie_pin_cannot_replace_the_account_of_an_explicit_target() {
    let pair = AccountPair::start(StatusCode::OK, true).await;
    for entry in Entry::ALL {
        let case = format!("{entry:?} m@pc_b with pin for A");
        let (status, body) = entry.call(&pair.state, "m@pc_b", Some(PIN_A), None).await;
        assert!(status.is_client_error(), "{case}: {status} {body}");
        pair.a.assert_calls(0, &case);
        pair.b.assert_calls(0, &case);
    }
}

#[tokio::test]
async fn advertised_direct_key_and_anonymous_pins_select_their_own_connections() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let key = new_id("loopback-key-");
    let keyed = MockUpstream::start(StatusCode::OK, Some(&key)).await;
    let anonymous = MockUpstream::start(StatusCode::OK, None).await;
    seed_connection(
        &state,
        &keyed.connection("pc_key", "api_key", None),
        Some(&key),
    );
    seed_connection(&state, &anonymous.connection("pc_none", "none", None), None);
    let list = list_accounts(&state).await;
    let key_pin = listed_account(&list, "pc_key")["pin"].as_str().unwrap();
    let no_auth_pin = listed_account(&list, "pc_none")["pin"].as_str().unwrap();

    for (previous, entry) in Entry::ALL.into_iter().enumerate() {
        let case = format!("{entry:?}");
        let (status, body) = entry.call(&state, "m", Some(key_pin), None).await;
        assert_eq!(status, StatusCode::OK, "{case} direct key: {body}");
        keyed.assert_calls(previous + 1, &case);
        anonymous.assert_calls(previous, &case);

        let (status, body) = entry.call(&state, "m", Some(no_auth_pin), None).await;
        assert_eq!(status, StatusCode::OK, "{case} anonymous: {body}");
        keyed.assert_calls(previous + 1, &case);
        anonymous.assert_calls(previous + 1, &case);
    }
}
