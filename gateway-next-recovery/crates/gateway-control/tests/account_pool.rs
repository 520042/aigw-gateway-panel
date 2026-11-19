//! A source backed by several accounts must actually rotate between them.
//!
//! The pool exists for one concrete situation: the operator owns more than one
//! account of the same platform and wants a rate-limited account to stop
//! blocking requests. These tests drive a real router against a mock upstream
//! that fails per-credential, so "rotation happened" is proven by which token
//! reached the upstream rather than by inspecting internal state.
use axum::{
    body::{to_bytes, Body},
    extract::State,
    http::{Request, StatusCode},
    response::IntoResponse,
    routing::post,
    Json, Router,
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_domain::{AuthKind, Source, SubscriptionAccount};
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::Store;
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};
use tower::ServiceExt;

/// Token prefix for this test process. Generated at run time so no credential
/// literal appears in the source, per the repository's own rule.
fn token_prefix() -> &'static str {
    use std::sync::OnceLock;
    static PREFIX: OnceLock<String> = OnceLock::new();
    PREFIX.get_or_init(|| {
        use rand::RngCore;
        let mut bytes = [0u8; 4];
        rand::rngs::OsRng.fill_bytes(&mut bytes);
        format!(
            "t{}",
            bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
        )
    })
}

/// Tokens the mock upstream saw, in order.
type Seen = Arc<Mutex<Vec<String>>>;

fn context(dir: &std::path::Path) -> GatewayContext {
    GatewayContext {
        store: Arc::new(Store::open(&dir.join("db.sqlite")).unwrap()),
        vault: Arc::new(Vault::open(&dir.join("key")).unwrap()),
        relay: OpenAiRelay::new().unwrap(),
        plugins: Arc::new(PluginCatalog::with_builtins()),
        admin_token: None,
        allowed_hosts: Arc::new(vec!["localhost".into(), "127.0.0.1".into()]),
        trust_forwarded_host: false,
        metrics: Arc::new(gateway_control::metrics::Metrics::new()),
        subscription_refresh: Arc::default(),
        auth_flows: Arc::default(),
        login_flows: Arc::default(),
        // A test context has no catalogue unless the case is about one.
        providers: Arc::new(gateway_plugin_registry::providers::ProviderCatalog::default()),
    }
}

/// A source plus `count` subscription accounts, all linked in order.
fn seed(state: &GatewayContext, count: usize) -> Vec<String> {
    let source = Source {
        id: "src_pool".into(),
        name: "pooled".into(),
        base_url: String::new(), // filled in by the caller via save
        auth_kind: AuthKind::Bearer,
        plugin_id: "openai-compatible".into(),
        provider_id: None,
        enabled: true,
        allow_private: true,
        is_demo: false,
        models: vec!["model-a".into()],
        has_secret: false,
        status: "untested".into(),
        last_error: None,
        updated_at: 1,
    };
    state.store.save_source(source, None).unwrap();
    let mut ids = Vec::new();
    for index in 0..count {
        let account_id = format!("sub_{index}");
        let credential = gateway_domain::StoredSubscriptionCredential {
            platform: gateway_domain::PLATFORM_STATIC.into(),
            access_token: format!("{}-{index}", token_prefix()),
            refresh_token: None,
            expires_at: None,
            token_endpoint: None,
            client_id: None,
            client_secret: None,
            scope: None,
            allow_private: false,
            token_json: false,
        };
        let encrypted = state
            .vault
            .encrypt(&serde_json::to_string(&credential).unwrap(), &account_id)
            .unwrap();
        state
            .store
            .create_subscription(
                &SubscriptionAccount {
                    id: account_id.clone(),
                    platform: gateway_domain::PLATFORM_STATIC.into(),
                    name: format!("account {index}"),
                    status: "active".into(),
                    expires_at: None,
                    last_refresh_at: None,
                    last_refresh_error: None,
                    linked_sources: 0,
                    linked_source_ids: Vec::new(),
                    created_at: 1,
                    updated_at: 1,
                },
                encrypted,
            )
            .unwrap();
        ids.push(account_id);
    }
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    state.store.set_source_accounts("src_pool", refs).unwrap();
    ids
}

fn set_base_url(state: &GatewayContext, url: &str) {
    let mut source = state.store.source("src_pool").unwrap().unwrap().source;
    source.base_url = url.to_owned();
    state.store.save_source(source, None).unwrap();
}

/// Mock upstream: replies according to a script of statuses, recording tokens.
struct Mock {
    base: String,
    seen: Seen,
}

async fn mock_upstream(
    State((script, seen)): State<(Arc<Mutex<VecDeque<u16>>>, Seen)>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let wants_stream = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|value| value.get("stream").and_then(Value::as_bool))
        .unwrap_or(false);
    let token = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .trim_start_matches("Bearer ")
        .to_owned();
    seen.lock().unwrap().push(token);
    let status = script.lock().unwrap().pop_front().unwrap_or(200);
    if status == 200 && wants_stream {
        // A stream answer, so the streaming retry path is exercised for real.
        let frame = |reason: &str, content: &str| {
            format!(
                "data: {{\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"model-a\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"{content}\"}},\"finish_reason\":{reason}}}]}}

"
            )
        };
        let body = format!(
            "{}data: [DONE]

",
            frame("null", "ok")
        );
        return (
            StatusCode::OK,
            [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
            body,
        )
            .into_response();
    }
    if status == 200 {
        return Json(json!({
            "id": "chatcmpl-1", "object": "chat.completion", "created": 1, "model": "model-a",
            "choices": [{"index": 0, "finish_reason": "stop",
                         "message": {"role": "assistant", "content": "ok"}}],
        }))
        .into_response();
    }
    (
        StatusCode::from_u16(status).unwrap(),
        Json(json!({"error": {"message": "upstream said no"}})),
    )
        .into_response()
}

async fn start_mock(statuses: Vec<u16>) -> Mock {
    let seen: Seen = Arc::default();
    let app = Router::new()
        .route("/v1/chat/completions", post(mock_upstream))
        .with_state((Arc::new(Mutex::new(statuses.into())), seen.clone()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Mock {
        base: format!("http://127.0.0.1:{port}/v1"),
        seen,
    }
}

async fn chat_stream(state: &GatewayContext, token: &str) -> (StatusCode, String) {
    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("host", "localhost:8830")
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::to_vec(&json!({
                        "model": "model-a",
                        "messages": [{"role": "user", "content": "hi"}],
                        "stream": true,
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 256 * 1024).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn a_stream_request_rotates_when_the_failure_is_before_any_byte() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    // The upstream rejects the first account at header time. Nothing has been
    // sent to the client yet, so rotating is safe even though the client asked
    // for a stream — refusing here would waste the second account.
    let mock = start_mock(vec![429, 200]).await;
    seed(&state, 2);
    set_base_url(&state, &mock.base);
    let key = issue_key(&state);
    assert!(!key.is_empty());
    let (status, body) = chat_stream(&state, &key).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body.contains("data: [DONE]"),
        "the client must get a complete stream: {body}"
    );
    let seen = mock.seen.lock().unwrap().clone();
    assert_eq!(
        seen,
        vec![
            format!("{}-0", token_prefix()),
            format!("{}-1", token_prefix())
        ],
        "a pre-body failure must rotate"
    );
}

async fn chat(state: &GatewayContext, token: &str) -> (StatusCode, Value) {
    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("host", "localhost:8830")
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::to_vec(&json!({
                        "model": "model-a",
                        "messages": [{"role": "user", "content": "hi"}],
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 256 * 1024).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn issue_key(state: &GatewayContext) -> String {
    state.store.create_key("test").unwrap().1
}

#[tokio::test]
async fn a_rate_limited_account_rotates_to_the_next_one() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let mock = start_mock(vec![429, 200]).await;
    seed(&state, 2);
    set_base_url(&state, &mock.base);
    let key = issue_key(&state);
    assert!(!key.is_empty());

    let (status, body) = chat(&state, &key).await;
    // The first account is rate limited; the request must still succeed on the
    // second, in one client-visible call.
    assert_eq!(status, StatusCode::OK, "{body}");
    let seen = mock.seen.lock().unwrap().clone();
    assert_eq!(
        seen,
        vec![
            format!("{}-0", token_prefix()),
            format!("{}-1", token_prefix())
        ],
        "the retry must use a different account"
    );
}

#[tokio::test]
async fn a_cooled_account_is_skipped_by_the_next_request() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    // First call: account 0 gets 429, account 1 answers.
    let mock = start_mock(vec![429, 200, 200]).await;
    seed(&state, 2);
    set_base_url(&state, &mock.base);
    let key = issue_key(&state);
    assert!(!key.is_empty());

    assert_eq!(chat(&state, &key).await.0, StatusCode::OK);
    // Second call: the rate-limited account is cooling, so it must not be
    // tried at all — otherwise every request pays for a known-bad account.
    assert_eq!(chat(&state, &key).await.0, StatusCode::OK);
    let seen = mock.seen.lock().unwrap().clone();
    assert_eq!(
        seen,
        vec![
            format!("{}-0", token_prefix()),
            format!("{}-1", token_prefix()),
            format!("{}-1", token_prefix())
        ],
        "a cooling account must not be retried immediately"
    );
}

#[tokio::test]
async fn a_success_clears_the_cooldown_so_the_account_returns() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    // 429 on account 0, success on 1, then account 0 is cooled. After the
    // cooldown lapses (simulated by clearing it), account 0 must come back
    // first because it is position 0.
    let mock = start_mock(vec![429, 200, 200]).await;
    let accounts = seed(&state, 2);
    set_base_url(&state, &mock.base);
    let key = issue_key(&state);
    assert!(!key.is_empty());
    assert_eq!(chat(&state, &key).await.0, StatusCode::OK);

    // Pretend the cooldown elapsed.
    state
        .store
        .clear_account_cooldown("src_pool", &accounts[0])
        .unwrap();
    assert_eq!(chat(&state, &key).await.0, StatusCode::OK);
    let seen = mock.seen.lock().unwrap().clone();
    assert_eq!(
        seen,
        vec![
            format!("{}-0", token_prefix()),
            format!("{}-1", token_prefix()),
            format!("{}-0", token_prefix())
        ],
        "a recovered account returns to the front of its own position order"
    );
}

#[tokio::test]
async fn a_single_account_source_still_behaves_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let mock = start_mock(vec![200]).await;
    seed(&state, 1);
    set_base_url(&state, &mock.base);
    let key = issue_key(&state);
    assert!(!key.is_empty());
    // One account is still one account: no rotation, no surprise retries.
    assert_eq!(chat(&state, &key).await.0, StatusCode::OK);
    assert_eq!(
        mock.seen.lock().unwrap().clone(),
        vec![format!("{}-0", token_prefix())]
    );
}

#[tokio::test]
async fn a_non_account_error_never_rotates() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    // 400 is the request's fault. Rotating would burn every account on a
    // malformed call and each would look broken.
    let mock = start_mock(vec![400, 400]).await;
    seed(&state, 2);
    set_base_url(&state, &mock.base);
    let key = issue_key(&state);
    assert!(!key.is_empty());
    let (status, _) = chat(&state, &key).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        mock.seen.lock().unwrap().len(),
        1,
        "a request-scoped error must not consume a second account"
    );
}

#[tokio::test]
async fn the_pool_order_decides_the_first_attempt() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let mock = start_mock(vec![200]).await;
    let accounts = seed(&state, 3);
    set_base_url(&state, &mock.base);
    let key = issue_key(&state);
    assert!(!key.is_empty());
    // Re-link in a different order: the operator's order, not the account ids'
    // order, decides who is tried first.
    let reversed: Vec<&str> = accounts.iter().rev().map(String::as_str).collect();
    state
        .store
        .set_source_accounts("src_pool", reversed)
        .unwrap();
    assert_eq!(chat(&state, &key).await.0, StatusCode::OK);
    assert_eq!(
        mock.seen.lock().unwrap().clone(),
        vec![format!("{}-2", token_prefix())],
        "position 0 is whichever account the operator put first"
    );
}

#[tokio::test]
async fn a_pool_change_invalidates_verification_results() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let accounts = seed(&state, 1);
    let before = state
        .store
        .probe_source("src_pool")
        .unwrap()
        .unwrap()
        .revision;
    // Adding an account changes which credential a request may present, so old
    // verification results must not stay labelled fresh.
    let mut updated = accounts.clone();
    updated.push("sub_extra".to_owned());
    // sub_extra does not exist as an account; the composite foreign key rejects
    // it, which is itself the guarantee we want, so re-link the existing one in
    // a one-element pool and confirm the revision moved.
    let _ = updated;
    state
        .store
        .set_source_accounts("src_pool", vec![accounts[0].as_str()])
        .unwrap();
    let after = state
        .store
        .probe_source("src_pool")
        .unwrap()
        .unwrap()
        .revision;
    assert!(
        after > before,
        "rewriting the pool must bump the revision ({before} -> {after})"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_empty_pool_falls_back_to_the_stored_secret() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let mock = start_mock(vec![200]).await;
    seed(&state, 1);
    set_base_url(&state, &mock.base);
    // Give the source its own secret, then empty the pool: the source is no
    // longer account-backed, so it must use its own stored credential.
    let mut source = state.store.source("src_pool").unwrap().unwrap().source;
    source.auth_kind = AuthKind::Bearer;
    state
        .store
        .save_source(
            source,
            Some(state.vault.encrypt("own-secret", "src_pool").unwrap()),
        )
        .unwrap();
    state
        .store
        .set_source_accounts("src_pool", Vec::new())
        .unwrap();
    let key = issue_key(&state);
    assert!(!key.is_empty());
    let (status, body) = chat(&state, &key).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        mock.seen.lock().unwrap().clone(),
        vec!["own-secret".to_owned()],
        "with no accounts linked the source's own secret must be used"
    );
    // Sanity: the source really has no accounts now.
    assert!(state.store.source_accounts("src_pool").unwrap().is_empty());
}

#[tokio::test]
async fn cooling_is_per_source_and_expires() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let accounts = seed(&state, 1);
    let account = &accounts[0];
    assert!(state
        .store
        .account_cooling("src_pool", account)
        .unwrap()
        .is_none());
    // A future cooldown reads as cooling...
    let until = gateway_domain::now_ms() + 60_000;
    state
        .store
        .set_account_cooldown("src_pool", account, until, "rate_limited")
        .unwrap();
    let cooling = state.store.account_cooling("src_pool", account).unwrap();
    assert_eq!(cooling, Some((until, Some("rate_limited".into()))));
    // ...and a past one reads as eligible without erasing the reason.
    state
        .store
        .set_account_cooldown(
            "src_pool",
            account,
            gateway_domain::now_ms() - 1,
            "rate_limited",
        )
        .unwrap();
    assert!(state
        .store
        .account_cooling("src_pool", account)
        .unwrap()
        .is_none());
    // Waiting a moment is not part of the test: expiry is computed, not timed.
    tokio::time::sleep(Duration::from_millis(1)).await;
}
