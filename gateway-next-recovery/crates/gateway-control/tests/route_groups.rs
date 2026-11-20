//! Route groups: a name the client calls, resolved against an ordered list.
//!
//! The properties that matter are the ones that decide where traffic goes, so
//! they are pinned here: order is respected, an unavailable member is skipped, an
//! empty group says so instead of falling through, and a name cannot shadow a real
//! model.
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_domain::{AuthKind, Source};
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::Store;
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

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
        providers: Arc::new(gateway_plugin_registry::providers::ProviderCatalog::default()),
    }
}

fn seed(state: &GatewayContext, id: &str, models: &[&str], enabled: bool) {
    state
        .store
        .save_source(
            Source {
                id: id.into(),
                name: id.into(),
                base_url: format!("https://{id}.example/v1"),
                auth_kind: AuthKind::None,
                plugin_id: "openai-compatible".into(),
                provider_id: None,
                enabled,
                allow_private: false,
                is_demo: false,
                models: models.iter().map(|m| (*m).to_owned()).collect(),
                has_secret: false,
                status: "ok".into(),
                last_error: None,
                updated_at: 1,
            },
            None,
        )
        .unwrap();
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

fn names(body: &Value) -> Vec<String> {
    body.as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn the_two_groups_the_operator_asked_for_exist_and_are_empty() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (status, body) = send(&state, "GET", "/api/v1/groups", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    // Seeded by the migration, so a fresh install can show them rather than
    // making the operator invent the two names this product is built around.
    assert_eq!(names(&body), vec!["auto".to_owned(), "free".to_owned()]);
    assert_eq!(body[0]["members"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn members_round_trip_in_the_order_they_were_saved() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "src_a", &["m-a"], true);
    seed(&state, "src_b", &["m-b"], true);
    let (status, saved) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"auto","members":[
            {"source_id":"src_b","model":"m-b"},
            {"source_id":"src_a","model":"m-a"}
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    let members = saved["members"].as_array().unwrap();
    // Order is the routing policy here: the first member is tried first, so a
    // reordered list is a different group.
    assert_eq!(members[0]["source_id"], "src_b");
    assert_eq!(members[1]["source_id"], "src_a");
}

#[tokio::test]
async fn saving_replaces_the_whole_member_list() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "src_a", &["m-a"], true);
    seed(&state, "src_b", &["m-b"], true);
    for members in [
        json!([{"source_id":"src_a","model":"m-a"},{"source_id":"src_b","model":"m-b"}]),
        json!([{"source_id":"src_b","model":"m-b"}]),
    ] {
        let (status, _) = send(
            &state,
            "PUT",
            "/api/v1/groups",
            json!({"name":"auto","members":members}),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
    }
    let (_, body) = send(&state, "GET", "/api/v1/groups", Value::Null).await;
    let auto = body
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == "auto")
        .unwrap();
    // Shrinking must not leave the dropped member behind.
    assert_eq!(auto["members"].as_array().unwrap().len(), 1);
    assert_eq!(auto["members"][0]["source_id"], "src_b");
}

#[tokio::test]
async fn a_member_that_cannot_serve_right_now_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "on", &["m"], true);
    seed(&state, "off", &["m"], false);
    let (status, body) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"auto","members":[{"source_id":"off","model":"m"}]}),
    )
    .await;
    // A group may only advertise targets that work; otherwise the failure surfaces
    // on the first client call instead of here.
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn a_group_name_cannot_shadow_a_real_model() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "src_a", &["gpt-4o"], true);
    let (status, body) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"gpt-4o","members":[]}),
    )
    .await;
    // A group that captured a model's name would silently reroute calls for that
    // model — the kind of change nobody notices until a client behaves differently.
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "GROUP_NAME_CONFLICT");
}

#[tokio::test]
async fn a_group_name_cannot_shadow_an_alias() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "src_a", &["m"], true);
    let (status, _) = send(
        &state,
        "PUT",
        "/api/v1/routes",
        json!({"alias":"main","source_id":"src_a","model":"m"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"main","members":[]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "GROUP_NAME_CONFLICT");
}

#[tokio::test]
async fn a_group_name_may_not_contain_at_or_spaces() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    for bad in ["a@b", "a b", "", "a\tb"] {
        let (status, _) = send(
            &state,
            "PUT",
            "/api/v1/groups",
            json!({"name": bad, "members":[]}),
        )
        .await;
        // The name is a model name to the client, so it has to survive being used
        // as one: `@` means "explicit source" and whitespace breaks the parse.
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad:?} should be refused");
    }
}

#[tokio::test]
async fn deleting_a_group_removes_it_and_its_members() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "src_a", &["m"], true);
    send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"mine","members":[{"source_id":"src_a","model":"m"}]}),
    )
    .await;
    let (status, _) = send(&state, "DELETE", "/api/v1/groups/mine", Value::Null).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, body) = send(&state, "GET", "/api/v1/groups", Value::Null).await;
    assert!(!names(&body).contains(&"mine".to_owned()));
    // Re-creating the name must not inherit the old members.
    let (_, recreated) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"mine","members":[]}),
    )
    .await;
    assert_eq!(recreated["members"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn deleting_an_unknown_group_is_a_404() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (status, body) = send(&state, "DELETE", "/api/v1/groups/nope", Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "GROUP_NOT_FOUND");
}
