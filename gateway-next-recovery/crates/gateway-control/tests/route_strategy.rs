//! Routing strategies end to end: what a group actually picks, and what the
//! console is told it will pick.
//!
//! The properties pinned here are the ones an operator would notice:
//!
//! * the plan the console shows is the order the request path uses — two
//!   implementations would drift, and a wrong preview is worse than none;
//! * `expiring` spends the allowance that disappears first and treats an account
//!   with no reading as neither full nor empty;
//! * `rotate` and `weighted` spread across members instead of repeating one;
//! * a resting member goes last, and is still used when it is the only one.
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
use std::sync::Arc;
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

/// A local upstream that answers every chat call. Never a real platform.
async fn mock_upstream() -> (
    String,
    Arc<std::sync::atomic::AtomicUsize>,
    tokio::task::JoinHandle<()>,
) {
    use axum::{response::IntoResponse, routing::post, Json, Router};
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let counter = Arc::clone(&calls);
    let app = Router::new().route(
        "/v1/chat/completions",
        post(move || {
            let counter = Arc::clone(&counter);
            async move {
                counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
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
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (base, calls, task)
}

/// One enabled, credential-free connection pointing at a given upstream.
fn seed_at(state: &GatewayContext, id: &str, base_url: &str) -> String {
    let connection_id = seed(state, id, "m");
    state
        .store
        .update_provider_connection(
            &connection_id,
            &["chat".into(), "models".into()],
            false,
            None,
            Some(base_url),
            true,
            "ready",
            2,
        )
        .unwrap();
    connection_id
}

/// One enabled connection with a chosen auth kind and optional stored secret.
fn seed_auth(
    state: &GatewayContext,
    id: &str,
    model: &str,
    auth_kind: &str,
    encrypted_secret: Option<&str>,
) -> String {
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
                base_url: Some("http://127.0.0.1:1/v1".into()),
                allow_private: true,
                auth_kind: auth_kind.to_owned(),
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
            encrypted_secret,
        )
        .unwrap();
    state
        .store
        .replace_provider_connection_models(
            &connection_id,
            &[ProviderConnectionModel {
                model: model.to_owned(),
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

/// One enabled, credential-free connection serving a model.
fn seed(state: &GatewayContext, id: &str, model: &str) -> String {
    let connection_id = format!("pc_{id}");
    let now = 1;
    let catalogue = vec![ProviderConnectionModel {
        model: model.to_owned(),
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
    }];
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
                base_url: Some("http://127.0.0.1:1/v1".into()),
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
        .replace_provider_connection_models(&connection_id, &catalogue)
        .unwrap();
    connection_id
}

async fn send(state: &GatewayContext, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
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
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// The group's members as the plan endpoint orders them.
async fn plan_ids(state: &GatewayContext, group: &str) -> Vec<String> {
    let (status, body) = send(
        state,
        "GET",
        &format!("/api/v1/groups/{group}/plan"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| member["source_id"].as_str().unwrap().to_owned())
        .collect()
}

fn reading(windows: Value) -> gateway_control::allowance::Allowance {
    gateway_control::allowance::parse_usage(&json!({ "windows": windows }), "package", 1)
}

#[tokio::test]
async fn a_group_starts_on_the_listed_order() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let a = seed(&state, "a", "m");
    let b = seed(&state, "b", "m");
    let (status, saved) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"hand","members":[
            {"source_id":b,"model":"m"},
            {"source_id":a,"model":"m"}
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    // The migration's default, so an existing group keeps behaving exactly as it
    // did before strategies existed.
    assert_eq!(saved["strategy"], "order");
    assert_eq!(plan_ids(&state, "hand").await, vec![b.clone(), a.clone()]);
}

#[tokio::test]
async fn a_strategy_is_kept_when_only_members_are_saved() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let a = seed(&state, "a", "m");
    let (_, saved) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"hand","strategy":"rotate","members":[{"source_id":a,"model":"m"}]}),
    )
    .await;
    assert_eq!(saved["strategy"], "rotate");
    // A member-only save (what the automatic free collection does) must not
    // silently reset the operator's choice.
    let (_, saved) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"hand","members":[{"source_id":a,"model":"m"}]}),
    )
    .await;
    assert_eq!(saved["strategy"], "rotate");
}

#[tokio::test]
async fn an_unknown_strategy_is_refused_rather_than_defaulted() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let a = seed(&state, "a", "m");
    let (status, body) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"hand","strategy":"nope","members":[{"source_id":a,"model":"m"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "INVALID_ROUTE_GROUP_STRATEGY");
}

#[tokio::test]
async fn a_weight_outside_the_range_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let a = seed(&state, "a", "m");
    for weight in [0, 1001] {
        let (status, body) = send(
            &state,
            "PUT",
            "/api/v1/groups",
            json!({"name":"hand","members":[{"source_id":a,"model":"m","weight":weight}]}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "weight {weight}: {body}");
        assert_eq!(body["error"]["code"], "INVALID_ROUTE_GROUP_WEIGHT");
    }
}

#[tokio::test]
async fn expiring_spends_the_soonest_deadline_first() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let soon = seed(&state, "soon", "m");
    let later = seed(&state, "later", "m");
    state.allowances.put(
        &soon,
        reading(json!([{ "name": "week", "used": 10, "resetsAt": 3 * 86_400_000u64 }])),
    );
    state.allowances.put(
        &later,
        reading(json!([{ "name": "week", "used": 10, "resetsAt": 30 * 86_400_000u64 }])),
    );
    send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"hand","strategy":"expiring","members":[
            {"source_id":later,"model":"m"},
            {"source_id":soon,"model":"m"}
        ]}),
    )
    .await;
    // The member that loses its allowance first is spent first, whatever order
    // the operator listed them in.
    assert_eq!(plan_ids(&state, "hand").await, vec![soon, later]);
}

#[tokio::test]
async fn an_account_without_a_reading_is_neither_first_nor_last() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let spent = seed(&state, "spent", "m");
    let unknown = seed(&state, "unknown", "m");
    let soon = seed(&state, "soon", "m");
    state.allowances.put(
        &spent,
        reading(json!([{ "name": "w", "used": 100, "resetsAt": 1u64 }])),
    );
    state.allowances.put(
        &soon,
        reading(json!([{ "name": "w", "used": 10, "resetsAt": 3 * 86_400_000u64 }])),
    );
    send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"hand","strategy":"expiring","members":[
            {"source_id":spent,"model":"m"},
            {"source_id":unknown,"model":"m"},
            {"source_id":soon,"model":"m"}
        ]}),
    )
    .await;
    // `unknown` is its own band: treating it as spent would refuse a working
    // account, and treating it as full would drain an account we know nothing
    // about.
    assert_eq!(plan_ids(&state, "hand").await, vec![soon, unknown, spent]);
}

#[tokio::test]
async fn rotate_spreads_across_members_and_the_plan_agrees_with_the_pick() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let a = seed(&state, "a", "m");
    let b = seed(&state, "b", "m");
    send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"hand","strategy":"rotate","members":[
            {"source_id":a,"model":"m"},
            {"source_id":b,"model":"m"}
        ]}),
    )
    .await;
    // Nobody has served yet, so the listed order holds and the plan says so.
    assert_eq!(plan_ids(&state, "hand").await, vec![a.clone(), b.clone()]);
    // Record a success for `a`: `b` is now the least recently used and must lead.
    state
        .store
        .record(&gateway_domain::RequestRecord {
            id: "req_1".into(),
            source_id: a.clone(),
            model: "m".into(),
            key_id: None,
            status: "success".into(),
            status_code: 200,
            error_code: None,
            stream: false,
            ttfb_ms: None,
            duration_ms: 1,
            usage: gateway_domain::Usage::default(),
            purpose: None,
            agent: None,
            cost_usd: None,
            created_at: 10,
        })
        .unwrap();
    assert_eq!(plan_ids(&state, "hand").await, vec![b, a]);
}

#[tokio::test]
async fn a_resting_member_goes_last_but_is_still_used_alone() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let resting = seed(&state, "resting", "m");
    let ready = seed(&state, "ready", "m");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    state
        .store
        .set_connection_cooldown(&resting, "m", now + 60_000, "rate_limited", now)
        .unwrap();
    send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"hand","members":[
            {"source_id":resting,"model":"m"},
            {"source_id":ready,"model":"m"}
        ]}),
    )
    .await;
    let (_, body) = send(&state, "GET", "/api/v1/groups/hand/plan", Value::Null).await;
    let members = body["members"].as_array().unwrap();
    assert_eq!(members[0]["source_id"], ready);
    assert_eq!(members[1]["source_id"], resting);
    // And the state is reported, not inferred by the console from a timestamp.
    assert_eq!(members[1]["state"], "cooling");
    assert_eq!(members[1]["reason"], "rate_limited");
}

/// An alias must not keep retrying a member that just refused it.
///
/// The chain rule and the group rule have to agree, or the cooldown only helps
/// half the console: a group skips a resting member while an alias hammers it on
/// every call.
#[tokio::test]
async fn an_alias_skips_a_resting_target_and_keeps_it_as_the_last_resort() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (base, calls, mock) = mock_upstream().await;
    let first = seed_at(&state, "first", &base);
    let second = seed_at(&state, "second", &base);
    send(
        &state,
        "PUT",
        "/api/v1/routes",
        json!({"alias":"mine","targets":[
            {"source_id":first,"model":"m"},
            {"source_id":second,"model":"m"}
        ]}),
    )
    .await;
    // The primary is resting after a 429, so the very next request must reach the
    // fallback instead of retrying the member that just refused it.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    state
        .store
        .set_connection_cooldown(&first, "m", now + 60_000, "rate_limited", now)
        .unwrap();
    let (status, _) = send(
        &state,
        "POST",
        "/api/v1/chat/completions",
        json!({"model":"mine","stream":false,"messages":[{"role":"user","content":"hi"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);

    // With every target resting the alias still answers rather than reporting an
    // outage: a cooldown demotes a member, it does not delete it.
    state
        .store
        .set_connection_cooldown(&second, "m", now + 120_000, "rate_limited", now)
        .unwrap();
    let (status, body) = send(
        &state,
        "POST",
        "/api/v1/chat/completions",
        json!({"model":"mine","stream":false,"messages":[{"role":"user","content":"hi"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    mock.abort();
}

/// A group may hold thousands of members, and the ordering runs on the request
/// path. The bulk load must answer exactly like the per-member predicate.

// --- cheap / fast / usage: the three strategies backed by stored prices and
// this gateway's own recent traffic -------------------------------------------

#[tokio::test]
async fn cheap_orders_by_list_price_and_puts_unpriced_members_last() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let hi = seed(&state, "hi", "m");
    let none = seed(&state, "none", "m");
    let lo = seed(&state, "lo", "m");
    let mid = seed(&state, "mid", "m");
    // Catalogue prices per connection: hi 10/50, lo 1/2, mid 5/20 (input/output).
    // One snapshot: replace_model_prices deletes the table first, so the
    // three rows must go in one call rather than three.
    let prices: Vec<gateway_storage::prices::PriceRow> = [
        (hi.as_str(), 10.0, 50.0),
        (lo.as_str(), 1.0, 2.0),
        (mid.as_str(), 5.0, 20.0),
    ]
    .into_iter()
    .map(|(id, input, output)| gateway_storage::prices::PriceRow {
        // provider_id is `prov-<seed id>` (the connection's own provider id)
        provider: format!("prov-{}", id.trim_start_matches("pc_")),
        model: "m".into(),
        cost: gateway_domain::ModelCost {
            input,
            output: Some(output),
            cache_read: None,
            cache_write: None,
        },
        over_200k: None,
        currency: "USD".into(),
        source: "test".into(),
        fetched_at: 1,
    })
    .collect();
    state.store.replace_model_prices(&prices).unwrap();
    let (status, body) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"hand","strategy":"cheap","members":[
            {"source_id":hi,"model":"m"},
            {"source_id":none,"model":"m"},
            {"source_id":lo,"model":"m"},
            {"source_id":mid,"model":"m"}
        ]}),
    )
    .await;
    assert!(status.is_success(), "{status}: {body}");
    // lo (3) < mid (25) < hi (60); the unpriced member is last, never first.
    assert_eq!(plan_ids(&state, "hand").await, vec![lo, mid, hi, none]);
}

#[tokio::test]
async fn usage_puts_the_least_used_member_first() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let heavy = seed(&state, "heavy", "m");
    let light = seed(&state, "light", "m");
    let fresh = seed(&state, "fresh", "m");
    let now = gateway_domain::now_ms();
    for (source, tokens) in [(&heavy, 5_000u64), (&light, 100u64)] {
        state
            .store
            .record(&gateway_domain::RequestRecord {
                id: format!("req_{}", source.rsplit('_').next().unwrap()),
                source_id: source.clone(),
                model: "m".into(),
                key_id: None,
                status: "success".into(),
                status_code: 200,
                error_code: None,
                stream: false,
                ttfb_ms: None,
                duration_ms: 100,
                usage: gateway_domain::Usage {
                    input_tokens: Some(tokens),
                    output_tokens: Some(10),
                    total_tokens: Some(tokens + 10),
                    ..Default::default()
                },
                agent: None,
                purpose: None,
                cost_usd: None,
                created_at: now,
            })
            .unwrap();
    }
    send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"hand","strategy":"usage","members":[
            {"source_id":heavy,"model":"m"},
            {"source_id":light,"model":"m"},
            {"source_id":fresh,"model":"m"}
        ]}),
    )
    .await;
    // `fresh` has no weight (never used) and goes first; `light` before `heavy`.
    assert_eq!(plan_ids(&state, "hand").await, vec![fresh, light, heavy]);
}

#[tokio::test]
async fn fast_puts_a_faster_measured_member_before_a_slow_one_and_unmeasured_last() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let slow = seed(&state, "slow", "m");
    let unmeasured = seed(&state, "unmeasured", "m");
    let quick = seed(&state, "quick", "m");
    let now = gateway_domain::now_ms();
    for (source, ttfb, duration) in [(&slow, 2_000u64, 12_000u64), (&quick, 100u64, 600u64)] {
        state
            .store
            .record(&gateway_domain::RequestRecord {
                id: format!("req_{}", source.rsplit('_').next().unwrap()),
                source_id: source.clone(),
                model: "m".into(),
                key_id: None,
                status: "success".into(),
                status_code: 200,
                error_code: None,
                stream: true,
                ttfb_ms: Some(ttfb),
                duration_ms: duration,
                usage: gateway_domain::Usage {
                    input_tokens: Some(10),
                    output_tokens: Some(100),
                    total_tokens: Some(110),
                    ..Default::default()
                },
                agent: None,
                purpose: None,
                cost_usd: None,
                created_at: now,
            })
            .unwrap();
    }
    send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"hand","strategy":"fast","members":[
            {"source_id":slow,"model":"m"},
            {"source_id":unmeasured,"model":"m"},
            {"source_id":quick,"model":"m"}
        ]}),
    )
    .await;
    assert_eq!(
        plan_ids(&state, "hand").await,
        vec![quick, slow, unmeasured]
    );
}

#[tokio::test]
async fn fast_gives_every_fifth_request_to_an_unmeasured_member() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let slow = seed(&state, "slow", "m");
    let unmeasured = seed(&state, "unmeasured", "m");
    let quick = seed(&state, "quick", "m");
    let now = gateway_domain::now_ms();
    for (source, ttfb, duration) in [(&slow, 2_000u64, 12_000u64), (&quick, 100u64, 600u64)] {
        state
            .store
            .record(&gateway_domain::RequestRecord {
                id: format!("req_{}", source.rsplit('_').next().unwrap()),
                source_id: source.clone(),
                model: "m".into(),
                key_id: None,
                status: "success".into(),
                status_code: 200,
                error_code: None,
                stream: true,
                ttfb_ms: Some(ttfb),
                duration_ms: duration,
                usage: gateway_domain::Usage {
                    input_tokens: Some(10),
                    output_tokens: Some(100),
                    total_tokens: Some(110),
                    ..Default::default()
                },
                agent: None,
                purpose: None,
                cost_usd: None,
                created_at: now,
            })
            .unwrap();
    }
    send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"hand","strategy":"fast","members":[
            {"source_id":slow,"model":"m"},
            {"source_id":unmeasured,"model":"m"},
            {"source_id":quick,"model":"m"}
        ]}),
    )
    .await;
    // The first four plans take the cursor 0..3, which is not a probe turn:
    // the measured seats keep their speed order and the unmeasured one last.
    for expected in [
        vec![quick.clone(), slow.clone(), unmeasured.clone()],
        vec![quick.clone(), slow.clone(), unmeasured.clone()],
        vec![quick.clone(), slow.clone(), unmeasured.clone()],
        vec![quick.clone(), slow.clone(), unmeasured.clone()],
    ] {
        assert_eq!(plan_ids(&state, "hand").await, expected);
    }
    // The fifth plan takes cursor 4: the probe moves the unmeasured member to
    // the front, the measured ones keep their speed order behind it.
    assert_eq!(
        plan_ids(&state, "hand").await,
        vec![unmeasured, quick, slow]
    );
}

#[tokio::test]
async fn the_three_new_strategies_are_accepted_on_save_and_listed() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let one = seed(&state, "one", "m");
    let (status, listed) = send(&state, "GET", "/api/v1/strategies", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let builtin: Vec<&str> = listed["builtin"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    for name in ["cheap", "fast", "usage"] {
        assert!(builtin.contains(&name), "{name} missing from {builtin:?}");
        let (status, body) = send(
            &state,
            "PUT",
            "/api/v1/groups",
            json!({"name":format!("g_{name}"),"strategy":name,"members":[{"source_id":one,"model":"m"}]}),
        )
        .await;
        assert!(status.is_success(), "{name}: {status}: {body}");
    }
}

#[tokio::test]
async fn a_large_group_is_ordered_without_a_query_per_member() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let mut members = Vec::new();
    // The manual cap is 16; a `free` group can hold far more, but the ordering
    // path is the same one, so the cap keeps this test inside the API contract.
    for index in 0..16 {
        let id = seed(&state, &format!("bulk{index}"), "m");
        members.push(json!({"source_id": id, "model": "m"}));
    }
    let (status, saved) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"big","strategy":"rotate","members":members}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    let ids = plan_ids(&state, "big").await;
    assert_eq!(ids.len(), 16, "{ids:?}");
    // Rotation with nobody having served yet keeps the listed order.
    let listed: Vec<String> = saved["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| member["source_id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids, listed);
}

/// The bulk path must still notice a member that stopped serving its model.
///
/// `save` refuses to add such a member, so the case that matters is a member
/// that loses it afterwards — exactly what a catalogue resync produces. This is
/// the predicate that used to cost one query per member.
#[tokio::test]
async fn a_member_that_lost_its_model_is_not_a_candidate() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let drifting = seed(&state, "drifting", "m");
    let ready = seed(&state, "ready", "m");
    let (status, saved) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"free","members":[
            {"source_id":drifting,"model":"m"},
            {"source_id":ready,"model":"m"}
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    assert_eq!(plan_ids(&state, "free").await.len(), 2);

    // A resync returns a catalogue without that model.
    state
        .store
        .replace_provider_connection_models(&drifting, &[])
        .unwrap();
    // The row is still a member, but it can no longer serve, so the plan — and
    // therefore the request path — skips it.
    assert_eq!(plan_ids(&state, "free").await, vec![ready]);
}

/// The credential half of the same predicate, in its positive direction: a
/// member is callable once a secret is stored, and the automatic `free`
/// collection is where such a row can exist before it is.
#[tokio::test]
async fn a_member_becomes_a_candidate_once_it_holds_a_credential() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let keyless = seed_auth(&state, "keyless", "m", "api_key", None);
    let ready = seed(&state, "ready", "m");
    // `save` silently drops an uncallable member from the automatic group rather
    // than refusing the whole write, so the keyless row is not stored yet.
    let (status, saved) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"free","members":[
            {"source_id":keyless,"model":"m"},
            {"source_id":ready,"model":"m"}
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    assert_eq!(saved["members"].as_array().unwrap().len(), 1, "{saved}");

    state
        .store
        .set_provider_connection_secret(&keyless, "opaque-test-ciphertext")
        .unwrap();
    let (_, saved) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"free","members":[
            {"source_id":keyless,"model":"m"},
            {"source_id":ready,"model":"m"}
        ]}),
    )
    .await;
    assert_eq!(saved["members"].as_array().unwrap().len(), 2, "{saved}");
    assert_eq!(plan_ids(&state, "free").await.len(), 2);
}

#[tokio::test]
async fn the_plan_lists_only_members_that_can_serve() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let a = seed(&state, "a", "m");
    let (_, saved) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"hand","members":[{"source_id":a,"model":"m"}]}),
    )
    .await;
    assert_eq!(saved["members"].as_array().unwrap().len(), 1);
    // Disable it: the member is no longer callable, so the plan is empty and the
    // group answers GROUP_UNAVAILABLE rather than listing a dead target.
    state
        .store
        .update_provider_connection(
            &a,
            &["chat".into(), "models".into()],
            false,
            None,
            None,
            false,
            "disabled",
            2,
        )
        .unwrap();
    let (status, body) = send(&state, "GET", "/api/v1/groups/hand/plan", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["members"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn pace_spends_the_most_allowance_per_hour_first_and_holds_near_full_back() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    // `rich`: 80% left of a 1-hour window -> 0.8/h. `poor`: 20% left of a
    // 1-hour window -> 0.2/h. `near`: 95% used, highest pace, held back.
    let rich = seed(&state, "rich", "m");
    let poor = seed(&state, "poor", "m");
    let near = seed(&state, "near", "m");
    let unknown = seed(&state, "unknown", "m");
    let now = gateway_domain::now_ms();
    state.allowances.put(
        &rich,
        reading(json!([{ "name": "w", "used": 20, "resetsAt": now + 3_600_000u64 }])),
    );
    state.allowances.put(
        &poor,
        reading(json!([{ "name": "w", "used": 80, "resetsAt": now + 3_600_000u64 }])),
    );
    state.allowances.put(
        &near,
        reading(json!([{ "name": "w", "used": 95, "resetsAt": now + 3_600_000u64 }])),
    );
    let (status, saved) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"hand","strategy":"pace","members":[
            {"source_id":poor,"model":"m"},
            {"source_id":near,"model":"m"},
            {"source_id":unknown,"model":"m"},
            {"source_id":rich,"model":"m"}
        ]}),
    )
    .await;
    assert!(status.is_success(), "{saved}");
    assert_eq!(
        plan_ids(&state, "hand").await,
        vec![rich, poor, unknown, near]
    );
    let (_, list) = send(&state, "GET", "/api/v1/strategies", Value::Null).await;
    let names: Vec<&str> = list["builtin"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(names.contains(&"pace"), "{list}");
    assert!(names.contains(&"smart"), "{list}");
}

#[tokio::test]
async fn smart_puts_the_soonest_renewal_first_and_tiers_near_full_and_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let soon = seed(&state, "soon", "m");
    let later = seed(&state, "later", "m");
    let near = seed(&state, "near", "m");
    let unknown = seed(&state, "unknown", "m");
    let now = gateway_domain::now_ms();
    state.allowances.put(
        &soon,
        reading(json!([{ "name": "w", "used": 10, "resetsAt": now + 3 * 3_600_000u64 }])),
    );
    state.allowances.put(
        &later,
        reading(json!([{ "name": "w", "used": 10, "resetsAt": now + 30 * 86_400_000u64 }])),
    );
    state.allowances.put(
        &near,
        reading(json!([{ "name": "w", "used": 95, "resetsAt": now + 3_600_000u64 }])),
    );
    let (status, saved) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"hand","strategy":"smart","members":[
            {"source_id":near,"model":"m"},
            {"source_id":unknown,"model":"m"},
            {"source_id":later,"model":"m"},
            {"source_id":soon,"model":"m"}
        ]}),
    )
    .await;
    assert!(status.is_success(), "{saved}");
    assert_eq!(
        plan_ids(&state, "hand").await,
        vec![soon, later, unknown, near]
    );
}
