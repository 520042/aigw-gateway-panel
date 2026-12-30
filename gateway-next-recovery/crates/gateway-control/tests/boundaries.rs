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
        // A test context has no catalogue unless the case is about one.
        providers: Arc::new(gateway_plugin_registry::providers::ProviderCatalog::default()),
        allowances: Arc::default(),
        routing_cursors: Arc::default(),
        progress: Arc::default(),
        otlp: None,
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

#[tokio::test]
async fn an_imported_account_gets_a_package_ref_when_a_matching_package_is_installed() {
    use gateway_storage::packages::InstalledPackage;
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let bytes = b"not a real package";
    let installed = InstalledPackage {
        id: "pkg_demo".into(),
        package: "demo-provider".into(),
        version: "1.0.0".into(),
        integrity: "sha512-test".into(),
        sha256: "a".repeat(64),
        size_bytes: bytes.len() as u64,
        installed_at: 1,
        active: true,
        disabled_at: None,
        manifest: json!({"magpie": {"providers": ["demo-auth"]}}).to_string(),
        files: "[]".into(),
    };
    state
        .store
        .insert_installed_package(&installed, bytes)
        .unwrap();
    let response = router(state.clone())
        .oneshot(
            req("/api/v1/subscriptions/import")
                .method("POST")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "provider": "demo-auth",
                        "name": "Demo imported",
                        "credential": {"type":"oauth","access":"a-token","refresh":"r-token","expires": 9999999999999_i64}
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    // The metadata response never carries credential material; the package ref
    // is verified through the refresh endpoint: with a package ref the request
    // reaches the package's `auth.refresh` (which cannot run for this fixture)
    // and reports PACKAGE_REFRESH_UNAVAILABLE rather than the generic
    // SUBSCRIPTION_NOT_REFRESHABLE.
    let list: serde_json::Value = serde_json::from_slice(
        &to_bytes(
            router(state.clone())
                .oneshot(req("/api/v1/subscriptions").body(Body::empty()).unwrap())
                .await
                .unwrap()
                .into_body(),
            64 * 1024,
        )
        .await
        .unwrap(),
    )
    .unwrap();
    let id = list[0]["id"].as_str().unwrap();
    let response = router(state.clone())
        .oneshot(
            req(&format!("/api/v1/subscriptions/{id}/refresh"))
                .method("POST")
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        value["error"]["code"], "PACKAGE_REFRESH_UNAVAILABLE",
        "{value:?}"
    );
}

#[tokio::test]
async fn an_account_can_be_imported_with_its_package_sign_in_shape() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    // A reference app's OAuth entry: the package loader receives the shape it
    // expects (`{type:"oauth",access,refresh}`), extras kept for refreshes.
    let response = router(state.clone())
        .oneshot(
            req("/api/v1/subscriptions/import")
                .method("POST")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "provider": "qoder-cn",
                        "name": "Qoder CN (imported)",
                        "credential": {"access": "a-token", "refresh": "r-token", "expires": 123, "deviceToken": "d-token", "uid": "u-1"}
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(value["platform"], "qoder-cn");
    assert_eq!(value["name"], "Qoder CN (imported)");
    assert_eq!(value["expires_at"], 123);
    assert_eq!(value["status"], "unknown");

    let response = router(state.clone())
        .oneshot(req("/api/v1/subscriptions").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    let list: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["platform"], "qoder-cn");

    // An API key entry.
    let response = router(state.clone())
        .oneshot(
            req("/api/v1/subscriptions/import")
                .method("POST")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"provider": "agnes", "credential": {"key": "k-token"}}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);

    // Importing the same account again repairs its credential in place: one
    // row, the same identity, and a sign-in shape that now carries metadata.
    let response = router(state.clone())
        .oneshot(
            req("/api/v1/subscriptions/import")
                .method("POST")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "provider": "agnes",
                        "credential": {"key": "k-token", "metadata": {"consoleToken": "https://example.invalid/v1"}}
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response = router(state.clone())
        .oneshot(req("/api/v1/subscriptions").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    let list: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(list.as_array().unwrap().len(), 2);

    // An entry that is neither a key nor an access token is refused, not stored
    // as an empty account.
    let response = router(state.clone())
        .oneshot(
            req("/api/v1/subscriptions/import")
                .method("POST")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"provider": "agnes", "credential": {"metadata": {}}}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(value["error"]["code"], "CREDENTIAL_INVALID");

    let response = router(state)
        .oneshot(
            req("/api/v1/subscriptions/import")
                .method("POST")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"provider": "Not A Provider", "credential": {"key": "k"}}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}
