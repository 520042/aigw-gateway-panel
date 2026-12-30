//! G6: the legacy source stack is retired, not migrated.
//!
//! These tests are the acceptance contract for the switch:
//!
//! * old rows stay in the database and a read-only preview counts them;
//! * every old management endpoint answers 410;
//! * an old id, alias or group member fails closed and never reaches upstream;
//! * the model catalogue and bare-model routing come from Provider connections;
//! * a restart does not resurrect anything.
use axum::{
    body::{to_bytes, Body},
    extract::State,
    http::{Request, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_domain::{
    AuthKind, ProviderConnection, ProviderConnectionModel, Source, SubscriptionAccount,
};
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::Store;
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use tower::ServiceExt;

#[derive(Clone)]
struct Upstream {
    calls: Arc<AtomicUsize>,
}

async fn upstream(State(upstream): State<Upstream>, Json(body): Json<Value>) -> Response {
    upstream.calls.fetch_add(1, Ordering::SeqCst);
    Json(json!({
        "id": "chatcmpl-test",
        "object": "chat.completion",
        "created": 0,
        "model": body["model"],
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": "ok"},
            "finish_reason": "stop"
        }],
        "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
    }))
    .into_response()
}

async fn mock_upstream() -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let app = Router::new()
        .route("/v1/chat/completions", post(upstream))
        .with_state(Upstream {
            calls: Arc::clone(&calls),
        });
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (base, calls, task)
}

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

fn seed_legacy_source(state: &GatewayContext, id: &str, model: &str, base_url: &str) {
    let now = 1;
    state
        .store
        .save_source(
            Source {
                id: id.into(),
                name: id.into(),
                base_url: base_url.into(),
                auth_kind: AuthKind::None,
                plugin_id: "openai-compatible".into(),
                provider_id: None,
                enabled: true,
                allow_private: true,
                is_demo: false,
                models: vec![model.into()],
                has_secret: false,
                status: "ok".into(),
                last_error: None,
                updated_at: now,
            },
            None,
        )
        .unwrap();
    state
        .store
        .upsert_source_models(
            id,
            &[gateway_storage::models::SourceModel {
                source_id: id.into(),
                model: model.into(),
                display_name: None,
                owned_by: None,
                reasoning: false,
                context_window: None,
                max_output_tokens: None,
                modalities: vec!["text".into()],
                kind: "chat".into(),
                free: model.to_ascii_lowercase().contains("free"),
                origin: "manual".into(),
                status: "available".into(),
                fetched_at: Some(now),
                first_seen_at: now,
                last_seen_at: now,
                deprecated_at: None,
            }],
            false,
            now,
        )
        .unwrap();
    let account = SubscriptionAccount {
        id: format!("sub_{id}"),
        platform: "demo".into(),
        name: id.into(),
        status: "active".into(),
        expires_at: None,
        last_refresh_at: None,
        last_refresh_error: None,
        linked_sources: 0,
        linked_source_ids: Vec::new(),
        created_at: now,
        updated_at: now,
    };
    state
        .store
        .create_subscription(&account, "opaque-test-ciphertext".into())
        .unwrap();
    state.store.append_source_account(id, &account.id).unwrap();
}

fn seed_connection(
    state: &GatewayContext,
    id: &str,
    base_url: &str,
    models: &[(&str, bool)],
    enabled: bool,
) {
    let now = 1;
    state
        .store
        .create_provider_connection(
            &ProviderConnection {
                id: id.into(),
                provider_id: "demo".into(),
                display_name: id.into(),
                site: None,
                implementation_kind: "first_party".into(),
                implementation_id: Some("openai-compatible".into()),
                package_name: None,
                package_version: None,
                package_sha256: None,
                execution_fingerprint: None,
                base_url: Some(base_url.into()),
                allow_private: true,
                auth_kind: "none".into(),
                credential_ref: None,
                capabilities: vec!["chat".into(), "models".into()],
                enabled,
                status: if enabled { "ready" } else { "disabled" }.into(),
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
            id,
            &models
                .iter()
                .map(|(model, free)| ProviderConnectionModel {
                    model: (*model).into(),
                    display_name: None,
                    owned_by: None,
                    context_window: None,
                    max_output_tokens: None,
                    modalities: vec!["text".into()],
                    reasoning: false,
                    free: *free,
                    rate: 0.0,
                    cost: None,
                    status: "available".into(),
                    fetched_at: Some(now),
                    first_seen_at: now,
                    last_seen_at: now,
                })
                .collect::<Vec<_>>(),
        )
        .unwrap();
}

async fn send(state: &GatewayContext, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "localhost")
        .header("content-type", "application/json")
        .body(if body.is_null() {
            Body::empty()
        } else {
            Body::from(body.to_string())
        })
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn chat(state: &GatewayContext, model: &str) -> (StatusCode, Value) {
    send(
        state,
        "POST",
        "/api/v1/chat/completions",
        json!({"model": model, "stream": false, "messages": [{"role": "user", "content": "hi"}]}),
    )
    .await
}

/// `/v1/models` is a data route: it needs an access key even in a test context.
async fn model_catalogue(state: &GatewayContext) -> (StatusCode, Value) {
    let (_, token) = state.store.create_key("test").unwrap();
    let request = Request::builder()
        .method("GET")
        .uri("/v1/models")
        .header("host", "localhost")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn model_ids(body: &Value) -> Vec<String> {
    body["data"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row["id"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn the_preview_counts_retained_legacy_rows_without_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let (base, _, mock) = mock_upstream().await;
    let state = context(dir.path());
    seed_legacy_source(&state, "src_old", "legacy-model", &base);
    seed_legacy_source(&state, "src_demo_free", "free-old", &base);
    state
        .store
        .save_model_route_chain("oldalias", &[("src_old".into(), "legacy-model".into())])
        .unwrap();
    state
        .store
        .save_route_group(
            "free",
            None,
            None,
            &[("src_demo_free".into(), "free-old".into(), 1)],
            1,
        )
        .unwrap();
    seed_connection(&state, "pc_new", &base, &[("fresh-model", true)], true);

    let (status, preview) = send(&state, "GET", "/api/v1/retirement/preview", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["legacy_present"], true);
    assert_eq!(preview["legacy"]["sources"], 2, "{preview}");
    assert_eq!(preview["legacy"]["enabled_sources"], 2, "{preview}");
    assert_eq!(preview["legacy"]["source_models"], 2, "{preview}");
    assert_eq!(preview["legacy"]["source_accounts"], 2, "{preview}");
    assert_eq!(preview["legacy"]["aliases"], 1, "{preview}");
    assert_eq!(preview["legacy"]["alias_legacy_targets"], 1, "{preview}");
    assert_eq!(preview["legacy"]["free_legacy_members"], 1, "{preview}");
    assert_eq!(preview["connections"]["total"], 1, "{preview}");
    assert_eq!(preview["connections"]["models"], 1, "{preview}");
    // A preview is metadata only: no ciphertext or credential field may appear.
    let text = preview.to_string();
    assert!(!text.contains("opaque-test-ciphertext"), "{text}");
    assert!(!text.contains("credential_ref"), "{text}");

    mock.abort();
}

#[tokio::test]
async fn every_legacy_management_route_answers_410_and_keeps_the_rows() {
    let dir = tempfile::tempdir().unwrap();
    let (base, _, mock) = mock_upstream().await;
    let state = context(dir.path());
    seed_legacy_source(&state, "src_old", "legacy-model", &base);
    state
        .store
        .save_route_group(
            "free",
            None,
            None,
            &[("src_old".into(), "legacy-model".into(), 1)],
            1,
        )
        .unwrap();

    let cases: &[(&str, &str, Value)] = &[
        ("GET", "/api/v1/sources", Value::Null),
        ("POST", "/api/v1/sources", json!({})),
        ("PUT", "/api/v1/sources/src_old", json!({})),
        ("DELETE", "/api/v1/sources/src_old", Value::Null),
        ("POST", "/api/v1/sources/src_old/sync", json!({})),
        ("GET", "/api/v1/sources/src_old/catalogue", Value::Null),
        ("POST", "/api/v1/sources/src_old/probe", json!({})),
        ("GET", "/api/v1/sources/src_old/adjustments", Value::Null),
        (
            "POST",
            "/api/v1/sources/src_old/test",
            json!({"model": "legacy-model"}),
        ),
        ("PUT", "/api/v1/sources/src_old/subscription", json!({})),
        ("GET", "/api/v1/sources/src_old/accounts", Value::Null),
        ("GET", "/api/v1/sources/src_old/verification", Value::Null),
        ("POST", "/api/v1/sources/src_old/verification", json!({})),
        (
            "POST",
            "/api/v1/sources/src_old/verification/stop",
            json!({}),
        ),
        ("POST", "/api/v1/sources/probe-models", json!({})),
        (
            "POST",
            "/api/v1/market/packages/pkg_legacy/source",
            json!({}),
        ),
    ];
    for (method, path, body) in cases {
        let (status, value) = send(&state, method, path, body.clone()).await;
        assert_eq!(status, StatusCode::GONE, "{method} {path}: {value}");
        assert_eq!(
            value["error"]["code"], "LEGACY_SOURCES_RETIRED",
            "{method} {path}: {value}"
        );
    }
    // Nothing was deleted by the refusals.
    let preview = state.store.retirement_preview().unwrap();
    assert_eq!(preview.legacy.sources, 1);
    assert_eq!(preview.legacy.source_accounts, 1);
    assert_eq!(preview.legacy.free_legacy_members, 1);
    assert_eq!(state.store.sources().unwrap().len(), 1);
    assert_eq!(state.store.route_group_members("free").unwrap().len(), 1);
    mock.abort();
}

#[tokio::test]
async fn retired_ids_aliases_and_groups_fail_closed_without_an_upstream_call() {
    let dir = tempfile::tempdir().unwrap();
    let (base, calls, mock) = mock_upstream().await;
    let state = context(dir.path());
    seed_legacy_source(&state, "src_old", "legacy-model", &base);
    seed_legacy_source(&state, "src_free", "free-old", &base);
    state
        .store
        .save_model_route_chain("oldalias", &[("src_old".into(), "legacy-model".into())])
        .unwrap();
    state
        .store
        .save_route_group(
            "free",
            None,
            None,
            &[("src_free".into(), "free-old".into(), 1)],
            1,
        )
        .unwrap();

    let (status, body) = chat(&state, "legacy-model@src_old").await;
    assert_eq!(status, StatusCode::GONE, "{body}");
    assert_eq!(body["error"]["code"], "LEGACY_SOURCE_TARGET_RETIRED");

    let (status, body) = chat(&state, "oldalias").await;
    assert_eq!(status, StatusCode::GONE, "{body}");
    assert_eq!(body["error"]["code"], "LEGACY_SOURCE_TARGET_RETIRED");

    let (status, body) = chat(&state, "free").await;
    assert_eq!(status, StatusCode::GONE, "{body}");
    assert_eq!(body["error"]["code"], "LEGACY_SOURCE_TARGET_RETIRED");

    // A bare name that only exists on a retired source is simply not part of the
    // new catalogue; it is not translated into an old route.
    let (status, body) = chat(&state, "legacy-model").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"]["code"], "MODEL_NOT_FOUND");

    let (status, models) = model_catalogue(&state).await;
    assert_eq!(status, StatusCode::OK);
    let ids = model_ids(&models);
    assert!(
        ids.iter().all(|id| !id.contains("@src_")),
        "no legacy ids: {ids:?}"
    );
    assert!(
        !ids.iter().any(|id| id == "oldalias"),
        "an unresolvable alias is not advertised: {ids:?}"
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "retired paths must never reach upstream"
    );
    mock.abort();
}

#[tokio::test]
async fn connections_serve_bare_models_aliases_and_groups_after_the_switch() {
    let dir = tempfile::tempdir().unwrap();
    let (base, calls, mock) = mock_upstream().await;
    let state = context(dir.path());
    seed_connection(&state, "pc_new", &base, &[("fresh-model", true)], true);
    assert_eq!(
        send(
            &state,
            "PUT",
            "/api/v1/routes",
            json!({"alias": "stable", "source_id": "pc_new", "model": "fresh-model"}),
        )
        .await
        .0,
        StatusCode::CREATED
    );
    assert_eq!(
        send(
            &state,
            "PUT",
            "/api/v1/groups",
            json!({"name": "grp", "members": [{"source_id": "pc_new", "model": "fresh-model"}]}),
        )
        .await
        .0,
        StatusCode::CREATED
    );
    gateway_control::groups::sync_free_group(&state).unwrap();

    for model in ["fresh-model", "fresh-model@pc_new", "stable", "grp"] {
        let (status, body) = chat(&state, model).await;
        assert_eq!(status, StatusCode::OK, "{model}: {body}");
        assert_eq!(body["choices"][0]["message"]["content"], "ok", "{model}");
    }
    assert_eq!(calls.load(Ordering::SeqCst), 4);

    let (status, models) = model_catalogue(&state).await;
    assert_eq!(status, StatusCode::OK);
    let ids = model_ids(&models);
    assert!(ids.contains(&"fresh-model@pc_new".to_owned()), "{ids:?}");
    assert!(ids.contains(&"stable".to_owned()), "{ids:?}");

    let (status, groups) = send(&state, "GET", "/api/v1/groups", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let free = groups
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == "free")
        .unwrap();
    let members: Vec<(&str, &str)> = free["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| {
            (
                member["source_id"].as_str().unwrap(),
                member["model"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(members, vec![("pc_new", "fresh-model")], "{members:?}");
    mock.abort();
}

#[tokio::test]
async fn a_restart_keeps_the_retirement_and_the_data_counts() {
    let dir = tempfile::tempdir().unwrap();
    let (base, _, mock) = mock_upstream().await;
    let before = {
        let state = context(dir.path());
        seed_legacy_source(&state, "src_old", "legacy-model", &base);
        state
            .store
            .save_route_group(
                "free",
                None,
                None,
                &[("src_old".into(), "legacy-model".into(), 1)],
                1,
            )
            .unwrap();
        seed_connection(&state, "pc_new", &base, &[("fresh-model", false)], true);
        let before = state.store.retirement_preview().unwrap();
        let (status, _) = send(&state, "GET", "/api/v1/sources", Value::Null).await;
        assert_eq!(status, StatusCode::GONE);
        before
    };

    let restarted = context(dir.path());
    let after = restarted.store.retirement_preview().unwrap();
    assert_eq!(after.legacy.sources, before.legacy.sources);
    assert_eq!(after.legacy.source_models, before.legacy.source_models);
    assert_eq!(after.legacy.source_accounts, before.legacy.source_accounts);
    assert_eq!(
        after.legacy.free_legacy_members,
        before.legacy.free_legacy_members
    );
    assert_eq!(after.connections.total, 1);

    let (status, _) = send(&restarted, "GET", "/api/v1/sources", Value::Null).await;
    assert_eq!(status, StatusCode::GONE);
    let (status, _) = chat(&restarted, "legacy-model@src_old").await;
    assert_eq!(status, StatusCode::GONE);
    // And the new path still works after the restart.
    let (status, body) = chat(&restarted, "fresh-model").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    mock.abort();
}

#[tokio::test]
async fn syncing_free_prunes_legacy_members_and_collects_connections() {
    let dir = tempfile::tempdir().unwrap();
    let (base, _, mock) = mock_upstream().await;
    let state = context(dir.path());
    seed_legacy_source(&state, "src_old", "free-old", &base);
    state
        .store
        .save_route_group(
            "free",
            None,
            None,
            &[("src_old".into(), "free-old".into(), 1)],
            1,
        )
        .unwrap();
    seed_connection(
        &state,
        "pc_free",
        &base,
        &[("free-new", true), ("paid", false)],
        true,
    );
    gateway_control::groups::sync_free_group(&state).unwrap();
    let members = state.store.route_group_members("free").unwrap();
    assert_eq!(
        members,
        vec![("pc_free".to_owned(), "free-new".to_owned(), 1)],
        "{members:?}"
    );
    // The retained row itself is still there for audit — only the group changed.
    assert_eq!(state.store.retirement_preview().unwrap().legacy.sources, 1);
    assert_eq!(
        state
            .store
            .retirement_preview()
            .unwrap()
            .legacy
            .free_legacy_members,
        0
    );
    mock.abort();
}

/// Dragging members of the automatic `free` group is a real edit, not a
/// transient one: `sync_free_group` may append newly eligible models and prune
/// vanished ones, but it must not re-sort what the operator put in order. The
/// doc comment promised this; nothing enforced it.
#[tokio::test]
async fn syncing_free_keeps_an_operator_reordered_member_list() {
    let dir = tempfile::tempdir().unwrap();
    let (base, _, mock) = mock_upstream().await;
    let state = context(dir.path());
    // Catalogue order is a, b. The operator dragged b in front of a.
    seed_connection(
        &state,
        "pc_free",
        &base,
        &[("free-a", true), ("free-b", true), ("paid", false)],
        true,
    );
    state
        .store
        .save_route_group(
            "free",
            None,
            None,
            &[
                ("pc_free".into(), "free-b".into(), 1),
                ("pc_free".into(), "free-a".into(), 1),
            ],
            1,
        )
        .unwrap();
    // A connection added later contributes free-c: it joins at the end.
    seed_connection(&state, "pc_more", &base, &[("free-c", true)], true);
    gateway_control::groups::sync_free_group(&state).unwrap();
    let members = state.store.route_group_members("free").unwrap();
    assert_eq!(
        members,
        vec![
            ("pc_free".to_owned(), "free-b".to_owned(), 1),
            ("pc_free".to_owned(), "free-a".to_owned(), 1),
            ("pc_more".to_owned(), "free-c".to_owned(), 1),
        ],
        "sync must keep the reordered prefix and only append: {members:?}"
    );
    mock.abort();
}
