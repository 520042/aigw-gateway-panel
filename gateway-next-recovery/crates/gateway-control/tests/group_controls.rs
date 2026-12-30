//! Group controls beyond ordering: a manual pick, turn rules, account and key
//! binding, and conversation affinity.
//!
//! These decide which member a call reaches, so every one is pinned through the
//! real router and (where a call is involved) a local mock upstream — never a
//! real platform.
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
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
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

/// A local upstream that answers every chat call and counts them.
async fn mock_upstream() -> (String, Arc<AtomicUsize>) {
    use axum::{response::IntoResponse, routing::post, Json, Router};
    let calls = Arc::new(AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let counter = Arc::clone(&calls);
    let app = Router::new().route(
        "/v1/chat/completions",
        post(move || {
            let counter = Arc::clone(&counter);
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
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
    (base, calls)
}

/// One enabled, credential-free connection pointing at a given upstream.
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

async fn send(state: &GatewayContext, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
    send_with(state, method, uri, body, &[]).await
}

async fn send_with(
    state: &GatewayContext,
    method: &str,
    uri: &str,
    body: Value,
    headers: &[(&str, &str)],
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "localhost")
        .header("content-type", "application/json");
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let request = builder.body(Body::from(body.to_string())).unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn planned_sources(body: &Value) -> Vec<String> {
    body["members"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row["source_id"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// The ids `/v1/models` advertises to a client key.
async fn list_models(state: &GatewayContext, token: &str) -> Vec<String> {
    let request = Request::builder()
        .method("GET")
        .uri("/v1/models")
        .header("host", "localhost")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    body["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["id"].as_str().map(str::to_owned))
        .collect()
}

async fn save_group(state: &GatewayContext, body: Value) -> (StatusCode, Value) {
    send(state, "PUT", "/api/v1/groups", body).await
}

async fn chat(state: &GatewayContext, session: Option<&str>) -> (StatusCode, Value) {
    let mut headers = Vec::new();
    if let Some(session) = session {
        headers.push(("x-gateway-session", session));
    }
    send_with(
        state,
        "POST",
        "/api/v1/chat/completions",
        json!({"model":"mine","messages":[{"role":"user","content":"hello"}]}),
        &headers,
    )
    .await
}

/// A manual group sends every request to the member it names; without a pick it
/// cannot be saved, and a pick outside the member list is refused.
#[tokio::test]
async fn a_manual_group_pins_one_member_and_requires_a_pick() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (base_a, a) = mock_upstream().await;
    let (base_b, b) = mock_upstream().await;
    seed_at(&state, "a", &base_a);
    seed_at(&state, "b", &base_b);
    let (status, saved) = save_group(
        &state,
        json!({"name":"mine","members":[
            {"source_id":"pc_a","model":"m"},
            {"source_id":"pc_b","model":"m"}
        ],"strategy":"manual","picked":{"source_id":"pc_a","model":"m"}}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    assert_eq!(saved["picked"]["source_id"], "pc_a");
    let (status, plan) = send(&state, "GET", "/api/v1/groups/mine/plan", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    assert_eq!(planned_sources(&plan), vec!["pc_a"], "{plan}");
    let (status, answer) = chat(&state, None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(a.load(Ordering::SeqCst), 1);
    assert_eq!(b.load(Ordering::SeqCst), 0, "the other member must not run");

    // No pick: the group would spend every request on an unknown member.
    let (status, error) = save_group(
        &state,
        json!({"name":"other","members":[{"source_id":"pc_a","model":"m"}],
               "strategy":"manual"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["error"]["code"], "GROUP_PICKED_REQUIRED", "{error}");
    // A pick that is not one of its members is refused too.
    let (status, error) = save_group(
        &state,
        json!({"name":"mine","members":[{"source_id":"pc_b","model":"m"}],
               "strategy":"manual","picked":{"source_id":"pc_a","model":"m"}}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["error"]["code"], "GROUP_PICKED_MISSING", "{error}");
}

/// Rules put chosen members first when the turn matches their conditions; the
/// preview accepts the same facts a real call would supply.
#[tokio::test]
async fn rules_order_a_matching_turn_and_validate_their_conditions() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    for id in ["a", "b", "c"] {
        let (base, _) = mock_upstream().await;
        seed_at(&state, id, &base);
    }
    let (status, saved) = save_group(
        &state,
        json!({"name":"mine","members":[
            {"source_id":"pc_a","model":"m"},
            {"source_id":"pc_b","model":"m"},
            {"source_id":"pc_c","model":"m"}
        ],"rules":[
            {"min_tokens":100,"targets":[{"source_id":"pc_b","model":"m"}]},
            {"images":true,"targets":[{"source_id":"pc_c","model":"m"}]},
            {"effort":"high","targets":[{"source_id":"pc_c","model":"m"}]},
            {"agents":["claude-code"],"targets":[
                {"source_id":"pc_b","model":"m"},
                {"source_id":"pc_c","model":"m"}
            ]}
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    assert_eq!(saved["rules"].as_array().unwrap().len(), 4, "{saved}");

    async fn preview(state: &GatewayContext, query: &str) -> (StatusCode, Value) {
        send(
            state,
            "GET",
            &format!("/api/v1/groups/mine/plan?{query}"),
            Value::Null,
        )
        .await
    }
    let (_, plan) = preview(&state, "").await;
    assert_eq!(planned_sources(&plan), vec!["pc_a", "pc_b", "pc_c"]);
    let (_, long) = preview(&state, "tokens=500").await;
    assert_eq!(
        planned_sources(&long),
        vec!["pc_b", "pc_a", "pc_c"],
        "{long}"
    );
    let (_, image) = preview(&state, "images=true").await;
    assert_eq!(
        planned_sources(&image),
        vec!["pc_c", "pc_a", "pc_b"],
        "{image}"
    );
    let (_, effort) = preview(&state, "effort=high").await;
    assert_eq!(
        planned_sources(&effort),
        vec!["pc_c", "pc_a", "pc_b"],
        "{effort}"
    );
    // An unstated level never satisfies a level rule.
    let (_, low) = preview(&state, "effort=low").await;
    assert_eq!(planned_sources(&low), vec!["pc_a", "pc_b", "pc_c"], "{low}");
    let (_, agent) = preview(&state, "agent=Claude-Code").await;
    assert_eq!(
        planned_sources(&agent),
        vec!["pc_b", "pc_c", "pc_a"],
        "{agent}"
    );
    // Two matching rules accumulate, deduplicated, in rule order.
    let (_, both) = preview(&state, "tokens=500&agent=claude-code").await;
    assert_eq!(
        planned_sources(&both),
        vec!["pc_b", "pc_c", "pc_a"],
        "{both}"
    );

    // An empty condition would be an always-on reordering.
    let (status, error) = save_group(
        &state,
        json!({"name":"bare","members":[{"source_id":"pc_a","model":"m"}],
               "rules":[{"targets":[{"source_id":"pc_a","model":"m"}]}]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["error"]["code"], "GROUP_RULE_NO_CONDITION", "{error}");
    // A target that is not a member cannot be ordered first.
    let (status, error) = save_group(
        &state,
        json!({"name":"outside","members":[{"source_id":"pc_a","model":"m"}],
               "rules":[{"images":true,"targets":[{"source_id":"pc_b","model":"m"}]}]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["error"]["code"], "INVALID_GROUP_RULE", "{error}");
    let (status, error) = save_group(
        &state,
        json!({"name":"bad-effort","members":[{"source_id":"pc_a","model":"m"}],
               "rules":[{"effort":"extreme","targets":[{"source_id":"pc_a","model":"m"}]}]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["error"]["code"], "INVALID_GROUP_RULE", "{error}");
}

/// A group held to chosen accounts uses only those connections, and says so when
/// none of its members lives on one.
#[tokio::test]
async fn account_binding_narrows_the_members_a_group_may_use() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (base_a, a) = mock_upstream().await;
    let (base_b, b) = mock_upstream().await;
    seed_at(&state, "a", &base_a);
    seed_at(&state, "b", &base_b);
    let (status, saved) = save_group(
        &state,
        json!({"name":"mine","members":[
            {"source_id":"pc_a","model":"m"},
            {"source_id":"pc_b","model":"m"}
        ],"accounts":["pc_a"]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    assert_eq!(saved["accounts"], json!(["pc_a"]));
    let (_, plan) = send(&state, "GET", "/api/v1/groups/mine/plan", Value::Null).await;
    assert_eq!(planned_sources(&plan), vec!["pc_a"], "{plan}");
    let (status, answer) = chat(&state, None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(a.load(Ordering::SeqCst), 1);
    assert_eq!(b.load(Ordering::SeqCst), 0);

    // The held account still exists, but the group no longer has a member on it.
    let (status, _) = save_group(
        &state,
        json!({"name":"mine","members":[{"source_id":"pc_b","model":"m"}],
               "accounts":["pc_a"]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, error) = chat(&state, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(error["error"]["code"], "GROUP_ACCOUNTS_NONE", "{error}");
    let (status, error) = send(&state, "GET", "/api/v1/groups/mine/plan", Value::Null).await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(error["error"]["code"], "GROUP_ACCOUNTS_NONE", "{error}");

    // An unknown account id is a typo, not a binding.
    let (status, error) = save_group(
        &state,
        json!({"name":"mine","members":[{"source_id":"pc_b","model":"m"}],
               "accounts":["pc_ghost"]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["error"]["code"], "INVALID_GROUP_ACCOUNT", "{error}");
    // Clearing the list lets every account back in.
    let (status, cleared) = save_group(
        &state,
        json!({"name":"mine","members":[{"source_id":"pc_b","model":"m"}],"accounts":[]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{cleared}");
    assert_eq!(cleared["accounts"], json!([]));
    assert_eq!(chat(&state, None).await.0, StatusCode::OK);
    assert_eq!(b.load(Ordering::SeqCst), 1);
}

/// A group bound to gateway keys is invisible to, and unusable by, other keys;
/// deleting a key removes it from the binding rather than leaving a dead id.
#[tokio::test]
async fn key_binding_gates_calls_and_the_model_list() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (base, calls) = mock_upstream().await;
    seed_at(&state, "a", &base);
    let (key_one, token_one) = state.store.create_key("one").unwrap();
    let (_, token_two) = state.store.create_key("two").unwrap();
    let (status, saved) = save_group(
        &state,
        json!({"name":"mine","members":[{"source_id":"pc_a","model":"m"}],
               "keys":[key_one.id]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    assert_eq!(saved["keys"], json!([key_one.id]));

    let one = list_models(&state, &token_one).await;
    assert!(one.contains(&"group/mine".to_owned()), "{one:?}");
    let two = list_models(&state, &token_two).await;
    assert!(!two.contains(&"group/mine".to_owned()), "{two:?}");

    let bearer_two = format!("Bearer {token_two}");
    let denied = send_with(
        &state,
        "POST",
        "/v1/chat/completions",
        json!({"model":"group/mine","messages":[{"role":"user","content":"hi"}]}),
        &[("authorization", bearer_two.as_str())],
    )
    .await;
    assert_eq!(denied.0, StatusCode::FORBIDDEN, "{denied:?}");
    assert_eq!(denied.1["error"]["code"], "GROUP_KEY_DENIED", "{denied:?}");
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "nothing upstream was asked"
    );
    let bearer_one = format!("Bearer {token_one}");
    let allowed = send_with(
        &state,
        "POST",
        "/v1/chat/completions",
        json!({"model":"group/mine","messages":[{"role":"user","content":"hi"}]}),
        &[("authorization", bearer_one.as_str())],
    )
    .await;
    assert_eq!(allowed.0, StatusCode::OK, "{allowed:?}");
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Deleting the key clears the binding; the group is then open to any key.
    assert!(state.store.delete_key(&key_one.id).unwrap());
    let (_, groups) = send(&state, "GET", "/api/v1/groups", Value::Null).await;
    let mine = groups
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == "mine")
        .unwrap();
    assert_eq!(mine["keys"], json!([]), "{groups}");
    let two = list_models(&state, &token_two).await;
    assert!(two.contains(&"group/mine".to_owned()), "{two:?}");
    let now_allowed = send_with(
        &state,
        "POST",
        "/v1/chat/completions",
        json!({"model":"group/mine","messages":[{"role":"user","content":"hi"}]}),
        &[("authorization", bearer_two.as_str())],
    )
    .await;
    assert_eq!(now_allowed.0, StatusCode::OK, "{now_allowed:?}");
}

/// A conversation stays on the member it was routed to; a new conversation is
/// free to rotate. `strict` refuses to move when that member cannot serve.
#[tokio::test]
async fn affinity_holds_a_conversation_and_strict_refuses_to_move() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (base_a, a) = mock_upstream().await;
    let (base_b, b) = mock_upstream().await;
    seed_at(&state, "a", &base_a);
    seed_at(&state, "b", &base_b);
    let (status, saved) = save_group(
        &state,
        json!({"name":"mine","members":[
            {"source_id":"pc_a","model":"m"},
            {"source_id":"pc_b","model":"m"}
        ],"strategy":"rotate","affinity":"session"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    let (status, answer) = chat(&state, Some("conv-1")).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let first_a = a.load(Ordering::SeqCst);
    let first_b = b.load(Ordering::SeqCst);
    assert_eq!(first_a + first_b, 1, "one member answered");
    let first_on_a = first_a == 1;
    // Rotate would move to the other member; the conversation stays on the one
    // that answered it.
    let (status, answer) = chat(&state, Some("conv-1")).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    if first_on_a {
        assert_eq!(
            a.load(Ordering::SeqCst),
            2,
            "the same member answered again"
        );
        assert_eq!(b.load(Ordering::SeqCst), 0);
    } else {
        assert_eq!(a.load(Ordering::SeqCst), 0);
        assert_eq!(
            b.load(Ordering::SeqCst),
            2,
            "the same member answered again"
        );
    }
    // The preview reads the same hold without moving it.
    let (status, plan) = send(
        &state,
        "GET",
        "/api/v1/groups/mine/plan?session=conv-1",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    let held = planned_sources(&plan).first().cloned();
    let held_id = if first_on_a { "pc_a" } else { "pc_b" };
    assert_eq!(held.as_deref(), Some(held_id), "{plan}");
    // A different conversation rotates to the other member.
    let (status, answer) = chat(&state, Some("conv-2")).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    if first_on_a {
        assert_eq!(a.load(Ordering::SeqCst), 2);
        assert_eq!(
            b.load(Ordering::SeqCst),
            1,
            "the second conversation took the other member"
        );
    } else {
        assert_eq!(
            a.load(Ordering::SeqCst),
            1,
            "the second conversation took the other member"
        );
        assert_eq!(b.load(Ordering::SeqCst), 2);
    }

    // Strict: once the held member is disabled, the same conversation errors
    // instead of silently moving.
    let (status, saved) = save_group(
        &state,
        json!({"name":"strict","members":[
            {"source_id":"pc_a","model":"m"},
            {"source_id":"pc_b","model":"m"}
        ],"strategy":"rotate","affinity":"strict"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    let before_a = a.load(Ordering::SeqCst);
    let before_b = b.load(Ordering::SeqCst);
    let (status, answer) = send_with(
        &state,
        "POST",
        "/api/v1/chat/completions",
        json!({"model":"strict","messages":[{"role":"user","content":"hello"}]}),
        &[("x-gateway-session", "conv-3")],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let held = if a.load(Ordering::SeqCst) > before_a {
        "pc_a"
    } else if b.load(Ordering::SeqCst) > before_b {
        "pc_b"
    } else {
        panic!("no member answered the first strict call");
    };
    // Disable the member the conversation is held to.
    let base = if held == "pc_a" {
        base_a.as_str()
    } else {
        base_b.as_str()
    };
    state
        .store
        .update_provider_connection(
            held,
            &["chat".into(), "models".into()],
            true,
            None,
            Some(base),
            false,
            "disabled",
            2,
        )
        .unwrap();
    let (status, error) = send_with(
        &state,
        "POST",
        "/api/v1/chat/completions",
        json!({"model":"strict","messages":[{"role":"user","content":"hello"}]}),
        &[("x-gateway-session", "conv-3")],
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(error["error"]["code"], "GROUP_AFFINITY_STRICT", "{error}");
}

/// `turn` affinity keeps a conversation on the member that answered its
/// first request while the agent is still inside the same turn (tool results
/// coming back). A request whose last message is the user's own words is a new
/// turn and is routed afresh (rotate moves it to the other member).
#[tokio::test]
async fn turn_affinity_holds_within_a_turn_and_routes_afresh_on_the_next() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (base_a, a) = mock_upstream().await;
    let (base_b, b) = mock_upstream().await;
    seed_at(&state, "a", &base_a);
    seed_at(&state, "b", &base_b);
    let (status, saved) = save_group(
        &state,
        json!({"name":"mine","members":[
            {"source_id":"pc_a","model":"m"},
            {"source_id":"pc_b","model":"m"}
        ],"strategy":"rotate","affinity":"turn"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    assert_eq!(saved["affinity"], "turn");

    // First request of the turn: the first user message.
    let user_turn = json!({
        "model": "mine",
        "messages": [{"role": "user", "content": "hello"}]
    });
    let (status, answer) = send_with(
        &state,
        "POST",
        "/api/v1/chat/completions",
        user_turn,
        &[("x-gateway-session", "conv-turn")],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let first_a = a.load(Ordering::SeqCst);
    let first_b = b.load(Ordering::SeqCst);
    assert_eq!(first_a + first_b, 1, "one member answered the first request");
    let first_on_a = first_a == 1;
    // `rotate` orders by a millisecond timestamp; a second call can land in the
    // same millisecond as the first and tie-break back to the listed order, so
    // wait one tick before checking that a new turn rotates.
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;

    // Tool round: the agent sends the tool result back. `rotate` would move to
    // the other member; `turn` keeps it on the one that answered the user turn.
    let tool_round = json!({
        "model": "mine",
        "messages": [
            {"role": "user", "content": "hello"},
            {"role": "assistant", "content": "", "tool_calls": [{
                "id": "call_1", "type": "function",
                "function": {"name": "lookup", "arguments": "{}"}
            }]},
            {"role": "tool", "tool_call_id": "call_1", "content": "result"}
        ]
    });
    let (status, answer) = send_with(
        &state,
        "POST",
        "/api/v1/chat/completions",
        tool_round.clone(),
        &[("x-gateway-session", "conv-turn")],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    if first_on_a {
        assert_eq!(
            a.load(Ordering::SeqCst),
            2,
            "the tool round stayed on the member that answered the turn"
        );
        assert_eq!(b.load(Ordering::SeqCst), 0);
    } else {
        assert_eq!(a.load(Ordering::SeqCst), 0);
        assert_eq!(
            b.load(Ordering::SeqCst),
            2,
            "the tool round stayed on the member that answered the turn"
        );
    }

    // Next user message: a new turn. `rotate` routes afresh, so the other
    // member takes it.
    let next_user_turn = json!({
        "model": "mine",
        "messages": [
            {"role": "user", "content": "hello"},
            {"role": "assistant", "content": "", "tool_calls": [{
                "id": "call_1", "type": "function",
                "function": {"name": "lookup", "arguments": "{}"}
            }]},
            {"role": "tool", "tool_call_id": "call_1", "content": "result"},
            {"role": "assistant", "content": "done"},
            {"role": "user", "content": "what else?"}
        ]
    });
    let (status, answer) = send_with(
        &state,
        "POST",
        "/api/v1/chat/completions",
        next_user_turn,
        &[("x-gateway-session", "conv-turn")],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    if first_on_a {
        assert_eq!(
            b.load(Ordering::SeqCst),
            1,
            "the next user turn rotated to the other member"
        );
    } else {
        assert_eq!(
            a.load(Ordering::SeqCst),
            1,
            "the next user turn rotated to the other member"
        );
    }
}

/// `auto` affinity keeps a conversation on the member that answered it while
/// the vendor's prompt cache is still worth keeping (a warm hold), and always
/// within one turn. A user turn arriving while the hold is still warm stays
/// put even though `rotate` would move it; once the hold has cooled past the
/// warm window (but is still inside the affinity TTL), routing is free to
/// move it again.
#[tokio::test]
async fn auto_affinity_keeps_a_warm_hold_and_releases_a_cooled_one() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (base_a, a) = mock_upstream().await;
    let (base_b, b) = mock_upstream().await;
    seed_at(&state, "a", &base_a);
    seed_at(&state, "b", &base_b);
    let (status, saved) = save_group(
        &state,
        json!({"name":"mine","members":[
            {"source_id":"pc_a","model":"m"},
            {"source_id":"pc_b","model":"m"}
        ],"strategy":"rotate","affinity":"auto"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    assert_eq!(saved["affinity"], "auto");

    // First user turn: `rotate` sends it to the first member.
    let first = json!({
        "model": "mine",
        "messages": [{"role": "user", "content": "hello"}]
    });
    let (status, answer) = send_with(
        &state,
        "POST",
        "/api/v1/chat/completions",
        first,
        &[("x-gateway-session", "conv-auto")],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let first_a = a.load(Ordering::SeqCst);
    let first_b = b.load(Ordering::SeqCst);
    assert_eq!(first_a + first_b, 1, "one member answered the first request");
    let first_on_a = first_a == 1;
    let answered = if first_on_a { "pc_a" } else { "pc_b" };
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;

    // A second user turn is a new turn: `rotate` would move it, but `auto`
    // keeps the conversation while the hold is warm.
    let next_user_turn = json!({
        "model": "mine",
        "messages": [{"role": "user", "content": "what else?"}]
    });
    let (status, answer) = send_with(
        &state,
        "POST",
        "/api/v1/chat/completions",
        next_user_turn,
        &[("x-gateway-session", "conv-auto")],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    if first_on_a {
        assert_eq!(a.load(Ordering::SeqCst), 2, "the warm hold kept the new turn on a");
        assert_eq!(b.load(Ordering::SeqCst), 0);
    } else {
        assert_eq!(a.load(Ordering::SeqCst), 0);
        assert_eq!(b.load(Ordering::SeqCst), 2, "the warm hold kept the new turn on b");
    }
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;

    // Cool the stored hold past the warm window (still far inside the 12h
    // TTL) so the next user turn is free to route afresh.
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    state
        .store
        .set_conversation_affinity("mine", "header:conv-auto", answered, "m", now_ms - (30 * 60 * 1000 + 1_000))
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;

    let third_turn = json!({
        "model": "mine",
        "messages": [{"role": "user", "content": "and now?"}]
    });
    let (status, answer) = send_with(
        &state,
        "POST",
        "/api/v1/chat/completions",
        third_turn,
        &[("x-gateway-session", "conv-auto")],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    if first_on_a {
        assert_eq!(a.load(Ordering::SeqCst), 2, "a cooled hold released the turn");
        assert_eq!(b.load(Ordering::SeqCst), 1, "rotate moved the cooled turn to b");
    } else {
        assert_eq!(a.load(Ordering::SeqCst), 1, "rotate moved the cooled turn to a");
        assert_eq!(b.load(Ordering::SeqCst), 2);
    }
}
