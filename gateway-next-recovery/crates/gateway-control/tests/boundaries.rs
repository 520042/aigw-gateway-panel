use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::Store;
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
        // A test context has no catalogue unless the case is about one.
        providers: Arc::new(gateway_plugin_registry::providers::ProviderCatalog::default()),
    }
}
fn req(uri: &str) -> axum::http::request::Builder {
    Request::builder().uri(uri).header("host", "localhost:8830")
}

#[tokio::test]
async fn host_origin_and_access_key_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let app = router(state.clone());
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .header("host", "untrusted.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let response = app
        .clone()
        .oneshot(
            req("/api/v1/health")
                .header("origin", "https://evil.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let response = app
        .clone()
        .oneshot(
            req("/api/v1/health")
                .header("origin", "http://localhost:8830")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response = app
        .clone()
        .oneshot(req("/v1/models").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let (_, token) = state.store.create_key("test").unwrap();
    let response = app
        .oneshot(
            req("/v1/models")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn management_and_client_tokens_are_not_interchangeable() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = context(dir.path());
    state.admin_token = Some(Arc::new("long-test-admin-token-123456".into()));
    let (_, token) = state.store.create_key("test").unwrap();
    let app = router(state);
    let response = app
        .clone()
        .oneshot(
            req("/api/v1/health")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let response = app
        .clone()
        .oneshot(
            req("/api/v1/health")
                .header("x-gateway-admin", "long-test-admin-token-123456")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response = app
        .oneshot(
            req("/v1/models")
                .header("authorization", "Bearer long-test-admin-token-123456")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn invalid_chat_is_structured_and_unknown_features_are_not_silently_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let app = router(context(dir.path()));
    for input in [
        "invalid-json",
        r#"{"model":"test","messages":[{"role":"user","content":"hello"}],"tools":[{}]}"#,
    ] {
        let response = app
            .clone()
            .oneshot(
                req("/api/v1/chat/completions")
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(Body::from(input))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = to_bytes(response.into_body(), 4096).await.unwrap();
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["error"]["code"], "INVALID_CHAT_REQUEST");
    }
}

/// Builds a `SourceInput` body with an optional explicit plugin binding.
fn source_body(plugin_id: Option<&str>) -> String {
    let binding = plugin_id
        .map(|id| format!(",\"plugin_id\":\"{id}\""))
        .unwrap_or_default();
    format!(
        r#"{{"name":"bound","base_url":"https://example.example/v1","auth_kind":"none"{binding},
            "enabled":true,"models":["m"]}}"#
    )
}

async fn create_source(state: &GatewayContext, plugin_id: Option<&str>) -> (StatusCode, String) {
    let response = router(state.clone())
        .oneshot(
            req("/api/v1/sources")
                .method("POST")
                .header("content-type", "application/json")
                .body(Body::from(source_body(plugin_id)))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    (status, String::from_utf8_lossy(&body).into_owned())
}

#[tokio::test]
async fn plugin_binding_defaults_to_builtin_and_rejects_unknown_plugins() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());

    // Omitted binding: the built-in adapter, so existing clients are unaffected.
    let (status, body) = create_source(&state, None).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let saved: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(saved["plugin_id"], "openai-compatible");

    // A named plugin that is not registered must fail loudly rather than fall
    // back to the built-in adapter.
    let (status, body) = create_source(&state, Some("not-installed")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let error: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(error["error"]["code"], "PLUGIN_NOT_AVAILABLE");
    assert_eq!(state.store.sources().unwrap().len(), 1);

    // An already registered plugin id is accepted and stored verbatim.
    let (status, body) = create_source(&state, Some("openai-compatible")).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let saved: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(saved["plugin_id"], "openai-compatible");
}

#[tokio::test]
async fn updating_a_source_without_a_plugin_keeps_the_existing_binding() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (status, body) = create_source(&state, Some("openai-compatible")).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let saved: serde_json::Value = serde_json::from_str(&body).unwrap();
    let id = saved["id"].as_str().unwrap().to_owned();

    // An edit that never mentions the plugin must not silently rebind it.
    let response = router(state.clone())
        .oneshot(
            req(&format!("/api/v1/sources/{id}"))
                .method("PUT")
                .header("content-type", "application/json")
                .body(Body::from(source_body(None)))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let updated: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 64 * 1024).await.unwrap()).unwrap();
    assert_eq!(updated["plugin_id"], "openai-compatible");
}

#[tokio::test]
async fn chat_refuses_a_source_whose_plugin_is_not_registered() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    // Write the binding directly: the API rejects it, but an older database, a
    // removed manifest, or a downgrade can still present one.
    let mut source = source_from_body();
    source.plugin_id = "removed-plugin".into();
    state.store.save_source(source, None).unwrap();

    let response = router(state)
        .oneshot(
            req("/api/v1/chat/completions")
                .method("POST")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"model":"m@bound","stream":false,"messages":[{"role":"user","content":"hi"}]}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = to_bytes(response.into_body(), 4096).await.unwrap();
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(value["error"]["code"], "PLUGIN_NOT_AVAILABLE");
}

fn source_from_body() -> gateway_domain::Source {
    gateway_domain::Source {
        id: "bound".into(),
        name: "bound".into(),
        base_url: "https://example.example/v1".into(),
        auth_kind: gateway_domain::AuthKind::None,
        plugin_id: "openai-compatible".into(),
        provider_id: None,
        enabled: true,
        allow_private: false,
        is_demo: false,
        models: vec!["m".into()],
        has_secret: false,
        status: "untested".into(),
        last_error: None,
        updated_at: 1,
    }
}

#[tokio::test]
async fn plugin_list_reports_the_catalog_without_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let response = router(state)
        .oneshot(req("/api/v1/plugins").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let plugins = value["plugins"].as_array().unwrap();
    assert_eq!(plugins.len(), 1);
    assert_eq!(plugins[0]["id"], "openai-compatible");
    assert_eq!(plugins[0]["built_in"], true);
    assert_eq!(plugins[0]["chat"], true);
    assert_eq!(value["skipped"].as_array().unwrap().len(), 0);
    assert_eq!(plugins[0]["runnable"], true);
    assert_eq!(plugins[0]["auth_schema"]["fields"][0]["binding"], "secret");
    assert_eq!(
        plugins[0]["source_schema"]["fields"][0]["binding"],
        "base_url"
    );
    assert_eq!(plugins[0]["name_i18n"]["default"], plugins[0]["name"]);
}

fn with_descriptor(
    mut state: GatewayContext,
    descriptor: gateway_plugin_api::PluginDescriptor,
) -> GatewayContext {
    let mut plugins = PluginCatalog::with_builtins();
    plugins
        .register(gateway_plugin_registry::PluginRegistration::new(descriptor))
        .unwrap();
    state.plugins = Arc::new(plugins);
    state
}

async fn json_request(
    state: &GatewayContext,
    method: &str,
    path: &str,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let response = router(state.clone())
        .oneshot(
            req(path)
                .method(method)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let value =
        serde_json::from_slice(&to_bytes(response.into_body(), 64 * 1024).await.unwrap()).unwrap();
    (status, value)
}

#[tokio::test]
async fn unsupported_runtime_and_schema_never_contact_upstream() {
    use gateway_plugin_api::{AdapterKind, FieldBinding};
    for case in [
        "trusted",
        "sidecar",
        "no_chat",
        "unknown_field",
        "duplicate_binding",
        "missing_base",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut descriptor = gateway_plugin_registry::openai_compatible_descriptor();
        descriptor.id = gateway_plugin_api::PluginId::new("test-plugin").unwrap();
        let expected = match case {
            "trusted" => {
                descriptor.adapter_kind = AdapterKind::Trusted;
                "PLUGIN_RUNTIME_UNSUPPORTED"
            }
            "sidecar" => {
                descriptor.adapter_kind = AdapterKind::Sidecar;
                "PLUGIN_RUNTIME_UNSUPPORTED"
            }
            "no_chat" => {
                descriptor.capabilities.chat = false;
                descriptor.capabilities.streaming = false;
                descriptor.capabilities.tool_calling = false;
                "PLUGIN_RUNTIME_UNSUPPORTED"
            }
            "unknown_field" => {
                descriptor.source_schema.fields[0].id = "unbound_url".into();
                "PLUGIN_SCHEMA_UNSUPPORTED"
            }
            "duplicate_binding" => {
                let mut extra = descriptor.auth_schema.fields[0].clone();
                extra.id = "second_key".into();
                extra.binding = Some(FieldBinding::Secret);
                descriptor.auth_schema.fields.push(extra);
                "PLUGIN_SCHEMA_UNSUPPORTED"
            }
            _ => {
                descriptor.source_schema.fields.remove(0);
                "PLUGIN_SCHEMA_UNSUPPORTED"
            }
        };
        let state = with_descriptor(context(dir.path()), descriptor);
        let mut source = source_from_body();
        source.plugin_id = "test-plugin".into();
        source.base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        source.allow_private = true;
        state.store.save_source(source.clone(), None).unwrap();
        for (path, body) in [
            (
                "/api/v1/chat/completions",
                serde_json::json!({"model":"m@bound","messages":[{"role":"user","content":"hi"}]}),
            ),
            ("/api/v1/sources/bound/sync", serde_json::json!({})),
            (
                "/api/v1/sources/bound/verification",
                serde_json::json!({"models":["m"]}),
            ),
        ] {
            let (_, value) = json_request(&state, "POST", path, body).await;
            assert_eq!(value["error"]["code"], expected, "{case} {path}");
        }
        let (_, value) = json_request(&state, "POST", "/api/v1/sources", serde_json::json!({
            "name":"blocked", "base_url":source.base_url, "auth_kind":"none", "plugin_id":"test-plugin", "allow_private":true
        })).await;
        assert_eq!(value["error"]["code"], expected);
        assert_eq!(state.store.sources().unwrap().len(), 1);
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        let (_, token) = state.store.create_key("models").unwrap();
        let response = router(state.clone())
            .oneshot(
                req("/v1/models")
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let value: serde_json::Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(value["data"], serde_json::json!([]));
    }
}

#[tokio::test]
async fn streaming_and_tool_history_require_plugin_capabilities_before_io() {
    let dir = tempfile::tempdir().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut descriptor = gateway_plugin_registry::openai_compatible_descriptor();
    descriptor.id = gateway_plugin_api::PluginId::new("plain-chat").unwrap();
    descriptor.capabilities.streaming = false;
    descriptor.capabilities.tool_calling = false;
    let state = with_descriptor(context(dir.path()), descriptor);
    let mut source = source_from_body();
    source.plugin_id = "plain-chat".into();
    source.base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    source.allow_private = true;
    state.store.save_source(source, None).unwrap();
    for request in [
        serde_json::json!({"model":"m@bound","stream":true,"messages":[{"role":"user","content":"hi"}]}),
        serde_json::json!({"model":"m@bound","messages":[
            {"role":"assistant","tool_calls":[{"id":"call_1","type":"function","function":{"name":"lookup","arguments":"{}"}}]},
            {"role":"tool","tool_call_id":"call_1","content":"ok"}
        ]}),
        serde_json::json!({"model":"m@bound","messages":[{"role":"user","content":"hi"}],
            "tools":[{"type":"function","function":{"name":"lookup"}}]}),
    ] {
        let (status, value) =
            json_request(&state, "POST", "/api/v1/chat/completions", request).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{value}");
        assert_eq!(value["error"]["code"], "PLUGIN_CAPABILITY_UNSUPPORTED");
    }
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[tokio::test]
async fn model_policy_and_required_secret_are_enforced_on_save_and_execution() {
    let dir = tempfile::tempdir().unwrap();
    let mut descriptor = gateway_plugin_registry::openai_compatible_descriptor();
    descriptor.id = gateway_plugin_api::PluginId::new("restricted").unwrap();
    descriptor.model_policy.allow_custom = false;
    descriptor.model_policy.models = vec!["allowed".into()];
    descriptor.auth_schema.fields[0].required = true;
    let state = with_descriptor(context(dir.path()), descriptor);
    let mut input = serde_json::json!({"name":"restricted","base_url":"https://example.example/v1",
        "auth_kind":"none", "plugin_id":"restricted", "models":["allowed"]});
    let (_, value) = json_request(&state, "POST", "/api/v1/sources", input.clone()).await;
    assert_eq!(value["error"]["code"], "SECRET_REQUIRED");
    input["auth_kind"] = "bearer".into();
    input["secret"] = "fresh".into();
    input["models"] = serde_json::json!(["not-allowed"]);
    let (_, value) = json_request(&state, "POST", "/api/v1/sources", input).await;
    assert_eq!(value["error"]["code"], "PLUGIN_MODEL_NOT_ALLOWED");
    let mut source = source_from_body();
    source.plugin_id = "restricted".into();
    state.store.save_source(source, None).unwrap();
    let (_, value) = json_request(
        &state,
        "POST",
        "/api/v1/chat/completions",
        serde_json::json!({"model":"m@bound","messages":[{"role":"user","content":"hi"}]}),
    )
    .await;
    assert_eq!(value["error"]["code"], "PLUGIN_MODEL_NOT_ALLOWED");
    assert!(state.store.requests().unwrap().is_empty());
}

#[tokio::test]
async fn omitted_secret_retains_only_same_plugin_and_switch_requires_fresh_secret() {
    let dir = tempfile::tempdir().unwrap();
    let mut descriptor = gateway_plugin_registry::openai_compatible_descriptor();
    descriptor.id = gateway_plugin_api::PluginId::new("other-plugin").unwrap();
    let state = with_descriptor(context(dir.path()), descriptor);
    let initial = serde_json::json!({"name":"credential","base_url":"https://example.example/v1",
        "auth_kind":"bearer", "secret":"first-secret", "models":["m"]});
    let (status, saved) = json_request(&state, "POST", "/api/v1/sources", initial.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    let id = saved["id"].as_str().unwrap();
    let path = format!("/api/v1/sources/{id}");
    let mut edit = initial;
    edit.as_object_mut().unwrap().remove("secret");
    // serde Option missing is legal; the unchanged binding keeps the encrypted secret.
    let _: gateway_contracts::SourceInput = serde_json::from_value(edit.clone()).unwrap();
    let (status, value) = json_request(&state, "PUT", &path, edit.clone()).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["has_secret"], true);
    edit["plugin_id"] = "other-plugin".into();
    let (_, value) = json_request(&state, "PUT", &path, edit.clone()).await;
    assert_eq!(value["error"]["code"], "SECRET_REENTRY_REQUIRED");
    edit["secret"] = "fresh-secret".into();
    let (status, value) = json_request(&state, "PUT", &path, edit.clone()).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let record = state.store.source(id).unwrap().unwrap();
    assert_eq!(
        state
            .vault
            .decrypt(record.encrypted_secret.as_ref().unwrap(), id)
            .unwrap(),
        "fresh-secret"
    );
    edit["plugin_id"] = "openai-compatible".into();
    edit["auth_kind"] = "none".into();
    edit["clear_secret"] = true.into();
    edit.as_object_mut().unwrap().remove("secret");
    let (status, value) = json_request(&state, "PUT", &path, edit).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["has_secret"], false);
}
