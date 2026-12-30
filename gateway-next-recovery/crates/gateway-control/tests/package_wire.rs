//! A package that speaks Anthropic Messages gets an Anthropic request, and its
//! stream comes back as OpenAI chunks.
//!
//! Kiro's plugin answers `/messages` only and refuses `/chat/completions`; the
//! gateway used to send the OpenAI shape to every package, so the connection
//! synced and then failed every chat with the plugin's own 404. The wire is
//! declared by the model's `api.npm` and stored beside the catalogue row.
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_domain::ProviderConnectionModel;
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::{packages::InstalledPackage, Store};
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

fn tarball() -> Vec<u8> {
    let files = [
        (
            "package.json",
            r#"{"name":"wire-demo","version":"1.0.0","main":"./index.mjs"}"#,
        ),
        (
            "index.mjs",
            r#"
export const Demo = async () => ({
  provider: { id: "demo" },
  config: async (cfg) => {
    cfg.provider.demo = {
      api: "https://api.example.invalid",
      npm: "@ai-sdk/anthropic",
      models: {
        "messages-model": { name: "Messages" },
        "chat-model": { name: "Chat" },
        "openai-stream": { name: "OpenAI stream" },
      },
    };
  },
  auth: {
    methods: [],
    loader: async () => ({
      baseURL: "https://api.example.invalid",
      fetch: async (input, init = {}) => {
        const url = typeof input === "string" ? input : input.url;
        if (!/\/messages$/.test(new URL(url).pathname)) {
          const body = init.body ? JSON.parse(String(init.body)) : {};
          if (body.model === "openai-stream") {
            return new Response(
              'data: {"id":"x","object":"chat.completion.chunk","model":"openai-stream","choices":[{"index":0,"delta":{"content":"pong"},"finish_reason":null}]}\n\n' +
              'data: {"id":"x","object":"chat.completion.chunk","model":"openai-stream","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":7,"completion_tokens":2,"total_tokens":9}}\n\n' +
              'data: [DONE]\n\n',
              { status: 200, headers: { "content-type": "text/event-stream" } },
            );
          }
          return new Response(JSON.stringify({ error: "only Messages" }), {
            status: 404,
            headers: { "content-type": "application/json" },
          });
        }
        return new Response(
          'event: message_start\ndata: {"type":"message_start","message":{"usage":{"input_tokens":3}}}\n\n' +
          'event: content_block_delta\ndata: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"pong"}}\n\n' +
          'event: message_delta\ndata: {"type":"message_delta","delta":{"stop_reason":"end_turn","usage":{"output_tokens":1}}}\n\n',
          { status: 200, headers: { "content-type": "text/event-stream" } },
        );
      },
    }),
  },
});
"#,
        ),
    ];
    let enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut b = tar::Builder::new(enc);
    for (name, source) in files {
        let mut h = tar::Header::new_gnu();
        h.set_size(source.len() as u64);
        h.set_mode(0o644);
        h.set_entry_type(tar::EntryType::Regular);
        b.append_data(&mut h, format!("package/{name}"), source.as_bytes())
            .unwrap();
    }
    let mut enc = b.into_inner().unwrap();
    std::io::Write::flush(&mut enc).unwrap();
    enc.finish().unwrap()
}

fn model(id: &str) -> ProviderConnectionModel {
    ProviderConnectionModel {
        model: id.into(),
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
    }
}

fn seed(state: &GatewayContext) -> String {
    let bytes = tarball();
    let package = InstalledPackage {
        id: "pkg_wire".into(),
        package: "wire-demo".into(),
        version: "1.0.0".into(),
        integrity: "sha512-test".into(),
        sha256: "a".repeat(64),
        size_bytes: bytes.len() as u64,
        installed_at: gateway_domain::now_ms(),
        active: true,
        disabled_at: None,
        manifest: json!({ "kind": "provider", "provider_ids": ["demo"] }).to_string(),
        files: json!(["package/index.mjs"]).to_string(),
    };
    state
        .store
        .insert_installed_package(&package, &bytes)
        .unwrap();
    let connection = gateway_domain::ProviderConnection {
        id: "pc_wire".into(),
        provider_id: "demo".into(),
        display_name: "Wire".into(),
        site: None,
        implementation_kind: "package".into(),
        implementation_id: None,
        package_name: Some("wire-demo".into()),
        package_version: Some("1.0.0".into()),
        package_sha256: Some("a".repeat(64)),
        execution_fingerprint: Some("fp".into()),
        base_url: None,
        allow_private: false,
        auth_kind: "none".into(),
        credential_ref: None,
        capabilities: vec!["chat".into(), "models".into()],
        enabled: true,
        status: "ready".into(),
        last_error: None,
        revision: 1,
        created_at: 1,
        updated_at: 1,
        checkin_enabled: false,
    };
    state
        .store
        .create_provider_connection(&connection, None)
        .unwrap();
    state
        .store
        .replace_provider_connection_models(
            "pc_wire",
            &[
                model("messages-model"),
                model("chat-model"),
                model("openai-stream"),
            ],
        )
        .unwrap();
    // Only one model declares the Anthropic wire; the other must keep the
    // OpenAI path and be refused by this package's own fetch.
    state
        .store
        .replace_package_model_wires("pc_wire", &[("messages-model".into(), "anthropic".into())])
        .unwrap();
    state.store.create_key("wire-test").unwrap().1
}

async fn chat(
    state: &GatewayContext,
    key: &str,
    model: &str,
    stream: bool,
) -> (StatusCode, Vec<u8>) {
    let body = json!({
        "model": model,
        "messages": [{ "role": "user", "content": "hi" }],
        "stream": stream,
    });
    let request = Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {key}"))
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (status, bytes.to_vec())
}

#[tokio::test]
async fn disabling_a_pinned_package_version_withdraws_it_without_removing_its_catalogue() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let key = seed(&state);
    let mut successor = state.store.installed_package("pkg_wire").unwrap().unwrap();
    successor.id = "pkg_successor".into();
    successor.version = "2.0.0".into();
    successor.active = false;
    state
        .store
        .insert_installed_package(&successor, &[])
        .unwrap();
    state
        .store
        .activate_installed_package(&successor.id)
        .unwrap();
    state
        .store
        .save_route_group(
            "wired",
            None,
            None,
            &[("pc_wire".into(), "messages-model".into(), 1)],
            1,
        )
        .unwrap();

    async fn call(
        state: &GatewayContext,
        key: &str,
        method: &str,
        path: &str,
    ) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", "localhost")
            .header("authorization", format!("Bearer {key}"))
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .unwrap();
        let response = router(state.clone()).oneshot(req).await.unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }

    let list = |body: Value| -> Vec<String> {
        body["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let (status, body) = call(&state, &key, "GET", "/v1/models").await;
    assert_eq!(status, StatusCode::OK);
    let before = list(body);
    assert!(before.iter().any(|id| id == "messages-model@pc_wire"));
    assert!(before.iter().any(|id| id == "group/wired"));

    let (status, body) = call(
        &state,
        &key,
        "POST",
        "/api/v1/market/packages/pkg_wire/disable",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "disabled");
    assert!(
        state
            .store
            .installed_package("pkg_successor")
            .unwrap()
            .unwrap()
            .active
    );
    let (status, body) = call(&state, &key, "GET", "/v1/models").await;
    assert_eq!(status, StatusCode::OK);
    let after = list(body);
    assert!(!after
        .iter()
        .any(|id| id.ends_with("@pc_wire") || id == "group/wired"));
    assert_eq!(
        state
            .store
            .provider_connection_models("pc_wire")
            .unwrap()
            .len(),
        3
    );

    let (status, body) = chat(&state, &key, "messages-model@pc_wire", false).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["error"]["code"],
        "PACKAGE_DISABLED"
    );
    let (status, _) = chat(&state, &key, "group/wired", false).await;
    assert!(!status.is_success());
    for record in state.store.requests().unwrap() {
        assert!(state.store.request_attempts(&record.id).unwrap().is_empty());
    }
    for operation in ["sync", "checkin", "usage/refresh"] {
        let (status, body) = call(
            &state,
            &key,
            "POST",
            &format!("/api/v1/provider-connections/pc_wire/{operation}"),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{operation}: {body}");
        assert_eq!(body["error"]["code"], "PACKAGE_DISABLED");
    }
}

#[tokio::test]
async fn an_anthropic_package_model_is_called_with_messages_and_folded_for_openai() {
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node unavailable; skipping");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let key = seed(&state);

    // Non-streaming: the OpenAI client receives one completion, not the vendor's
    // Messages envelope.
    let (status, body) = chat(&state, &key, "messages-model", false).await;
    let value: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["choices"][0]["message"]["content"], "pong");
    assert_eq!(value["choices"][0]["finish_reason"], "stop");
    let record = record_for(&state, "messages-model", false, "success");
    assert_eq!(record.status_code, StatusCode::OK.as_u16(), "{record:?}");
    assert_eq!(record.usage.input_tokens, Some(3), "{record:?}");
    assert_eq!(record.usage.output_tokens, Some(1), "{record:?}");
    assert_eq!(record.error_code, None, "{record:?}");

    // Streaming: each Anthropic event leaves as an OpenAI chunk.
    let (status, body) = chat(&state, &key, "messages-model", true).await;
    let text = String::from_utf8_lossy(&body);
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(text.contains("\"content\":\"pong\""), "{text}");
    assert!(text.contains("[DONE]"), "{text}");
    assert!(!text.contains("content_block_delta"), "{text}");
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    let record = record_for(&state, "messages-model", true, "success");
    assert_eq!(record.usage.input_tokens, Some(3), "{record:?}");
    assert_eq!(record.usage.output_tokens, Some(1), "{record:?}");

    // An OpenAI-shaped package stream carries usage in its terminal chunk; the
    // request record must show those tokens, not zero.
    let (status, body) = chat(&state, &key, "openai-stream", true).await;
    let text = String::from_utf8_lossy(&body);
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(text.contains("pong"), "{text}");
    assert!(text.contains("[DONE]"), "{text}");
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    let record = record_for(&state, "openai-stream", true, "success");
    assert_eq!(record.usage.input_tokens, Some(7), "{record:?}");
    assert_eq!(record.usage.output_tokens, Some(2), "{record:?}");

    // The other model has no wire row, so it keeps the OpenAI path this package
    // refuses. That proves the row is what selects the shape, not the package.
    let (status, body) = chat(&state, &key, "chat-model", false).await;
    let text = String::from_utf8_lossy(&body);
    assert_eq!(status, StatusCode::NOT_FOUND, "{text}");
    assert!(text.contains("only Messages"), "{text}");
    let record = record_for(&state, "chat-model", false, "error");
    assert_eq!(
        record.status_code,
        StatusCode::NOT_FOUND.as_u16(),
        "{record:?}"
    );
    assert_eq!(
        record.error_code.as_deref(),
        Some("UPSTREAM_PACKAGE_REFUSED"),
        "{record:?}"
    );
}

/// The request history record for one model, wire stream flag and status. Package
/// calls used to be recorded as `cancelled 499` whatever the answer was.
fn record_for(
    state: &GatewayContext,
    model: &str,
    stream: bool,
    status: &str,
) -> gateway_domain::RequestRecord {
    state
        .store
        .requests()
        .unwrap()
        .into_iter()
        .find(|record| record.model == model && record.stream == stream && record.status == status)
        .unwrap_or_else(|| panic!("no {status} record for {model} stream={stream}"))
}
