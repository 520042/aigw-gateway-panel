//! The MCP server (`POST /mcp`): JSON-RPC over Streamable HTTP.
//!
//! The properties worth pinning are protocol honesty: `initialize` advertises
//! only tools, a notification gets the transport's 202, an unknown method is a
//! JSON-RPC error, and a tool failure comes back **inside** the result so the
//! caller's agent can see it. Tool execution itself still happens only because a
//! client asked for it, in the isolated package host.
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::{packages::InstalledPackage, Store};
use serde_json::{json, Value};
use std::{path::PathBuf, process::Command, sync::Arc};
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

fn tarball(source: &str) -> Vec<u8> {
    let enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut b = tar::Builder::new(enc);
    let mut h = tar::Header::new_gnu();
    h.set_size(source.len() as u64);
    h.set_mode(0o644);
    h.set_entry_type(tar::EntryType::Regular);
    b.append_data(&mut h, "package/index.mjs", source.as_bytes())
        .unwrap();
    let mut enc = b.into_inner().unwrap();
    std::io::Write::flush(&mut enc).unwrap();
    enc.finish().unwrap()
}

fn package(id: &str, name: &str, kind: &str, bytes: &[u8]) -> InstalledPackage {
    InstalledPackage {
        id: id.into(),
        package: name.into(),
        version: "1.0.0".into(),
        integrity: "sha512-test".into(),
        sha256: "a".repeat(64),
        size_bytes: bytes.len() as u64,
        installed_at: gateway_domain::now_ms(),
        active: true,
        disabled_at: None,
        manifest: json!({"provider_ids": ["demo"], "kind": kind}).to_string(),
        files: json!(["package/index.mjs"]).to_string(),
    }
}

fn host_binary() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let debug = exe.parent().unwrap().parent().unwrap();
    debug.join(format!(
        "gateway-provider-host{}",
        std::env::consts::EXE_SUFFIX
    ))
}

fn node_and_host() -> Option<PathBuf> {
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("node unavailable; skipping");
        return None;
    }
    let host = host_binary();
    if !host.is_file() {
        eprintln!("host binary missing; skipping");
        return None;
    }
    std::env::set_var("GATEWAY_PROVIDER_HOST", &host);
    Some(host)
}

const TOOLS: &str = r#"
export const T = async () => ({
  tool: {
    echo: { description: "Echo the text", args: {}, execute: async (args) => "echo:" + (args.text ?? "") },
  },
});
"#;

async fn rpc(state: &GatewayContext, body: Value) -> (StatusCode, Value) {
    rpc_with(state, body, None).await
}

async fn rpc_with(
    state: &GatewayContext,
    body: Value,
    version: Option<&str>,
) -> (StatusCode, Value) {
    let key = state.store.create_key("mcp-test").unwrap().1;
    let mut builder = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {key}"));
    if let Some(version) = version {
        builder = builder.header("mcp-protocol-version", version);
    }
    let response = router(state.clone())
        .oneshot(builder.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn initialize_advertises_tools_and_nothing_it_cannot_provide() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (status, body) = rpc(
        &state,
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["jsonrpc"], "2.0");
    assert_eq!(body["id"], 1);
    assert_eq!(body["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(
        body["result"]["capabilities"]["tools"]["listChanged"],
        false
    );
    // Resources and prompts are not declared: answering their list methods with
    // an empty array would claim the capability.
    assert!(body["result"]["capabilities"].get("resources").is_none());
    assert!(body["result"]["capabilities"].get("prompts").is_none());
    assert_eq!(body["result"]["serverInfo"]["name"], "gateway-next");
}

#[tokio::test]
async fn an_unknown_or_missing_revision_still_gets_a_usable_answer() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (_, body) = rpc(
        &state,
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}),
    )
    .await;
    // The latest this build speaks is offered; the client decides whether it can
    // proceed rather than being handed a version that does not exist.
    assert_eq!(body["result"]["protocolVersion"], "2025-06-18");
    let (_, body) = rpc(
        &state,
        json!({"jsonrpc":"2.0","id":2,"method":"initialize","params":{}}),
    )
    .await;
    assert_eq!(body["result"]["protocolVersion"], "2025-06-18");
}

#[tokio::test]
async fn a_notification_is_accepted_with_no_body() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (status, body) = rpc(
        &state,
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(body, Value::Null);
}

#[tokio::test]
async fn an_unknown_method_and_a_malformed_request_are_json_rpc_errors() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (status, body) = rpc(
        &state,
        json!({"jsonrpc":"2.0","id":7,"method":"resources/list"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["error"]["code"], -32601, "{body}");
    assert_eq!(body["id"], 7);

    let (_, body) = rpc(&state, json!({"jsonrpc":"1.0","id":8,"method":"ping"})).await;
    assert_eq!(body["error"]["code"], -32600, "{body}");

    let (_, body) = rpc(&state, json!(["batch"])).await;
    assert_eq!(body["error"]["code"], -32600, "{body}");

    let request = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header(
            "authorization",
            format!("Bearer {}", state.store.create_key("k").unwrap().1),
        )
        .body(Body::from("{not json"))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["error"]["code"], -32700, "{body}");
}

#[tokio::test]
async fn a_revision_header_this_build_does_not_speak_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (status, body) = rpc_with(
        &state,
        json!({"jsonrpc":"2.0","id":1,"method":"ping"}),
        Some("1999-01-01"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], -32600);
    // A supported one passes.
    let (status, body) = rpc_with(
        &state,
        json!({"jsonrpc":"2.0","id":1,"method":"ping"}),
        Some("2025-06-18"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"], json!({}));
}

#[tokio::test]
async fn get_is_refused_because_there_is_nothing_to_push() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let request = Request::builder()
        .method("GET")
        .uri("/mcp")
        .header("host", "localhost")
        .header("accept", "text/event-stream")
        .header(
            "authorization",
            format!("Bearer {}", state.store.create_key("k").unwrap().1),
        )
        .body(Body::empty())
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(response.headers().get("allow").unwrap(), "POST");
}

#[tokio::test]
async fn tools_are_listed_and_called_through_the_isolated_host() {
    if node_and_host().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let bytes = tarball(TOOLS);
    state
        .store
        .insert_installed_package(&package("pkg_t", "calc-tools", "tools", &bytes), &bytes)
        .unwrap();

    let (status, body) = rpc(
        &state,
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let tools = body["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1, "{body}");
    assert_eq!(tools[0]["name"], "calc-tools_echo");
    assert_eq!(tools[0]["description"], "Echo the text");
    // The package declares example args, not a schema, so the schema is open.
    assert_eq!(tools[0]["inputSchema"]["type"], "object");
    assert_eq!(tools[0]["inputSchema"]["additionalProperties"], true);

    let (status, body) = rpc(
        &state,
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"calc-tools_echo","arguments":{"text":"hi"}}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["isError"], false);
    assert_eq!(body["result"]["content"][0]["type"], "text");
    assert_eq!(body["result"]["content"][0]["text"], "echo:hi");
}

/// Magpie names a tool `<short>_<tool>`, with the short name being the registry
/// alias (`@magpie-community/tools-calc` is `calc`), and serves the server at
/// `/mcp/magpie/tools`. Both are matched here so a configuration copied from its
/// docs works verbatim.
#[tokio::test]
async fn a_scoped_package_uses_magpies_short_name_and_address() {
    if node_and_host().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let bytes = tarball(TOOLS);
    state
        .store
        .insert_installed_package(
            &package("pkg_calc", "@magpie-community/tools-calc", "tools", &bytes),
            &bytes,
        )
        .unwrap();

    let (status, body) = rpc(
        &state,
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let tools = body["result"]["tools"].as_array().unwrap();
    assert_eq!(tools[0]["name"], "calc_echo", "{body}");

    // The short name the list shows runs the tool…
    let (_, body) = rpc(
        &state,
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"calc_echo","arguments":{"text":"hi"}}}),
    )
    .await;
    assert_eq!(body["result"]["content"][0]["text"], "echo:hi");
    // …and the full package name still does, for an older configuration.
    let (_, body) = rpc(
        &state,
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"@magpie-community/tools-calc_echo","arguments":{"text":"hi"}}}),
    )
    .await;
    assert_eq!(body["result"]["content"][0]["text"], "echo:hi");

    // Magpie's own address answers the same protocol.
    let key = state.store.create_key("mcp-test").unwrap().1;
    let request = Request::builder()
        .method("POST")
        .uri("/mcp/magpie/tools")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {key}"))
        .body(Body::from(
            json!({"jsonrpc":"2.0","id":9,"method":"initialize","params":{"protocolVersion":"2025-06-18"}})
                .to_string(),
        ))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["result"]["serverInfo"]["name"], "gateway-next");
}

#[tokio::test]
async fn a_tool_failure_is_reported_in_the_result_not_as_a_protocol_error() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (status, body) = rpc(
        &state,
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"nope_missing","arguments":{}}}),
    )
    .await;
    // JSON-RPC level success: the *tool call* failed, and the caller's agent has
    // to see that and decide what to do.
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["isError"], true);
    assert_eq!(body["result"]["content"][0]["text"], "TOOL_NOT_FOUND");

    let (_, body) = rpc(
        &state,
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{}}),
    )
    .await;
    assert_eq!(body["error"]["code"], -32602, "{body}");
}

#[tokio::test]
async fn the_endpoint_needs_a_client_key_like_the_other_client_entries() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let request = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({"jsonrpc":"2.0","id":1,"method":"ping"}).to_string(),
        ))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["error"]["code"], "ACCESS_KEY_REQUIRED");
}
