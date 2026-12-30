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

fn seed(state: &GatewayContext, id: &str, models: &[&str], enabled: bool) -> String {
    let connection_id = format!("pc_{id}");
    let now = 1;
    let catalogue: Vec<ProviderConnectionModel> = models
        .iter()
        .map(|model| ProviderConnectionModel {
            model: (*model).to_owned(),
            display_name: None,
            owned_by: None,
            context_window: None,
            max_output_tokens: None,
            modalities: vec!["text".into()],
            reasoning: false,
            free: model.to_ascii_lowercase().contains("free"),
            rate: 0.0,
            cost: None,
            status: "available".into(),
            fetched_at: Some(now),
            first_seen_at: now,
            last_seen_at: now,
        })
        .collect();
    // A re-seed models a catalogue refresh: keep the connection, replace its
    // model list. This is what the old helper did with `save_source`.
    if state
        .store
        .provider_connection(&connection_id)
        .unwrap()
        .is_some()
    {
        state
            .store
            .replace_provider_connection_models(&connection_id, &catalogue)
            .unwrap();
        return connection_id;
    }
    state
        .store
        .create_provider_connection(
            &ProviderConnection {
                id: connection_id.clone(),
                provider_id: "demo".into(),
                display_name: id.into(),
                site: None,
                implementation_kind: "first_party".into(),
                implementation_id: Some("openai-compatible".into()),
                package_name: None,
                package_version: None,
                package_sha256: None,
                execution_fingerprint: None,
                base_url: Some(format!("https://{id}.example/v1")),
                allow_private: false,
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

/// The ids `/v1/models` advertises to a client key.
async fn model_ids(state: &GatewayContext, token: &str) -> Vec<String> {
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

fn names(body: &Value) -> Vec<String> {
    body.as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// A second provider serving the same model: found groups require two provider
/// ids, not two connections of one provider.
fn seed_provider(state: &GatewayContext, id: &str, provider: &str, models: &[&str]) -> String {
    let connection_id = format!("pc_{id}");
    let now = 1;
    let catalogue: Vec<ProviderConnectionModel> = models
        .iter()
        .map(|model| ProviderConnectionModel {
            model: (*model).to_owned(),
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
        })
        .collect();
    state
        .store
        .create_provider_connection(
            &ProviderConnection {
                id: connection_id.clone(),
                provider_id: provider.into(),
                display_name: id.into(),
                site: None,
                implementation_kind: "first_party".into(),
                implementation_id: Some("openai-compatible".into()),
                package_name: None,
                package_version: None,
                package_sha256: None,
                execution_fingerprint: None,
                base_url: Some(format!("https://{id}.example/v1")),
                allow_private: false,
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
            {"source_id":"pc_src_b","model":"m-b"},
            {"source_id":"pc_src_a","model":"m-a"}
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    let members = saved["members"].as_array().unwrap();
    // Order is the routing policy here: the first member is tried first, so a
    // reordered list is a different group.
    assert_eq!(members[0]["source_id"], "pc_src_b");
    assert_eq!(members[1]["source_id"], "pc_src_a");
}

#[tokio::test]
async fn saving_replaces_the_whole_member_list() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "src_a", &["m-a"], true);
    seed(&state, "src_b", &["m-b"], true);
    for members in [
        json!([{"source_id":"pc_src_a","model":"m-a"},{"source_id":"pc_src_b","model":"m-b"}]),
        json!([{"source_id":"pc_src_b","model":"m-b"}]),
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
    assert_eq!(auto["members"][0]["source_id"], "pc_src_b");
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
        json!({"name":"auto","members":[{"source_id":"pc_off","model":"m"}]}),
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
        json!({"alias":"main","source_id":"pc_src_a","model":"m"}),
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
        json!({"name":"mine","members":[{"source_id":"pc_src_a","model":"m"}]}),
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

/// A model with `free` in its name is collected into the `free` group automatically.
///
/// The operator asked for exactly this: "后续带free的都要自动归集进去". The group is
/// seeded by the migration, so this runs against a real store rather than a mock.
#[tokio::test]
async fn free_models_are_collected_into_the_free_group() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(
        &state,
        "lane",
        &["plain-model", "some-free-model", "FREE-upper"],
        true,
    );
    gateway_control::groups::sync_free_group(&state).unwrap();
    let (_, body) = send(&state, "GET", "/api/v1/groups", Value::Null).await;
    let free = body
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == "free")
        .expect("the migration seeds a free group");
    let models: Vec<&str> = free["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| member["model"].as_str().unwrap())
        .collect();
    assert!(models.contains(&"some-free-model"), "{models:?}");
    assert!(
        models.contains(&"FREE-upper"),
        "case-insensitive: {models:?}"
    );
    assert!(!models.contains(&"plain-model"), "not free: {models:?}");
}

/// Collection appends, never reorders what the operator arranged, and never puts
/// back a member they removed. This test used to assert the opposite for the
/// removal ("a later collection adds the missing member"); that was the defect
/// T1.4 exists to fix, not a contract worth keeping.
#[tokio::test]
async fn collection_keeps_the_manual_order_and_respects_removals() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "lane", &["a-free", "b-free"], true);
    gateway_control::groups::sync_free_group(&state).unwrap();
    // The operator keeps only b-free: a deliberate removal, not a reorder.
    let (_, reordered) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"free","members":[{"source_id":"pc_lane","model":"b-free"}]}),
    )
    .await;
    assert_eq!(reordered["members"].as_array().unwrap().len(), 1);
    gateway_control::groups::sync_free_group(&state).unwrap();
    let (_, body) = send(&state, "GET", "/api/v1/groups", Value::Null).await;
    let free = body
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == "free")
        .unwrap();
    let models: Vec<&str> = free["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| member["model"].as_str().unwrap())
        .collect();
    assert_eq!(
        models,
        vec!["b-free"],
        "a removed member must not be re-collected: {models:?}"
    );

    // The explicit restore puts it back after the existing member, preserving the
    // order the operator arranged.
    let (status, _) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"free","members":[
            {"source_id":"pc_lane","model":"b-free"},
            {"source_id":"pc_lane","model":"a-free"}
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    gateway_control::groups::sync_free_group(&state).unwrap();
    let (_, body) = send(&state, "GET", "/api/v1/groups", Value::Null).await;
    let free = body
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == "free")
        .unwrap();
    let models: Vec<&str> = free["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| member["model"].as_str().unwrap())
        .collect();
    assert_eq!(
        models,
        vec!["b-free", "a-free"],
        "restored order: {models:?}"
    );
}

/// A disabled source contributes nothing: advertising its models would fail on use.
#[tokio::test]
async fn a_disabled_source_does_not_feed_the_free_group() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "off", &["off-free"], false);
    gateway_control::groups::sync_free_group(&state).unwrap();
    let (_, body) = send(&state, "GET", "/api/v1/groups", Value::Null).await;
    let free = body
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == "free")
        .unwrap();
    assert_eq!(free["members"].as_array().unwrap().len(), 0);
}

/// A collected member whose model later disappears must not block editing the group.
///
/// Real failure this pins: a source sync replaced its model list, three collected
/// names no longer existed, and every save of the `free` group was rejected with
/// `INVALID_ROUTE_GROUP` — so the operator could not reorder or remove anything.
/// The auto-collected group drops rows it did not get from the operator; a
/// hand-managed group still refuses an invalid member outright.
#[tokio::test]
async fn a_stale_collected_member_does_not_block_saving_the_free_group() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "lane", &["a-free", "b-free", "c-free"], true);
    gateway_control::groups::sync_free_group(&state).unwrap();
    // A re-sync of that source drops `a-free`.
    seed(&state, "lane", &["b-free", "c-free"], true);
    let (status, body) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"free","members":[
            {"source_id":"pc_lane","model":"a-free"},
            {"source_id":"pc_lane","model":"c-free"},
            {"source_id":"pc_lane","model":"b-free"}
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let models: Vec<&str> = body["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| member["model"].as_str().unwrap())
        .collect();
    assert_eq!(
        models,
        vec!["c-free", "b-free"],
        "stale row dropped: {models:?}"
    );
    // And the collection pass persists that pruning by itself.
    gateway_control::groups::sync_free_group(&state).unwrap();
    let (_, listed) = send(&state, "GET", "/api/v1/groups", Value::Null).await;
    let free = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == "free")
        .unwrap();
    assert_eq!(free["members"].as_array().unwrap().len(), 2);
}

/// A hand-managed group keeps refusing a member that is not callable.
#[tokio::test]
async fn a_manual_group_still_refuses_an_invalid_member() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "lane", &["real-model"], true);
    let (status, body) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"hand","members":[{"source_id":"pc_lane","model":"gone-model"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "INVALID_ROUTE_GROUP");
}

/// A member the operator removed from `free` stays removed across the next
/// automatic collection. Before the exclusion record it was appended again on
/// every source save/sync, so the removal lasted only until the next edit.
#[tokio::test]
async fn a_removed_free_member_is_not_re_added_by_the_next_sync() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "lane", &["free-a", "free-b"], true);
    gateway_control::groups::sync_free_group(&state).unwrap();
    let (status, saved) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"free","members":[{"source_id":"pc_lane","model":"free-a"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    // The same trigger the source handlers run after an edit.
    gateway_control::groups::sync_free_group(&state).unwrap();
    let (_, groups) = send(&state, "GET", "/api/v1/groups", Value::Null).await;
    let free = groups
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["name"] == "free")
        .unwrap();
    let models: Vec<&str> = free["members"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["model"].as_str())
        .collect();
    assert_eq!(models, vec!["free-a"]);
    // The eligible count is what the console would show if the list were capped:
    // the removed member is not "eligible but hidden", it is not wanted.
    assert_eq!(free["eligible"], 1);
}

/// Re-adding the member through the editor is the explicit restore: it clears
/// the exclusion, so the collector may keep it from then on.
#[tokio::test]
async fn re_adding_a_free_member_clears_the_exclusion() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "lane", &["free-a", "free-b"], true);
    gateway_control::groups::sync_free_group(&state).unwrap();
    let (status, _) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"free","members":[{"source_id":"pc_lane","model":"free-a"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"free","members":[
            {"source_id":"pc_lane","model":"free-a"},
            {"source_id":"pc_lane","model":"free-b"}
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    gateway_control::groups::sync_free_group(&state).unwrap();
    let (_, groups) = send(&state, "GET", "/api/v1/groups", Value::Null).await;
    let free = groups
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["name"] == "free")
        .unwrap();
    assert_eq!(free["members"].as_array().unwrap().len(), 2);
    assert_eq!(
        state.store.route_group_exclusions("free").unwrap().len(),
        0,
        "an explicit restore must clear the recorded removal"
    );
}

/// `auto` and `free` are named by clients; deleting them from the console used
/// to leave the routing contract and the page disagreeing about what exists.
#[tokio::test]
async fn system_groups_cannot_be_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    for name in ["auto", "free"] {
        let (status, body) = send(
            &state,
            "DELETE",
            &format!("/api/v1/groups/{name}"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{name}");
        assert_eq!(body["error"]["code"], "SYSTEM_GROUP_PROTECTED");
    }
}

/// A custom group is created empty, then deleted; that is the whole lifecycle
/// the console exposes and it must not require a member to exist first.
#[tokio::test]
async fn a_custom_group_can_be_created_empty_and_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (status, body) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"hand-made","description":"mine","members":[]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["members"].as_array().unwrap().len(), 0);
    let (status, _) = send(&state, "DELETE", "/api/v1/groups/hand-made", Value::Null).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

/// A connection that cannot present a credential contributes nothing to the
/// collected group: a member that always answers `source_secret_missing` is not
/// an available route.
#[tokio::test]
async fn an_unbound_credential_source_does_not_feed_the_free_group() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    state
        .store
        .create_provider_connection(
            &ProviderConnection {
                id: "pc_unbound".into(),
                provider_id: "demo".into(),
                display_name: "unbound".into(),
                site: None,
                implementation_kind: "first_party".into(),
                implementation_id: Some("openai-compatible".into()),
                package_name: None,
                package_version: None,
                package_sha256: None,
                execution_fingerprint: None,
                base_url: Some("https://unbound.example/v1".into()),
                allow_private: false,
                auth_kind: "api_key".into(),
                credential_ref: None,
                capabilities: vec!["chat".into(), "models".into()],
                enabled: true,
                status: "unconfigured".into(),
                last_error: None,
                revision: 1,
                created_at: 1,
                updated_at: 1,
                checkin_enabled: true,
            },
            None,
        )
        .unwrap();
    state
        .store
        .replace_provider_connection_models(
            "pc_unbound",
            &[ProviderConnectionModel {
                model: "needs-key-free".into(),
                display_name: None,
                owned_by: None,
                context_window: None,
                max_output_tokens: None,
                modalities: vec!["text".into()],
                reasoning: false,
                free: true,
                rate: 0.0,
                cost: None,
                status: "available".into(),
                fetched_at: Some(1),
                first_seen_at: 1,
                last_seen_at: 1,
            }],
        )
        .unwrap();
    gateway_control::groups::sync_free_group(&state).unwrap();
    let (_, body) = send(&state, "GET", "/api/v1/groups", Value::Null).await;
    let free = body
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == "free")
        .unwrap();
    assert_eq!(free["members"].as_array().unwrap().len(), 0);
}

/// The candidates a group passed over are recorded, so "why was this member not
/// used" has an answer that is not a guess.
///
/// Only configured candidates are recorded: a group's members and an alias
/// chain's targets. Walking every connection to explain why nine hundred of them
/// do not serve some model would bury the one line an operator needs.
#[tokio::test]
async fn a_group_request_records_the_members_it_passed_over() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "src_a", &["m-a"], true);
    seed(&state, "src_b", &["m-a"], true);
    let (status, saved) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"auto","members":[
            {"source_id":"pc_src_a","model":"m-a"},
            {"source_id":"pc_src_b","model":"m-a"}
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");

    // A catalogue refresh can take a model away after the group was saved; the
    // save refuses an uncallable member, so this is how the state arises.
    state
        .store
        .replace_provider_connection_models("pc_src_b", &[])
        .unwrap();

    // The chosen member's host does not resolve, so the call fails — but the
    // selection already happened, and that is what the skip trace describes.
    let (_, body) = send(
        &state,
        "POST",
        "/api/v1/chat/completions",
        json!({"model":"auto","messages":[{"role":"user","content":"hi"}]}),
    )
    .await;
    let request_id = body["error"]["request_id"]
        .as_str()
        .expect("a failed call still names its request");

    let (status, skips) = send(
        &state,
        "GET",
        &format!("/api/v1/requests/{request_id}/skips"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{skips}");
    let rows = skips.as_array().unwrap();
    // Two rows now, and they say different things:
    //
    //   * pc_src_b was never a candidate — it lost the model, so selection never
    //     tried it;
    //   * pc_src_a *was* tried, failed to resolve its host, and is recorded as a
    //     passed-over attempt. Before failover existed this second row did not
    //     exist, and "why did my request fail" had no answer beyond the one
    //     selection line.
    assert_eq!(
        rows.len(),
        2,
        "one selection skip, one failed attempt: {skips}"
    );
    assert_eq!(rows[0]["source_id"], "pc_src_b");
    assert_eq!(rows[0]["reason"], "model_not_offered");
    assert_eq!(rows[1]["source_id"], "pc_src_a");
    assert_eq!(rows[1]["reason"], "source_dns_failed");
}

/// The model picker needs one list of every model, with the groups that already
/// use it. Loading one connection's models at a time was the reason a 30-connection
/// setup required opening each connection to find a model.
#[tokio::test]
async fn the_model_catalogue_carries_models_and_their_group_membership() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "src_a", &["m-a", "free-m"], true);
    seed(&state, "src_b", &["m-b"], false);
    let (status, _) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"mine","members":[{"source_id":"pc_src_a","model":"m-a"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = send(&state, "GET", "/api/v1/model-catalogue", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let connections = body["connections"].as_array().unwrap();
    assert_eq!(connections.len(), 2, "{body}");
    let a = connections
        .iter()
        .find(|row| row["id"] == "pc_src_a")
        .unwrap();
    assert_eq!(a["enabled"], true);
    let m = a["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["model"] == "m-a")
        .unwrap();
    assert_eq!(m["in_groups"][0]["name"], "mine");
    assert_eq!(m["in_groups"][0]["position"], 0);
    let free = a["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["model"] == "free-m")
        .unwrap();
    assert_eq!(free["free"], true);
    // A switched-off connection is still listed (with enabled=false): the
    // directory is a catalogue, not a routing verdict.
    let b = connections
        .iter()
        .find(|row| row["id"] == "pc_src_b")
        .unwrap();
    assert_eq!(b["enabled"], false);
}

/// A group is callable by its bare name and by the canonical `group/<name>`
/// reference. `/v1/models` advertises the canonical one so an agent can find it.
#[tokio::test]
async fn a_group_is_advertised_by_its_canonical_ref() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "src_a", &["m-a"], true);
    let (status, _) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"mine","members":[{"source_id":"pc_src_a","model":"m-a"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, token) = state.store.create_key("test").unwrap();
    let request = Request::builder()
        .method("GET")
        .uri("/v1/models")
        .header("host", "localhost")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    let ids: Vec<&str> = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["id"].as_str())
        .collect();
    assert!(ids.contains(&"group/mine"), "{body}");
}

/// Found groups are opt-in. When on, a model served by two provider ids becomes
/// `auto-<model>` and is advertised as `group/auto-<model>`.
#[tokio::test]
async fn found_groups_are_opt_in_and_callable_by_group_ref() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed_provider(&state, "src_alpha", "alpha", &["shared-model"]);
    seed_provider(&state, "src_beta", "beta", &["shared-model"]);
    let (status, off) = send(&state, "GET", "/api/v1/groups/found", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{off}");
    assert_eq!(off["on"], false);
    assert_eq!(off["groups"].as_array().unwrap().len(), 0);
    let (status, on) = send(&state, "POST", "/api/v1/groups/found", json!({"on":true})).await;
    assert_eq!(status, StatusCode::OK, "{on}");
    assert_eq!(on["on"], true);
    let groups = on["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 1, "{on}");
    assert_eq!(groups[0]["name"], "auto-shared-model");
    assert_eq!(groups[0]["ref"], "group/auto-shared-model");
    assert_eq!(groups[0]["providers"], 2);
    assert_eq!(groups[0]["members"].as_array().unwrap().len(), 2);
    let (_, token) = state.store.create_key("test").unwrap();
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
    let ids: Vec<&str> = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["id"].as_str())
        .collect();
    assert!(ids.contains(&"group/auto-shared-model"), "{body}");
}

/// A switched-off group keeps its members and place but a call naming it is
/// refused (GROUP_DISABLED), rather than falling through to a model of that name.
#[tokio::test]
async fn a_switched_off_group_is_refused_not_rerouted() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "src_a", &["m-a"], true);
    let (status, _) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"mine","members":[{"source_id":"pc_src_a","model":"m-a"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = send(
        &state,
        "POST",
        "/api/v1/groups/mine/switch",
        json!({"on":false}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["enabled"], false);
    let (_, listed) = send(&state, "GET", "/api/v1/groups", Value::Null).await;
    let mine = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == "mine")
        .unwrap();
    assert_eq!(mine["enabled"], false);
    // Its members are untouched: switching off is not a delete.
    assert_eq!(mine["members"].as_array().unwrap().len(), 1);
    let (status, error) = send(
        &state,
        "POST",
        "/api/v1/chat/completions",
        json!({"model":"mine","messages":[{"role":"user","content":"hi"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(error["error"]["code"], "GROUP_DISABLED", "{error}");
    // And it is no longer advertised.
    let (_, token) = state.store.create_key("test").unwrap();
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
    let ids: Vec<&str> = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["id"].as_str())
        .collect();
    assert!(!ids.contains(&"group/mine"), "{body}");
}

/// The order endpoint moves the named groups first and leaves the rest after
/// them, so a partial list cannot make a group disappear from the list.
#[tokio::test]
async fn saving_the_group_order_keeps_groups_the_list_does_not_name() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "src_a", &["m-a"], true);
    for name in ["one", "two", "three"] {
        let (status, _) = send(
            &state,
            "PUT",
            "/api/v1/groups",
            json!({"name":name,"members":[{"source_id":"pc_src_a","model":"m-a"}]}),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
    }
    let (status, body) = send(
        &state,
        "POST",
        "/api/v1/groups/order",
        json!({"order":["three"]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, listed) = send(&state, "GET", "/api/v1/groups", Value::Null).await;
    let names: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|group| group["name"].as_str())
        .collect();
    assert_eq!(names.first(), Some(&"three"), "{listed}");
    assert_eq!(names.len(), 5, "auto, free and the three created: {listed}");
    let (status, _) = send(
        &state,
        "POST",
        "/api/v1/groups/order",
        json!({"order":["missing"]}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// A found group can be switched off by name, and a provider can be skipped so
/// its models stop feeding every found group. Both survive a reload.
#[tokio::test]
async fn found_groups_switch_and_skip_are_persisted() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed_provider(&state, "src_alpha", "alpha", &["shared-model", "solo"]);
    seed_provider(&state, "src_beta", "beta", &["shared-model", "other"]);
    let (status, on) = send(&state, "POST", "/api/v1/groups/found", json!({"on":true})).await;
    assert_eq!(status, StatusCode::OK, "{on}");
    assert_eq!(on["groups"].as_array().unwrap().len(), 1, "{on}");
    let (status, off) = send(
        &state,
        "POST",
        "/api/v1/groups/found/auto-shared-model/switch",
        json!({"on":false}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{off}");
    assert_eq!(off["groups"].as_array().unwrap().len(), 0, "{off}");
    assert_eq!(off["off"][0], "auto-shared-model", "{off}");
    let (_, reloaded) = send(&state, "GET", "/api/v1/groups/found", Value::Null).await;
    assert_eq!(
        reloaded["groups"].as_array().unwrap().len(),
        0,
        "{reloaded}"
    );
    let (status, back) = send(
        &state,
        "POST",
        "/api/v1/groups/found/auto-shared-model/switch",
        json!({"on":true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{back}");
    assert_eq!(back["groups"].as_array().unwrap().len(), 1, "{back}");
    // Skipping one of the two providers leaves a single provider, so the group
    // stops being found: two provider ids are the threshold.
    let (status, skipped) = send(
        &state,
        "POST",
        "/api/v1/groups/found",
        json!({"on":true,"skip":["beta"]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{skipped}");
    assert_eq!(skipped["groups"].as_array().unwrap().len(), 0, "{skipped}");
    assert_eq!(skipped["skip"][0], "beta", "{skipped}");
    let (_, after) = send(&state, "GET", "/api/v1/groups/found", Value::Null).await;
    assert_eq!(after["skip"][0], "beta", "{after}");
    assert!(
        after["skippable"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == "beta" && row["skipped"] == true),
        "{after}"
    );
}

/// A group exported as text names providers, not connection ids, and imports
/// back on the same machine; a member this machine cannot serve is reported.
#[tokio::test]
async fn a_group_exports_as_provider_names_and_imports_back() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "src_a", &["m-a"], true);
    seed(&state, "src_b", &["m-b"], true);
    let (status, _) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"mine","members":[
            {"source_id":"pc_src_a","model":"m-a","weight":2},
            {"source_id":"pc_src_b","model":"m-b"}
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, shared) = send(&state, "GET", "/api/v1/groups/mine/share", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{shared}");
    assert_eq!(shared["format"], "gateway-next/route-group");
    // The connection id is this database's row; only the provider id travels.
    let text = shared.to_string();
    assert!(!text.contains("pc_src_a"), "a connection id leaked: {text}");
    assert_eq!(shared["members"][0]["provider"], "demo");
    assert_eq!(shared["members"][0]["weight"], 2);
    // Import under a new name: members resolve by provider id.
    let mut renamed = shared.clone();
    renamed["name"] = json!("imported");
    let (status, imported) = send(
        &state,
        "POST",
        "/api/v1/groups/import",
        json!({"text": renamed.to_string()}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{imported}");
    assert_eq!(imported["members"], 2, "{imported}");
    assert_eq!(
        imported["missing"].as_array().unwrap().len(),
        0,
        "{imported}"
    );
    let (_, listed) = send(&state, "GET", "/api/v1/groups", Value::Null).await;
    let imported = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == "imported")
        .unwrap();
    assert_eq!(imported["members"].as_array().unwrap().len(), 2);
    // A name that is taken is refused unless replace is set.
    let (status, error) = send(
        &state,
        "POST",
        "/api/v1/groups/import",
        json!({"text": shared.to_string()}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(error["error"]["code"], "GROUP_NAME_TAKEN");
    let (status, replaced) = send(
        &state,
        "POST",
        "/api/v1/groups/import",
        json!({"text": shared.to_string(), "replace": true}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{replaced}");
    assert_eq!(replaced["replaced"], true);
    // A member naming a provider this machine does not serve is reported.
    let mut absent = shared.clone();
    absent["name"] = json!("partial");
    absent["members"] = json!([{ "provider": "ghost", "model": "nope", "weight": 1 }]);
    let (status, partial) = send(
        &state,
        "POST",
        "/api/v1/groups/import",
        json!({"text": absent.to_string()}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{partial}");
    assert_eq!(partial["members"], 0);
    assert_eq!(partial["missing"][0]["provider"], "ghost");
    // A copy is independent of its source.
    let (status, copied) = send(
        &state,
        "POST",
        "/api/v1/groups/mine/copy",
        json!({"name":"mine-copy"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{copied}");
    assert_eq!(
        copied["name"], "mine-copy",
        "the answer names the copy: {copied}"
    );
    let (_, listed) = send(&state, "GET", "/api/v1/groups", Value::Null).await;
    let copy = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == "mine-copy")
        .unwrap();
    assert_eq!(copy["members"].as_array().unwrap().len(), 2);
}

/// A pattern member covers models published later; a pattern matching nothing is
/// reported as such, not as an empty group.
#[tokio::test]
async fn a_pattern_member_picks_up_models_published_later() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "src_a", &["glm-5", "glm-5.3", "kimi-k3"], true);
    let (status, saved) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"by-pattern","members":[],"patterns":[
            {"pattern":"demo/glm-*","weight":2}
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    assert_eq!(saved["patterns"][0]["pattern"], "demo/glm-*");
    let (status, plan) = send(&state, "GET", "/api/v1/groups/by-pattern/plan", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    let models: Vec<&str> = plan["members"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|member| member["model"].as_str())
        .collect();
    assert_eq!(models.len(), 2, "{plan}");
    assert!(models.contains(&"glm-5"), "{plan}");
    assert!(models.contains(&"glm-5.3"), "{plan}");
    assert!(!models.contains(&"kimi-k3"), "{plan}");
    assert_eq!(plan["patterns"][0]["matched"], 2, "{plan}");
    // A model added to the connection later joins without editing the group.
    seed(
        &state,
        "src_a",
        &["glm-5", "glm-5.3", "kimi-k3", "glm-6"],
        true,
    );
    let (_, replanned) = send(&state, "GET", "/api/v1/groups/by-pattern/plan", Value::Null).await;
    let later: Vec<&str> = replanned["members"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|member| member["model"].as_str())
        .collect();
    assert!(later.contains(&"glm-6"), "{replanned}");
    // A pattern that matches nothing says so instead of "empty group".
    let (status, _) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"nothing-matches","members":[],"patterns":[{"pattern":"ghost/none-*"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, error) = send(
        &state,
        "POST",
        "/api/v1/chat/completions",
        json!({"model":"nothing-matches","messages":[{"role":"user","content":"hi"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(error["error"]["code"], "GROUP_PATTERN_NO_MATCH", "{error}");
    // A malformed pattern is refused at save time.
    let (status, error) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"bad-pattern","members":[],"patterns":[{"pattern":"no-slash"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["error"]["code"], "INVALID_GROUP_PATTERN");
}

/// A paused member keeps its order and weight but the planner skips it.
#[tokio::test]
async fn a_paused_member_keeps_its_place_but_is_not_planned() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "src_a", &["m-a"], true);
    seed(&state, "src_b", &["m-b"], true);
    let (status, saved) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"mine","members":[
            {"source_id":"pc_src_a","model":"m-a","enabled":false},
            {"source_id":"pc_src_b","model":"m-b"}
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    assert_eq!(saved["members"][0]["enabled"], false);
    assert_eq!(saved["members"][0]["weight"], 1);
    assert_eq!(saved["members"][1]["enabled"], true);
    let (_, listed) = send(&state, "GET", "/api/v1/groups", Value::Null).await;
    let mine = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == "mine")
        .unwrap();
    assert_eq!(mine["members"][0]["enabled"], false);
    let (status, plan) = send(&state, "GET", "/api/v1/groups/mine/plan", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    let members = plan["members"].as_array().unwrap();
    assert_eq!(members.len(), 1, "{plan}");
    assert_eq!(members[0]["model"], "m-b");
}

/// A nested group contributes its members where the reference stands, and a
/// member paused inside it stays paused when reached through the outer group.
#[tokio::test]
async fn nested_groups_expand_in_place_and_keep_their_own_pauses() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "src_a", &["m-a"], true);
    seed(&state, "src_b", &["m-b"], true);
    seed(&state, "src_c", &["m-c"], true);
    let (status, inner) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"inner","members":[
            {"source_id":"pc_src_a","model":"m-a"},
            {"source_id":"pc_src_b","model":"m-b","enabled":false}
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{inner}");
    let (status, outer) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"outer","members":[
            {"source_id":"pc_src_c","model":"m-c"}
        ],"nested":[{"name":"inner"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{outer}");
    assert_eq!(outer["nested"][0]["name"], "inner", "{outer}");

    let (status, plan) = send(&state, "GET", "/api/v1/groups/outer/plan", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    let models: Vec<&str> = plan["members"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|member| member["model"].as_str())
        .collect();
    // Own member first, then the inner group in place; the paused m-b does not
    // appear at all, exactly as it would if outer listed it directly.
    assert_eq!(models, vec!["m-c", "m-a"], "{plan}");
    assert_eq!(plan["nested"][0]["name"], "inner", "{plan}");

    // A switched-off inner group contributes nothing: "off" must not leak into
    // an outer group. The reference itself stays, so switching it back on
    // restores the members without an edit.
    let (status, _) = send(
        &state,
        "POST",
        "/api/v1/groups/inner/switch",
        json!({"on":false}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, quiet) = send(&state, "GET", "/api/v1/groups/outer/plan", Value::Null).await;
    let models: Vec<&str> = quiet["members"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|member| member["model"].as_str())
        .collect();
    assert_eq!(models, vec!["m-c"], "{quiet}");
    let (_, listed) = send(&state, "GET", "/api/v1/groups", Value::Null).await;
    let outer = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == "outer")
        .unwrap();
    assert_eq!(outer["nested"][0]["name"], "inner", "{listed}");
}

/// Two groups may not contain each other, and a group may not contain itself.
/// A cycle would leave neither group a first member to try.
#[tokio::test]
async fn a_nesting_cycle_is_refused_at_save_time() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (status, _) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"a","members":[]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"b","members":[]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, saved) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"a","members":[],"nested":[{"name":"b"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    let (status, error) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"b","members":[],"nested":[
            {"name":"a"},
            {"name":"b"}
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["error"]["code"], "GROUP_NESTING_CYCLE", "{error}");
    // Self-nesting is the same rule and is named the same way.
    let (status, error) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"b","members":[],"nested":[{"name":"b"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["error"]["code"], "GROUP_NESTING_CYCLE", "{error}");
    // Neither refusal wrote anything: b still has no nested group.
    let (_, listed) = send(&state, "GET", "/api/v1/groups", Value::Null).await;
    let b = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == "b")
        .unwrap();
    assert_eq!(b["nested"].as_array().unwrap().len(), 0, "{listed}");
    // A name that does not exist is refused rather than stored as a dead link.
    let (status, error) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"b","members":[],"nested":[{"name":"ghost"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["error"]["code"], "GROUP_NESTED_MISSING", "{error}");
}

/// The chain may be eight groups deep; a ninth reference is refused at save
/// time instead of being silently dropped at plan time.
#[tokio::test]
async fn nesting_is_capped_at_eight_levels() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "src", &["m"], true);
    // d8 is the innermost, holding a real member. d7 nests d8, ..., d0 nests d1:
    // d0 is eight levels deep, which is allowed.
    for index in (0..=8).rev() {
        let members = if index == 8 {
            json!([{"source_id":"pc_src","model":"m"}])
        } else {
            json!([])
        };
        let nested = if index == 8 {
            json!([])
        } else {
            json!([{"name": format!("d{}", index + 1)}])
        };
        let (status, saved) = send(
            &state,
            "PUT",
            "/api/v1/groups",
            json!({"name": format!("d{index}"), "members": members, "nested": nested}),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "d{index}: {saved}");
    }
    let (status, plan) = send(&state, "GET", "/api/v1/groups/d0/plan", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    assert_eq!(plan["members"][0]["model"], "m", "{plan}");
    // A new group nesting d0 would be the ninth level.
    let (status, error) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"too-deep","members":[],"nested":[{"name":"d0"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["error"]["code"], "GROUP_NESTING_TOO_DEEP", "{error}");
}

/// A shared group names its inner groups, never inlines them. Importing on a
/// machine that has the inner group reproduces the reference; a machine that
/// lacks it reports the gap instead of flattening or failing the whole import.
#[tokio::test]
async fn nested_groups_travel_by_name_and_resolve_on_import() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "src_a", &["m-a"], true);
    seed(&state, "src_b", &["m-b"], true);
    let (status, _) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"inner","members":[{"source_id":"pc_src_a","model":"m-a"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"outer","members":[
            {"source_id":"pc_src_b","model":"m-b"}
        ],"nested":[{"name":"inner","weight":2}],"patterns":[{"pattern":"demo/glm-*"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, shared) = send(&state, "GET", "/api/v1/groups/outer/share", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{shared}");
    assert_eq!(shared["nested"][0]["name"], "inner", "{shared}");
    assert_eq!(shared["nested"][0]["weight"], 2, "{shared}");
    assert_eq!(shared["patterns"][0]["pattern"], "demo/glm-*", "{shared}");
    // The inner group's member is not inlined: the outer document must not
    // become a fork of the inner group.
    assert_eq!(shared["members"].as_array().unwrap().len(), 1, "{shared}");

    let mut renamed = shared.clone();
    renamed["name"] = json!("outer-imported");
    let (status, imported) = send(
        &state,
        "POST",
        "/api/v1/groups/import",
        json!({"text": renamed.to_string()}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{imported}");
    assert_eq!(imported["nested"], 1, "{imported}");
    assert_eq!(
        imported["missing_groups"].as_array().unwrap().len(),
        0,
        "{imported}"
    );
    let (_, plan) = send(
        &state,
        "GET",
        "/api/v1/groups/outer-imported/plan",
        Value::Null,
    )
    .await;
    let models: Vec<&str> = plan["members"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|member| member["model"].as_str())
        .collect();
    assert_eq!(models, vec!["m-b", "m-a"], "{plan}");

    // A machine without the inner group still gets the outer group, with the
    // gap reported by name.
    let mut orphan = shared.clone();
    orphan["name"] = json!("outer-orphan");
    orphan["nested"] = json!([{ "name": "not-here", "weight": 1 }]);
    let (status, imported) = send(
        &state,
        "POST",
        "/api/v1/groups/import",
        json!({"text": orphan.to_string()}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{imported}");
    assert_eq!(imported["nested"], 0, "{imported}");
    assert_eq!(imported["missing_groups"][0]["name"], "not-here");
}

/// A copy behaves like its source, including patterns and nested references; a
/// delete removes references to the deleted group rather than leaving dead names.
#[tokio::test]
async fn copying_keeps_patterns_and_nesting_and_deleting_clears_references() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "src_a", &["m-a", "glm-5"], true);
    let (status, _) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"inner","members":[{"source_id":"pc_src_a","model":"m-a"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"outer","members":[],"nested":[{"name":"inner"}],
               "patterns":[{"pattern":"demo/glm-*"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, copied) = send(
        &state,
        "POST",
        "/api/v1/groups/outer/copy",
        json!({"name":"outer-copy"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{copied}");
    assert_eq!(copied["nested"][0]["name"], "inner", "{copied}");
    assert_eq!(copied["patterns"][0]["pattern"], "demo/glm-*", "{copied}");
    let (_, plan) = send(&state, "GET", "/api/v1/groups/outer-copy/plan", Value::Null).await;
    let models: Vec<&str> = plan["members"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|member| member["model"].as_str())
        .collect();
    assert!(models.contains(&"m-a"), "{plan}");
    assert!(models.contains(&"glm-5"), "{plan}");

    let (status, _) = send(&state, "DELETE", "/api/v1/groups/inner", Value::Null).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, listed) = send(&state, "GET", "/api/v1/groups", Value::Null).await;
    for name in ["outer", "outer-copy"] {
        let group = listed
            .as_array()
            .unwrap()
            .iter()
            .find(|group| group["name"] == name)
            .unwrap();
        assert_eq!(
            group["nested"].as_array().unwrap().len(),
            0,
            "{name} still names a deleted group: {listed}"
        );
    }
}

/// `/v1/models` advertises what a call can reach, not what the group lists
/// directly: a group holding only another group is still callable and must be
/// discoverable, and one whose inner group is switched off is not.
#[tokio::test]
async fn a_nested_only_group_is_advertised_and_hides_when_the_inner_is_off() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    seed(&state, "src", &["m"], true);
    let (status, _) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"inner","members":[{"source_id":"pc_src","model":"m"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"outer","members":[],"nested":[{"name":"inner"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, token) = state.store.create_key("test").unwrap();
    let ids = model_ids(&state, &token).await;
    assert!(ids.contains(&"group/inner".to_owned()), "{ids:?}");
    assert!(ids.contains(&"group/outer".to_owned()), "{ids:?}");
    let (status, _) = send(
        &state,
        "POST",
        "/api/v1/groups/inner/switch",
        json!({"on":false}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let ids = model_ids(&state, &token).await;
    assert!(!ids.contains(&"group/inner".to_owned()), "{ids:?}");
    assert!(
        !ids.contains(&"group/outer".to_owned()),
        "nothing is reachable through a switched-off inner group: {ids:?}"
    );
}
