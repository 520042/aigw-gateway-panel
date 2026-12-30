//! A group member's fast-mode preference (magpie Group.Fast / Group.Ultra).
//!
//! The save, list and plan endpoints carry a `tiers` list; the request path
//! writes the member's tier into the body's `service_tier` (priority for
//! `fast`, ultrafast for `ultrafast`) and sends no field for a standard
//! member. Pinned through the real router and a local mock upstream that
//! records the bodies it receives.
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_domain::{ProviderConnection, ProviderConnectionModel};
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::Store;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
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

/// A local upstream that records the JSON body of every chat call.
async fn mock_upstream() -> (String, Arc<Mutex<Vec<Value>>>) {
    use axum::{response::IntoResponse, routing::post, Json, Router};
    let seen: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let recorder = Arc::clone(&seen);
    let app = Router::new().route(
        "/v1/chat/completions",
        post(move |body: Json<Value>| {
            let seen = Arc::clone(&recorder);
            async move {
                seen.lock().unwrap().push(body.0);
                Json(json!({
                    "id": "chatcmpl-test", "object": "chat.completion", "created": 0,
                    "model": "m",
                    "choices": [{"index": 0,
                        "message": {"role": "assistant", "content": "ok"},
                        "finish_reason": "stop"}],
                    "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
                }))
                .into_response()
            }
        }),
    );
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (base, seen)
}

fn seed_at(state: &GatewayContext, id: &str, base_url: &str) -> String {
    let connection_id = format!("pc_{id}");
    let now = 1;
    state
        .store
        .create_provider_connection(
            &ProviderConnection {
                id: connection_id.clone(),
                provider_id: format!("prov-{id}"),
                display_name: id.to_owned(),
                site: None,
                implementation_kind: "first_party".into(),
                implementation_id: Some("openai-compatible".into()),
                package_name: None,
                package_version: None,
                package_sha256: None,
                execution_fingerprint: None,
                base_url: Some(base_url.to_owned()),
                allow_private: true,
                auth_kind: "none".into(),
                credential_ref: None,
                capabilities: vec!["chat".into(), "models".into()],
                enabled: true,
                status: "ready".into(),
                last_error: None,
                revision: 1,
                created_at: now,
                updated_at: now,
                checkin_enabled: true,
            },
            None,
        )
        .unwrap();
    state
        .store
        .replace_provider_connection_models(
            &connection_id,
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
                fetched_at: Some(now),
                first_seen_at: now,
                last_seen_at: now,
            }],
        )
        .unwrap();
    connection_id
}

async fn send(
    state: &GatewayContext,
    method: &str,
    uri: &str,
    body: Value,
) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "localhost")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// Same as `send`, plus a client key: the `/v1/*` client entries require one
/// once any key exists, and the Anthropic entry is only reachable there.
async fn send_keyed(
    state: &GatewayContext,
    key: &str,
    method: &str,
    uri: &str,
    body: Value,
) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "localhost")
        .header("authorization", format!("Bearer {key}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn a_group_member_tier_reaches_the_wire_and_survives_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (base, bodies) = mock_upstream().await;
    seed_at(&state, "a", &base);

    // Save: member `m` on pc_a is Fast; the group names no strategy.
    let (status, saved) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({
            "name": "mine",
            "members": [{"source_id": "pc_a", "model": "m"}],
            "tiers": [{"source_id": "pc_a", "model": "m", "tier": "fast"}],
            "strategy": "order"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    assert_eq!(
        saved["tiers"],
        json!([{"source_id": "pc_a", "model": "m", "tier": "fast"}])
    );

    // List and plan report the same set.
    let (status, listed) = send(&state, "GET", "/api/v1/groups", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let mine = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == "mine")
        .unwrap()
        .clone();
    assert_eq!(
        mine["tiers"],
        json!([{"source_id": "pc_a", "model": "m", "tier": "fast"}])
    );
    let (status, plan) = send(&state, "GET", "/api/v1/groups/mine/plan", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        plan["tiers"],
        json!([{"source_id": "pc_a", "model": "m", "tier": "fast"}])
    );

    // Request path: the upstream sees `service_tier: priority` for a Fast member.
    let (status, answer) = send(
        &state,
        "POST",
        "/api/v1/chat/completions",
        json!({"model": "mine", "messages": [{"role": "user", "content": "hi"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    {
        let seen = bodies.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0]["service_tier"], "priority");
    }

    // Ultrafast member → service_tier ultrafast.
    let (status, _) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({
            "name": "mine",
            "members": [{"source_id": "pc_a", "model": "m"}],
            "tiers": [{"source_id": "pc_a", "model": "m", "tier": "ultrafast"}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, answer) = send(
        &state,
        "POST",
        "/api/v1/chat/completions",
        json!({"model": "mine", "messages": [{"role": "user", "content": "hi"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(bodies.lock().unwrap().last().unwrap()["service_tier"], "ultrafast");

    // Standard clears the tier; the next request sends no field at all.
    let (status, saved) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({
            "name": "mine",
            "members": [{"source_id": "pc_a", "model": "m"}],
            "tiers": [{"source_id": "pc_a", "model": "m", "tier": "standard"}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(saved["tiers"], json!([]));
    let (status, answer) = send(
        &state,
        "POST",
        "/api/v1/chat/completions",
        json!({"model": "mine", "messages": [{"role": "user", "content": "hi"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(bodies.lock().unwrap().last().unwrap().get("service_tier").is_none());
}

#[tokio::test]
async fn a_bad_tier_or_a_non_member_is_refused_and_an_omitted_tier_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (base, _) = mock_upstream().await;
    seed_at(&state, "a", &base);

    let (status, body) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({
            "name": "mine",
            "members": [{"source_id": "pc_a", "model": "m"}],
            "tiers": [{"source_id": "pc_a", "model": "m", "tier": "turbo"}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "INVALID_GROUP_TIER");

    let (status, body) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({
            "name": "mine",
            "members": [{"source_id": "pc_a", "model": "m"}],
            "tiers": [{"source_id": "pc_a", "model": "other", "tier": "fast"}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "INVALID_GROUP_TIER");

    // With a tier set, a later save that omits `tiers` keeps it.
    let (status, _) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({
            "name": "mine",
            "members": [{"source_id": "pc_a", "model": "m"}],
            "tiers": [{"source_id": "pc_a", "model": "m", "tier": "fast"}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, saved) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name": "mine", "members": [{"source_id": "pc_a", "model": "m"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(
        saved["tiers"],
        json!([{"source_id": "pc_a", "model": "m", "tier": "fast"}])
    );
}

/// A group's tier belongs to the request that resolved that group.
///
/// Three entries run at the same time: the group name (`mine`, whose member is
/// Fast), an explicit `m@pc_a` on the Chat entry, and the same explicit target
/// on the Anthropic entry. Only the group request may carry `service_tier`; if
/// the group identity were kept outside the request, the explicit calls would
/// pick it up and be sent at the group's fast tier.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_group_tier_never_leaks_into_a_concurrent_explicit_request() {
    const ROUNDS: usize = 12;
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (base, bodies) = mock_upstream().await;
    seed_at(&state, "a", &base);
    let key = state.store.create_key("tiers").unwrap().1;

    let (status, saved) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({
            "name": "mine",
            "members": [{"source_id": "pc_a", "model": "m"}],
            "tiers": [{"source_id": "pc_a", "model": "m", "tier": "fast"}],
            "strategy": "order"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");

    for round in 0..ROUNDS {
        let through_the_group = send_keyed(
            &state,
            &key,
            "POST",
            "/v1/chat/completions",
            json!({"model": "mine", "messages": [{"role": "user", "content": "hi"}]}),
        );
        let explicit_chat = send_keyed(
            &state,
            &key,
            "POST",
            "/v1/chat/completions",
            json!({"model": "m@pc_a", "messages": [{"role": "user", "content": "hi"}]}),
        );
        let explicit_messages = send_keyed(
            &state,
            &key,
            "POST",
            "/v1/messages",
            json!({
                "model": "m@pc_a",
                "max_tokens": 16,
                "messages": [{"role": "user", "content": "hi"}]
            }),
        );
        let (group, chat, messages) =
            tokio::join!(through_the_group, explicit_chat, explicit_messages);
        assert_eq!(group.0, StatusCode::OK, "round {round}: {}", group.1);
        assert_eq!(chat.0, StatusCode::OK, "round {round}: {}", chat.1);
        assert_eq!(messages.0, StatusCode::OK, "round {round}: {}", messages.1);
    }

    let seen = bodies.lock().unwrap();
    assert_eq!(seen.len(), ROUNDS * 3);
    let tiered: Vec<&Value> = seen
        .iter()
        .filter(|body| body.get("service_tier").is_some())
        .collect();
    // Exactly one of each round's three calls went through the group.
    assert_eq!(tiered.len(), ROUNDS);
    for body in tiered {
        assert_eq!(body["service_tier"], "priority");
    }
}
