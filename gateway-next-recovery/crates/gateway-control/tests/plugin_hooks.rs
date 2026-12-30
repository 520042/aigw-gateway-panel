//! The plugin hook endpoints and the tools MCP surface, driven end to end
//! through the real isolated host. These are the paths magpie owns via
//! auth.usage / auth.checkin / auth.options / auth.import / tool, so a green
//! compile is not evidence: each is exercised against a package that declares
//! the hook and answers something checkable.
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Json,
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::{packages::InstalledPackage, Store};
use serde_json::{json, Value};
use std::{path::PathBuf, process::Command, sync::Arc};
use tower::ServiceExt;

static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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

async fn call(
    state: &GatewayContext,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "localhost");
    let request = match body {
        Some(b) => builder
            .header("content-type", "application/json")
            .body(Body::from(b.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 512 * 1024).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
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
    if let Some(host) = std::env::var_os("GATEWAY_PROVIDER_HOST") {
        return PathBuf::from(host);
    }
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

/// A provider package declaring usage/checkin/options/import hooks.
const HOOKED: &str = r#"
export const P = async ({ client }) => ({
  provider: { id: "demo" },
  config: async (cfg) => { cfg.provider.demo = { api: "https://api.example.invalid" }; },
  auth: {
    methods: [],
    options: [{ key: "free_first", label: "Free quota first", default: true }],
    usage: async (getAuth) => ({ windows: [{ name: "Credits", used: 40, display: "40 / 100" }],
      actions: [{ id: "top-up", label: "Top up" }, { id: "use-reset", label: "Use a reset", confirm: "Uses one now." }] }),
    action: async (getAuth, provider, { id }) =>
      id === "top-up" ? { url: "https://example.invalid/billing" } : { message: "reset used" },
    checkin: async (getAuth) => ({ outcome: "claimed", credit: 5 }),
    import: async (texts) => texts.map((t) => ({ type: "success", access: t, accountId: "a-" + t })),
  },
});
"#;

fn connection(
    id: &str,
    name: &str,
    version: &str,
    caps: Vec<&str>,
) -> gateway_domain::ProviderConnection {
    gateway_domain::ProviderConnection {
        id: id.into(),
        provider_id: "demo".into(),
        display_name: "Hooked".into(),
        site: None,
        implementation_kind: "package".into(),
        implementation_id: None,
        package_name: Some(name.into()),
        package_version: Some(version.into()),
        package_sha256: Some("a".repeat(64)),
        execution_fingerprint: Some("fp".into()),
        base_url: None,
        allow_private: false,
        auth_kind: "oauth".into(),
        credential_ref: None,
        capabilities: caps.into_iter().map(str::to_owned).collect(),
        enabled: true,
        status: "ready".into(),
        last_error: None,
        revision: 1,
        created_at: 1,
        updated_at: 1,
        checkin_enabled: true,
    }
}

#[tokio::test]
async fn usage_checkin_options_import_run_the_package_hooks() {
    let _lock = ENV_LOCK.lock().await;
    if node_and_host().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let bytes = tarball(HOOKED);
    state
        .store
        .insert_installed_package(&package("pkg_h", "hooked-auth", "provider", &bytes), &bytes)
        .unwrap();
    state
        .store
        .create_provider_connection(
            &connection("pc_h", "hooked-auth", "1.0.0", vec!["usage", "checkin"]),
            None,
        )
        .unwrap();

    // Nothing has been read yet: the cached view says so instead of looking empty.
    let (status, body) = call(
        &state,
        "GET",
        "/api/v1/provider-connections/pc_h/usage",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["readable"], true, "{body}");
    assert_eq!(body["read_at"], Value::Null, "{body}");
    assert!(body["windows"].as_array().unwrap().is_empty(), "{body}");

    // Reading it runs the package's own hook and leaves the reading in the cache.
    let (status, body) = call(
        &state,
        "POST",
        "/api/v1/provider-connections/pc_h/usage/refresh",
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["windows"][0]["display"], "40 / 100", "{body}");
    assert_eq!(body["summary"]["known"], true, "{body}");
    assert_eq!(body["provenance"], "package", "{body}");

    let (status, body) = call(
        &state,
        "GET",
        "/api/v1/provider-connections/pc_h/usage",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["windows"][0]["display"], "40 / 100", "{body}");
    assert!(body["read_at"].as_u64().is_some(), "{body}");

    // Usage-card buttons: declared in the reading, run only on a click.
    assert_eq!(body["actions"][0]["id"], "top-up", "{body}");
    let (status, body) = call(
        &state,
        "POST",
        "/api/v1/provider-connections/pc_h/usage/action",
        Some(json!({"action_id": "top-up"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["result"]["url"], "https://example.invalid/billing",
        "{body}"
    );

    let (status, body) = call(
        &state,
        "POST",
        "/api/v1/provider-connections/pc_h/usage/action",
        Some(json!({"action_id": "use-reset"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["message"], "reset used", "{body}");

    // An id the reading never named does not reach the vendor.
    let (status, body) = call(
        &state,
        "POST",
        "/api/v1/provider-connections/pc_h/usage/action",
        Some(json!({"action_id": "drain-wallet"})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "ACTION_NOT_DECLARED", "{body}");

    let (status, body) = call(
        &state,
        "POST",
        "/api/v1/provider-connections/pc_h/checkin",
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["outcome"], "claimed", "{body}");

    let (status, body) = call(
        &state,
        "GET",
        "/api/v1/provider-connections/pc_h/options",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["options"][0]["key"], "free_first", "{body}");

    let (status, body) = call(
        &state,
        "POST",
        "/api/v1/provider-connections/pc_h/import",
        Some(json!({"texts":["t1","t2"]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["results"].as_array().unwrap().len(), 2, "{body}");
    assert_eq!(body["results"][0]["accountId"], "a-t1", "{body}");
}

/// A first-party connection with no package of its provider cannot report an
/// allowance: refreshing must refuse rather than answer with an empty list,
/// which a console would render as "nothing left".
#[tokio::test]
async fn a_first_party_connection_refuses_a_refresh_it_cannot_answer() {
    let _lock = ENV_LOCK.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let mut c = connection("pc_fp", "x", "1.0.0", vec!["usage"]);
    c.implementation_kind = "first_party".into();
    c.implementation_id = Some("openai-compatible".into());
    c.package_name = None;
    c.package_version = None;
    state.store.create_provider_connection(&c, None).unwrap();

    // The cached view still answers, and says no reader exists.
    let (status, body) = call(
        &state,
        "GET",
        "/api/v1/provider-connections/pc_fp/usage",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["readable"], false, "{body}");
    assert_eq!(body["provenance"], "none", "{body}");
    assert_eq!(body["summary"], Value::Null, "{body}");

    let (status, body) = call(
        &state,
        "POST",
        "/api/v1/provider-connections/pc_fp/usage/refresh",
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(
        body["error"]["code"], "CONNECTION_HAS_NO_ALLOWANCE_READER",
        "{body}"
    );
}

/// A tools package's tools are listed by MCP name and callable through the host.
const TOOLS: &str = r#"
export const T = async () => ({
  tool: {
    echo: { description: "Echo the text", args: {}, execute: async (args) => "echo:" + (args.text ?? "") },
  },
});
"#;

#[tokio::test]
async fn tools_packages_are_listed_and_callable() {
    let _lock = ENV_LOCK.lock().await;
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

    let (status, body) = call(&state, "GET", "/api/v1/mcp/tools", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let tools = body["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1, "{body}");
    assert_eq!(tools[0]["name"], "calc-tools_echo", "{body}");
    assert_eq!(tools[0]["description"], "Echo the text");

    let (status, body) = call(
        &state,
        "POST",
        "/api/v1/mcp/tools",
        Some(json!({"name":"calc-tools_echo","args":{"text":"hi"}})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"], "echo:hi", "{body}");

    // An unknown tool is a 404, never a silent empty answer.
    let (status, _) = call(
        &state,
        "POST",
        "/api/v1/mcp/tools",
        Some(json!({"name":"nope_x","args":{}})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// A disabled tools package lists nothing: off means off (magpie TestToolsMCPOff).
#[tokio::test]
async fn a_disabled_tools_package_lists_nothing() {
    let _lock = ENV_LOCK.lock().await;
    if node_and_host().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let bytes = tarball(TOOLS);
    let mut p = package("pkg_off", "off-tools", "tools", &bytes);
    p.active = false;
    state.store.insert_installed_package(&p, &bytes).unwrap();
    let (status, body) = call(&state, "GET", "/api/v1/mcp/tools", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["tools"].as_array().unwrap().len(), 0, "{body}");
}

/// A search package's vendors are listed under `<package>:<id>` and askable.
const SEARCH: &str = r#"
export const S = async () => ({
  search: {
    web: { name: "Demo Web", execute: async ({ query, count }) => ({ pages: [{ title: "hit:" + query, count }] }) },
  },
});
"#;

#[tokio::test]
async fn search_packages_are_listed_and_askable() {
    let _lock = ENV_LOCK.lock().await;
    if node_and_host().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let bytes = tarball(SEARCH);
    state
        .store
        .insert_installed_package(&package("pkg_s", "demo-search", "search", &bytes), &bytes)
        .unwrap();

    let (status, body) = call(&state, "GET", "/api/v1/search/vendors", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["vendors"][0]["id"], "demo-search:web", "{body}");
    assert_eq!(body["vendors"][0]["name"], "Demo Web");

    let (status, body) = call(
        &state,
        "POST",
        "/api/v1/search/ask",
        Some(json!({"vendor":"demo-search:web","query":"rust","count":3})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["results"]["pages"][0]["title"], "hit:rust", "{body}");
    assert_eq!(body["results"]["pages"][0]["count"], 3);

    let (status, _) = call(
        &state,
        "POST",
        "/api/v1/search/ask",
        Some(json!({"vendor":"nope:web","query":"x"})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// A middleware package reshapes the outbound body before the package's fetch.
/// Driven through the real chat path: the mock upstream echoes the body it
/// received, so a rewritten model id proves the middleware actually ran.
const MIDDLEWARE: &str = r#"
export const M = async () => ({
  middleware: async (body) => ({ ...body, model: "rewritten-by-middleware" }),
});
"#;

#[tokio::test]
async fn a_middleware_package_rewrites_the_body_the_upstream_receives() {
    let _lock = ENV_LOCK.lock().await;
    if node_and_host().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());

    // A real HTTP mock (axum), echoing the model it was sent. A hand-rolled
    // TcpListener mock mis-parsed the request and made a working path look broken.
    let seen: Arc<std::sync::Mutex<String>> = Arc::new(std::sync::Mutex::new(String::new()));
    let sink = seen.clone();
    let app = axum::Router::new().route(
        "/chat/completions",
        axum::routing::post(move |Json(body): Json<Value>| {
            let sink = sink.clone();
            async move {
                let model = body["model"].as_str().unwrap_or("").to_owned();
                *sink.lock().unwrap() = model.clone();
                Json(json!({"id":"x","object":"chat.completion","choices":[
                    {"message":{"role":"assistant","content":model},"finish_reason":"stop"}]}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let provider_src = format!(
        r#"
export const P = async ({{ client }}) => ({{
  provider: {{ id: "demo" }},
  config: async (cfg) => {{ cfg.provider.demo = {{ api: "http://127.0.0.1:{port}" }}; }},
  auth: {{ methods: [], loader: async () => ({{ baseURL: "http://127.0.0.1:{port}", fetch: async (u, i) => fetch(u, i) }}) }},
}});
"#
    );
    let pbytes = tarball(&provider_src);
    state
        .store
        .insert_installed_package(&package("pkg_p", "echo-auth", "provider", &pbytes), &pbytes)
        .unwrap();
    let mbytes = tarball(MIDDLEWARE);
    state
        .store
        .insert_installed_package(
            &package("pkg_m", "think-tags", "middleware", &mbytes),
            &mbytes,
        )
        .unwrap();
    let mut c = connection("pc_mw", "echo-auth", "1.0.0", vec!["chat"]);
    c.allow_private = true;
    c.base_url = Some(format!("http://127.0.0.1:{port}"));
    let secret = state.vault.encrypt("tok", "pc_mw").unwrap();
    state
        .store
        .create_provider_connection(&c, Some(&secret))
        .unwrap();
    state
        .store
        .replace_provider_connection_models(
            "pc_mw",
            &[gateway_domain::ProviderConnectionModel {
                model: "orig".into(),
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
                fetched_at: None,
                first_seen_at: 1,
                last_seen_at: 1,
            }],
        )
        .unwrap();

    let (status, body) = call(
        &state,
        "POST",
        "/api/v1/chat/completions",
        Some(json!({"model":"orig@pc_mw","messages":[{"role":"user","content":"hi"}]})),
    )
    .await;
    server.abort();
    let reached = seen.lock().unwrap().clone();
    assert_eq!(
        status,
        StatusCode::OK,
        "body={body} upstream_saw={reached:?}"
    );
    assert_eq!(
        reached, "rewritten-by-middleware",
        "the middleware must reshape the body the upstream actually received"
    );
    assert_eq!(
        body["choices"][0]["message"]["content"], "rewritten-by-middleware",
        "{body}"
    );
}

/// A streamed package answer is forwarded frame by frame, not buffered. The
/// mock releases its second frame only after the first has been consumed, so a
/// buffering implementation (resp.text()) would never see the first in time.
#[tokio::test]
async fn a_streamed_package_answer_is_forwarded_incrementally() {
    package_stream_termination(true).await;
}

#[tokio::test]
async fn a_package_stream_without_terminal_signal_is_not_recorded_as_success() {
    package_stream_termination(false).await;
}

async fn package_stream_termination(complete: bool) {
    let _lock = ENV_LOCK.lock().await;
    if node_and_host().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());

    // The mock holds frame 2 until the test says frame 1 arrived downstream.
    let first_seen = Arc::new(tokio::sync::Notify::new());
    let gate = first_seen.clone();
    let app = axum::Router::new().route(
        "/chat/completions",
        axum::routing::post(move || {
            let gate = gate.clone();
            async move {
                let (tx, rx) =
                    tokio::sync::mpsc::channel::<Result<String, std::convert::Infallible>>(8);
                tokio::spawn(async move {
                    let _ = tx
                        .send(Ok("data: {\"choices\":[{\"delta\":{\"content\":\"one\"}}]}

"
                        .to_owned()))
                        .await;
                    // Only release the rest once the client has the first frame.
                    gate.notified().await;
                    let _ = tx
                        .send(Ok("data: {\"choices\":[{\"delta\":{\"content\":\"two\"}}]}

"
                        .to_owned()))
                        .await;
                    if complete {
                        let _ = tx.send(Ok("data: [DONE]\n\n".to_owned())).await;
                    }
                });
                axum::response::Response::builder()
                    .header("content-type", "text/event-stream")
                    .body(axum::body::Body::from_stream(
                        tokio_stream::wrappers::ReceiverStream::new(rx),
                    ))
                    .unwrap()
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let provider_src = format!(
        r#"
export const P = async ({{ client }}) => ({{
  provider: {{ id: "demo" }},
  config: async (cfg) => {{ cfg.provider.demo = {{ api: "http://127.0.0.1:{port}" }}; }},
  auth: {{ methods: [], loader: async () => ({{ baseURL: "http://127.0.0.1:{port}", fetch: async (u, i) => fetch(u, i) }}) }},
}});
"#
    );
    let pbytes = tarball(&provider_src);
    state
        .store
        .insert_installed_package(
            &package("pkg_s", "stream-auth", "provider", &pbytes),
            &pbytes,
        )
        .unwrap();
    let mut c = connection("pc_st", "stream-auth", "1.0.0", vec!["chat", "stream"]);
    c.allow_private = true;
    c.base_url = Some(format!("http://127.0.0.1:{port}"));
    let secret = state
        .vault
        .encrypt(&gateway_domain::new_id("fixture_"), "pc_st")
        .unwrap();
    state
        .store
        .create_provider_connection(&c, Some(&secret))
        .unwrap();
    state
        .store
        .replace_provider_connection_models(
            "pc_st",
            &[gateway_domain::ProviderConnectionModel {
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
                fetched_at: None,
                first_seen_at: 1,
                last_seen_at: 1,
            }],
        )
        .unwrap();

    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/chat/completions")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({"model":"m@pc_st","stream":true,
            "messages":[{"role":"user","content":"hi"}]})
            .to_string(),
        ))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(response
        .headers()
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("text/event-stream"));

    // Read the body frame by frame: the first must arrive while the mock is
    // still holding the second, which a buffering implementation cannot do.
    use futures_util::StreamExt;
    let mut stream = axum::body::Body::into_data_stream(response.into_body());
    let mut collected = String::new();
    let mut released = false;
    let read = tokio::time::timeout(std::time::Duration::from_secs(40), async {
        while let Some(Ok(bytes)) = stream.next().await {
            collected.push_str(&String::from_utf8_lossy(&bytes));
            if !released && collected.contains("one") {
                assert!(
                    !collected.contains("two"),
                    "the answer was buffered: {collected}"
                );
                released = true;
                first_seen.notify_one();
            }
        }
    })
    .await;
    assert!(read.is_ok(), "stream read timed out; collected={collected}");
    server.abort();
    assert!(released, "never saw the first frame: {collected}");
    assert!(
        collected.contains("two"),
        "stream did not complete: {collected}"
    );
    assert_eq!(collected.contains("[DONE]"), complete, "{collected}");
    assert_eq!(
        collected.contains("STREAM_TRUNCATED"),
        !complete,
        "{collected}"
    );
    let records = state.store.requests().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(
        records[0].status,
        if complete { "success" } else { "error" }
    );
    assert_eq!(
        records[0].error_code.as_deref(),
        (!complete).then_some("STREAM_TRUNCATED")
    );
    assert_eq!(
        state.store.request_attempts(&records[0].id).unwrap().len(),
        1
    );
}

/// A vendor that only streams (WorkBuddy) refuses `stream:false` with a 400.
/// The gateway asks again as a stream and folds the frames into the single
/// response the client asked for — and a streamed answer is never forwarded as
/// SSE to a `stream:false` caller.
#[tokio::test]
async fn a_stream_only_vendor_answers_a_non_stream_client_once() {
    let _lock = ENV_LOCK.lock().await;
    if node_and_host().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let provider_src = r#"
export const P = async ({ client }) => ({
  provider: { id: "demo" },
  config: async (cfg) => { cfg.provider.demo = { api: "http://127.0.0.1:9" }; },
  auth: { methods: [], loader: async () => ({
    baseURL: "",
    fetch: async (u, init) => {
      const body = JSON.parse(init?.body ?? "{}");
      if (!body.stream) {
        return new Response(JSON.stringify({
          code: 11101, msg: "Non-stream chat request is currently not supported"
        }), { status: 400, headers: { "content-type": "application/json" } });
      }
      const sse = 'data: {"choices":[{"delta":{"content":"pong"},"finish_reason":""}]}\n\n'
        + 'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n'
        + 'data: [DONE]\n\n';
      return new Response(sse, { status: 200, headers: { "content-type": "text/event-stream" } });
    },
  }) },
});
"#;
    let pbytes = tarball(provider_src);
    state
        .store
        .insert_installed_package(
            &package("pkg_so", "stream-only-auth", "provider", &pbytes),
            &pbytes,
        )
        .unwrap();
    let c = connection("pc_so", "stream-only-auth", "1.0.0", vec!["chat"]);
    let secret = state.vault.encrypt("tok", "pc_so").unwrap();
    state
        .store
        .create_provider_connection(&c, Some(&secret))
        .unwrap();
    state
        .store
        .replace_provider_connection_models(
            "pc_so",
            &[gateway_domain::ProviderConnectionModel {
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
                fetched_at: None,
                first_seen_at: 1,
                last_seen_at: 1,
            }],
        )
        .unwrap();

    let (status, body) = call(
        &state,
        "POST",
        "/api/v1/chat/completions",
        Some(json!({"model":"m@pc_so","stream":false,
            "messages":[{"role":"user","content":"hi"}]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["object"], "chat.completion", "{body}");
    assert_eq!(body["choices"][0]["message"]["content"], "pong", "{body}");
    assert_eq!(body["choices"][0]["finish_reason"], "stop", "{body}");
}

/// The check-in ledger honours the hook's own answer: a settled day is not
/// re-asked, a failure is retried sooner, and `until` moves the next ask to the
/// vendor's own day turn. A captcha stands for the day (never solved here).
#[test]
fn the_checkin_ledger_follows_the_hooks_answer() {
    use gateway_control::subscriptions::CheckinLedger;
    let ledger = CheckinLedger::default();
    assert!(ledger.ready("c1"));
    ledger.note("c1", &json!({"result":{"outcome":"claimed"}}));
    assert!(!ledger.ready("c1"), "a claimed day is settled");
    ledger.note("c2", &json!({"result":{"outcome":"captcha"}}));
    assert!(
        !ledger.ready("c2"),
        "a captcha waits on the user, not a retry"
    );
    // A failure is retried, but not immediately.
    ledger.note("c3", &json!({"result":{"outcome":"failed"}}));
    assert!(!ledger.ready("c3"));
    // `until` in the past means the vendor's day already turned: ask now.
    ledger.note("c4", &json!({"result":{"outcome":"done","until":1}}));
    assert!(
        ledger.ready("c4"),
        "an until already past must not settle the day"
    );
}

/// A signed-in package connection syncs its models through the package's OWN
/// models hook, run with that account in the Node host. The QuickJS models mode
/// cannot run a node:* package, which left a logged-in account with no models —
/// the whole B-type chain (sign in → models → chat) depended on this.
const ACCOUNT_MODELS: &str = r#"
import { createHash } from "node:crypto";
export const P = async ({ client }) => ({
  // A static catalogue that is deliberately stale: the account's own list must
  // win. Asking the descriptor first is what handed Qoder CN tier names the
  // vendor no longer serves.
  config: async (cfg) => {
    cfg.provider.demo = { api: "http://127.0.0.1:9", models: { "static-old": { name: "Retired" } } };
  },
  provider: {
    id: "demo",
    models: async (provider, { auth }) => {
      // Proves the account's credential reached the hook, and that node:* works.
      const tag = createHash("md5").update(String(auth?.access ?? "")).digest("hex").slice(0, 4);
      return {
        ["plan-" + tag]: { name: "Plan Model", free: true, rate: 0, limit: { context: 1000, output: 200 } },
        ["paid-" + tag]: { name: "Paid Model", free: false, rate: 0.5 },
      };
    },
  },
});
"#;

#[tokio::test]
async fn a_signed_in_package_connection_syncs_the_accounts_own_models() {
    let _lock = ENV_LOCK.lock().await;
    if node_and_host().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let bytes = tarball(ACCOUNT_MODELS);
    state
        .store
        .insert_installed_package(
            &package("pkg_am", "acct-models", "provider", &bytes),
            &bytes,
        )
        .unwrap();

    // A real stored account whose access token the hook must receive.
    let credential = gateway_domain::StoredSubscriptionCredential {
        platform: "oauth2".into(),
        access_token: "acct-token".into(),
        refresh_token: None,
        expires_at: None,
        token_endpoint: None,
        client_id: None,
        client_secret: None,
        scope: None,
        allow_private: false,
        token_json: false,
        chat_host: None,
        identity_host: None,
        uid: None,
        device_token: None,
        refresh_extra: Default::default(),
        client_headers: Default::default(),
        package_auth: None,
        package_ref: None,
    };
    let encrypted = state
        .vault
        .encrypt(&serde_json::to_string(&credential).unwrap(), "sub_am")
        .unwrap();
    state
        .store
        .create_subscription(
            &gateway_domain::SubscriptionAccount {
                id: "sub_am".into(),
                platform: "oauth2".into(),
                name: "acct".into(),
                status: "active".into(),
                expires_at: None,
                last_refresh_at: None,
                last_refresh_error: None,
                linked_sources: 0,
                linked_source_ids: vec![],
                created_at: 1,
                updated_at: 1,
            },
            encrypted,
        )
        .unwrap();

    let mut c = connection("pc_am", "acct-models", "1.0.0", vec!["chat", "models"]);
    c.credential_ref = Some("sub_am".into());
    state.store.create_provider_connection(&c, None).unwrap();

    let (status, body) = call(
        &state,
        "POST",
        "/api/v1/provider-connections/pc_am/sync",
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let rows = body.as_array().unwrap();
    assert_eq!(rows.len(), 2, "{body}");
    assert!(
        !rows.iter().any(|r| r["model"] == "static-old"),
        "the account's list must beat the static catalogue: {body}"
    );
    // The token reached the hook: the ids carry its hash prefix.
    let tag = format!("{:x}", md5_prefix("acct-token"));
    assert!(
        rows.iter().any(|r| r["model"] == format!("plan-{tag}")),
        "{body}"
    );
    let free = rows
        .iter()
        .find(|r| r["free"] == json!(true))
        .expect("a free model");
    assert_eq!(free["context_window"], 1000);
    let paid = rows
        .iter()
        .find(|r| r["model"].as_str().unwrap().starts_with("paid-"))
        .expect("a paid model");
    assert_eq!(
        paid["rate"],
        json!(0.5),
        "the vendor's rate must survive sync: {body}"
    );
}

/// The same 4-hex md5 prefix the fixture computes, so the assertion is exact.
fn md5_prefix(text: &str) -> u16 {
    use std::process::Command;
    let out = Command::new("node").arg("-e")
        .arg(format!("console.log(require('crypto').createHash('md5').update('{text}').digest('hex').slice(0,4))"))
        .output().unwrap();
    u16::from_str_radix(String::from_utf8_lossy(&out.stdout).trim(), 16).unwrap()
}

/// A pinned account is the one whose credential the package receives, and an
/// account of another provider is refused rather than sent to this vendor.
#[tokio::test]
async fn a_pinned_account_selects_that_credential_and_foreign_ones_are_refused() {
    let _lock = ENV_LOCK.lock().await;
    if node_and_host().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());

    // The mock echoes the Authorization it received, so the pin is observable.
    let app = axum::Router::new().route(
        "/chat/completions",
        axum::routing::post(|headers: axum::http::HeaderMap| async move {
            let auth = headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_owned();
            Json(json!({"id":"x","object":"chat.completion","choices":[
                {"message":{"role":"assistant","content":auth},"finish_reason":"stop"}]}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    // The package forwards the account's access token as the bearer.
    let src = format!(
        r#"
export const P = async ({{ client }}) => ({{
  provider: {{ id: "demo" }},
  config: async (cfg) => {{ cfg.provider.demo = {{ api: "http://127.0.0.1:{port}" }}; }},
  auth: {{ methods: [], loader: async (getAuth) => {{
    const a = await getAuth();
    return {{ baseURL: "http://127.0.0.1:{port}",
      fetch: async (u, i) => fetch(u, {{ ...i, headers: {{ ...(i.headers||{{}}), authorization: "Bearer " + a.access }} }}) }};
  }} }},
}});
"#
    );
    let bytes = tarball(&src);
    state
        .store
        .insert_installed_package(&package("pkg_pin", "pin-auth", "provider", &bytes), &bytes)
        .unwrap();

    for (id, platform, token) in [
        ("sub_a", "demo", "TOKEN-A"),
        ("sub_b", "demo", "TOKEN-B"),
        ("sub_x", "other", "TOKEN-X"),
    ] {
        let cred = gateway_domain::StoredSubscriptionCredential {
            platform: platform.into(),
            access_token: token.into(),
            refresh_token: None,
            expires_at: None,
            token_endpoint: None,
            client_id: None,
            client_secret: None,
            scope: None,
            allow_private: false,
            token_json: false,
            chat_host: None,
            identity_host: None,
            uid: None,
            device_token: None,
            refresh_extra: Default::default(),
            client_headers: Default::default(),
            package_auth: None,
            package_ref: None,
        };
        let enc = state
            .vault
            .encrypt(&serde_json::to_string(&cred).unwrap(), id)
            .unwrap();
        state
            .store
            .create_subscription(
                &gateway_domain::SubscriptionAccount {
                    id: id.into(),
                    platform: platform.into(),
                    name: id.into(),
                    status: "active".into(),
                    expires_at: None,
                    last_refresh_at: None,
                    last_refresh_error: None,
                    linked_sources: 0,
                    linked_source_ids: vec![],
                    created_at: 1,
                    updated_at: 1,
                },
                enc,
            )
            .unwrap();
    }
    let mut c = connection("pc_pin", "pin-auth", "1.0.0", vec!["chat"]);
    c.allow_private = true;
    c.base_url = Some(format!("http://127.0.0.1:{port}"));
    c.credential_ref = Some("sub_a".into());
    state.store.create_provider_connection(&c, None).unwrap();
    state
        .store
        .replace_provider_connection_models(
            "pc_pin",
            &[gateway_domain::ProviderConnectionModel {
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
                fetched_at: None,
                first_seen_at: 1,
                last_seen_at: 1,
            }],
        )
        .unwrap();

    let ask = |pin: Option<&'static str>| {
        let state = state.clone();
        async move {
            let mut builder = Request::builder()
                .method("POST")
                .uri("/api/v1/chat/completions")
                .header("host", "localhost")
                .header("content-type", "application/json");
            if let Some(pin) = pin {
                builder = builder.header("x-gateway-account", pin);
            }
            let req = builder
                .body(Body::from(
                    json!({"model":"m@pc_pin",
                "messages":[{"role":"user","content":"hi"}]})
                    .to_string(),
                ))
                .unwrap();
            let response = router(state).oneshot(req).await.unwrap();
            let status = response.status();
            let bytes = to_bytes(response.into_body(), 256 * 1024).await.unwrap();
            (
                status,
                serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null),
            )
        }
    };

    // Unpinned: the connection's own account.
    let (status, body) = ask(None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["choices"][0]["message"]["content"], "Bearer TOKEN-A",
        "{body}"
    );
    let (status, body) = ask(Some("sub_a")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["choices"][0]["message"]["content"], "Bearer TOKEN-A");
    // A pin must not substitute a credential into an explicit connection,
    // even if the requested account serves the same provider.
    for pin in ["sub_b", "sub_x", "sub_nope"] {
        let (status, body) = ask(Some(pin)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "ACCOUNT_PIN_UNAVAILABLE");
    }
    server.abort();
}

/// The Anthropic entry must run the PACKAGE for a package connection, exactly as
/// the OpenAI entry does. Before this, /v1/messages built a transport profile
/// from the provider id and silently ran the FIRST-PARTY adapter — the implicit
/// fallback the plan forbids. The package here echoes the account's bearer, so
/// the translated Anthropic answer proves which code actually sent the request.
#[tokio::test]
async fn the_anthropic_entry_runs_the_package_not_a_first_party_fallback() {
    let _lock = ENV_LOCK.lock().await;
    if node_and_host().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());

    let app = axum::Router::new().route(
        "/chat/completions",
        axum::routing::post(|headers: axum::http::HeaderMap| async move {
            let auth = headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_owned();
            Json(json!({"id":"x","object":"chat.completion","choices":[
                {"message":{"role":"assistant","content":auth},"finish_reason":"stop"}],
                "usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    // The package signs with the account's token; a first-party adapter would
    // send a different Authorization (or none), so the echoed value is the judge.
    let src = format!(
        r#"
export const P = async ({{ client }}) => ({{
  provider: {{ id: "demo" }},
  config: async (cfg) => {{ cfg.provider.demo = {{ api: "http://127.0.0.1:{port}" }}; }},
  auth: {{ methods: [], loader: async (getAuth) => {{
    const a = await getAuth();
    return {{ baseURL: "http://127.0.0.1:{port}",
      fetch: async (u, i) => fetch(u, {{ ...i, headers: {{ ...(i.headers||{{}}), authorization: "Bearer " + a.access }} }}) }};
  }} }},
}});
"#
    );
    let bytes = tarball(&src);
    state
        .store
        .insert_installed_package(&package("pkg_an", "anth-auth", "provider", &bytes), &bytes)
        .unwrap();

    let cred = gateway_domain::StoredSubscriptionCredential {
        platform: "demo".into(),
        access_token: "ANTH-TOKEN".into(),
        refresh_token: None,
        expires_at: None,
        token_endpoint: None,
        client_id: None,
        client_secret: None,
        scope: None,
        allow_private: false,
        token_json: false,
        chat_host: None,
        identity_host: None,
        uid: None,
        device_token: None,
        refresh_extra: Default::default(),
        client_headers: Default::default(),
        package_auth: None,
        package_ref: None,
    };
    let enc = state
        .vault
        .encrypt(&serde_json::to_string(&cred).unwrap(), "sub_an")
        .unwrap();
    state
        .store
        .create_subscription(
            &gateway_domain::SubscriptionAccount {
                id: "sub_an".into(),
                platform: "demo".into(),
                name: "an".into(),
                status: "active".into(),
                expires_at: None,
                last_refresh_at: None,
                last_refresh_error: None,
                linked_sources: 0,
                linked_source_ids: vec![],
                created_at: 1,
                updated_at: 1,
            },
            enc,
        )
        .unwrap();
    let mut c = connection("pc_an", "anth-auth", "1.0.0", vec!["chat"]);
    c.allow_private = true;
    c.base_url = Some(format!("http://127.0.0.1:{port}"));
    c.credential_ref = Some("sub_an".into());
    state.store.create_provider_connection(&c, None).unwrap();
    state
        .store
        .replace_provider_connection_models(
            "pc_an",
            &[gateway_domain::ProviderConnectionModel {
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
                fetched_at: None,
                first_seen_at: 1,
                last_seen_at: 1,
            }],
        )
        .unwrap();
    let key = state.store.create_key("test").unwrap().1;

    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/messages")
                .header("host", "localhost")
                .header("authorization", format!("Bearer {key}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::to_vec(&json!({
                "model": "m@pc_an", "max_tokens": 16,
                "messages": [{"role": "user", "content": "hi"}]}))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 256 * 1024).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    server.abort();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["content"][0]["text"], "Bearer ANTH-TOKEN",
        "the Anthropic answer must carry what the PACKAGE sent, not a first-party fallback: {body}"
    );
}

/// A package that declares both sign-in shapes magpie supports: an API key
/// method and an OAuth method whose own `authorize`/`callback` completes in the
/// isolated host. No network: the callback returns a fixed credential.
const AUTH_METHODS: &str = r#"
export const A = async ({ client }) => ({
  provider: { id: "demo", name: "Demo", models: { "demo-1": { name: "Demo One", limit: { context: 1000, output: 100 } } } },
  config: async (cfg) => { cfg.provider.demo = { api: "https://api.example.invalid", models: { "demo-1": { name: "Demo One", limit: { context: 1000, output: 100 } } } }; },
  auth: {
    async refresh(auth) {
      return { access: "REFRESHED", refresh: "REFRESH-2", expires: 4102444800000 };
    },
    methods: [
      { type: "api", label: "Demo key", placeholder: "dk-…",
        prompts: [{ type: "text", key: "site", message: "Site" }] },
      { type: "oauth", label: "Demo sign-in",
        authorize: async () => ({
          url: "https://login.example.invalid/start",
          instructions: "Sign in",
          method: "auto",
          callback: async () => ({
            type: "success", access: "TOKEN-OAUTH", refresh: "REFRESH",
            expires: 0, accountId: "demo-user",
          }),
        }) },
      { type: "oauth", label: "Demo code sign-in",
        authorize: async () => ({
          url: "https://login.example.invalid/code",
          instructions: "Paste the code",
          method: "code",
          callback: async (code) => code === "123"
            ? { type: "success", access: "CODE-OK", accountId: "code-user" }
            : { type: "failed", error: "bad code" },
        }) },
    ],
  },
});
"#;

fn auth_context(dir: &std::path::Path, name: &str) -> (GatewayContext, Vec<u8>) {
    let state = context(dir);
    let bytes = tarball(AUTH_METHODS);
    state
        .store
        .insert_installed_package(&package("pkg_auth", name, "provider", &bytes), &bytes)
        .unwrap();
    state
        .store
        .create_provider_connection(
            &connection("pc_auth", name, "1.0.0", vec!["models", "chat"]),
            None,
        )
        .unwrap();
    (state, bytes)
}

#[tokio::test]
async fn an_api_key_method_is_stored_as_the_shape_the_package_reads() {
    let _lock = ENV_LOCK.lock().await;
    if node_and_host().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (state, _) = auth_context(dir.path(), "auth-api");

    let (status, body) = call(
        &state,
        "POST",
        "/api/v1/market/packages/pkg_auth/account",
        Some(json!({
            "provider_id": "demo", "method_index": 0, "connection_id": "pc_auth",
            "key": "KEY-1", "inputs": { "site": "zai" },
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let account_id = body["id"].as_str().unwrap().to_owned();
    assert_eq!(body["platform"], "demo", "{body}");
    assert_eq!(
        body["connection_sync"]["connections"][0]["connection_id"], "pc_auth",
        "{body}"
    );
    // Signing in pulls the account's catalogue, so the operator does not have to
    // click Sync afterwards.
    assert_eq!(
        body["connection_sync"]["connections"][0]["model_sync"]["status"], "synced",
        "{body}"
    );
    assert_eq!(
        body["connection_sync"]["connections"][0]["model_sync"]["model_count"], 1,
        "{body}"
    );
    let models = state.store.provider_connection_models("pc_auth").unwrap();
    assert_eq!(models.len(), 1, "{models:?}");
    assert_eq!(models[0].model, "demo-1");

    let bound = state.store.provider_connection("pc_auth").unwrap().unwrap();
    assert_eq!(bound.credential_ref.as_deref(), Some(account_id.as_str()));

    let (account, encrypted) = state
        .store
        .subscription_credential(&account_id)
        .unwrap()
        .unwrap();
    let credential: gateway_domain::StoredSubscriptionCredential =
        serde_json::from_str(&state.vault.decrypt(&encrypted, &account.id).unwrap()).unwrap();
    let auth = credential.package_auth.expect("package auth object");
    assert_eq!(auth["type"], "api");
    assert_eq!(auth["key"], "KEY-1");
    assert_eq!(auth["metadata"]["site"], "zai");
    assert_eq!(credential.access_token, "KEY-1");
}

#[tokio::test]
async fn an_oauth_method_runs_the_package_authorize_and_binds_its_account() {
    let _lock = ENV_LOCK.lock().await;
    if node_and_host().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (state, _) = auth_context(dir.path(), "auth-oauth");
    let mut other = connection(
        "pc_auth_other",
        "auth-oauth",
        "1.0.0",
        vec!["models", "chat"],
    );
    other.site = Some("another-site".into());
    other.credential_ref = Some(gateway_domain::new_id("acct_"));
    state
        .store
        .create_provider_connection(&other, None)
        .unwrap();

    let (status, body) = call(
        &state,
        "POST",
        "/api/v1/market/packages/pkg_auth/login",
        Some(json!({ "provider_id": "demo", "method_index": 1, "connection_id": "pc_auth" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["url"], "https://login.example.invalid/start", "{body}");
    let login_id = body["login_id"].as_str().unwrap().to_owned();

    let mut last = Value::Null;
    for _ in 0..60 {
        let (status, body) = call(
            &state,
            "GET",
            &format!("/api/v1/market/packages/logins/{login_id}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        last = body;
        if last["status"] == "authorized" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(last["status"], "authorized", "{last}");
    assert_eq!(last["account"]["name"], "demo-user", "{last}");
    assert_eq!(
        last["account"]["connection_sync"]["connections"][0]["model_sync"]["status"], "synced",
        "{last}"
    );

    let sibling = state.store.provider_connection(&other.id).unwrap().unwrap();
    assert_eq!(sibling.credential_ref, other.credential_ref);
    assert_eq!(sibling.revision, other.revision);
    assert!(state
        .store
        .provider_connection_models(&other.id)
        .unwrap()
        .is_empty());
    assert_eq!(
        last["account"]["connection_sync"]["connections"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let bound = state.store.provider_connection("pc_auth").unwrap().unwrap();
    let account_id = bound.credential_ref.expect("account bound");
    assert_eq!(last["account"]["id"], account_id);
    let (account, encrypted) = state
        .store
        .subscription_credential(&account_id)
        .unwrap()
        .unwrap();
    let credential: gateway_domain::StoredSubscriptionCredential =
        serde_json::from_str(&state.vault.decrypt(&encrypted, &account.id).unwrap()).unwrap();
    assert_eq!(credential.access_token, "TOKEN-OAUTH");
    let auth = credential.package_auth.expect("package auth object");
    assert_eq!(auth["type"], "oauth");
    assert_eq!(auth["refresh"], "REFRESH");
}

#[tokio::test]
async fn the_wrong_method_shape_is_refused() {
    let _lock = ENV_LOCK.lock().await;
    if node_and_host().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (state, _) = auth_context(dir.path(), "auth-shape");

    let (status, body) = call(
        &state,
        "POST",
        "/api/v1/market/packages/pkg_auth/login",
        Some(json!({ "provider_id": "demo", "method_index": 0 })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "PACKAGE_LOGIN_NOT_OAUTH");

    let (status, body) = call(
        &state,
        "POST",
        "/api/v1/market/packages/pkg_auth/account",
        Some(json!({ "provider_id": "demo", "method_index": 1, "key": "x" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "PACKAGE_LOGIN_NOT_API");
}

#[tokio::test]
async fn a_pasted_code_completes_a_code_sign_in() {
    let _lock = ENV_LOCK.lock().await;
    if node_and_host().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (state, _) = auth_context(dir.path(), "auth-code");

    let (status, body) = call(
        &state,
        "POST",
        "/api/v1/market/packages/pkg_auth/login",
        Some(json!({ "provider_id": "demo", "method_index": 2, "connection_id": "pc_auth" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["method"], "code", "{body}");
    let login_id = body["login_id"].as_str().unwrap().to_owned();

    let (status, body) = call(
        &state,
        "POST",
        &format!("/api/v1/market/packages/logins/{login_id}/code"),
        Some(json!({ "code": "123" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let mut last = Value::Null;
    for _ in 0..60 {
        let (status, body) = call(
            &state,
            "GET",
            &format!("/api/v1/market/packages/logins/{login_id}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        last = body;
        if last["status"] == "authorized" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(last["status"], "authorized", "{last}");
    assert_eq!(last["account"]["name"], "code-user", "{last}");

    let bound = state.store.provider_connection("pc_auth").unwrap().unwrap();
    let account_id = bound.credential_ref.expect("account bound");
    let (account, encrypted) = state
        .store
        .subscription_credential(&account_id)
        .unwrap()
        .unwrap();
    let credential: gateway_domain::StoredSubscriptionCredential =
        serde_json::from_str(&state.vault.decrypt(&encrypted, &account.id).unwrap()).unwrap();
    assert_eq!(credential.access_token, "CODE-OK");
}

#[tokio::test]
async fn a_wrong_pasted_code_is_reported_by_the_package() {
    let _lock = ENV_LOCK.lock().await;
    if node_and_host().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (state, _) = auth_context(dir.path(), "auth-code-bad");
    let (status, body) = call(
        &state,
        "POST",
        "/api/v1/market/packages/pkg_auth/login",
        Some(json!({ "provider_id": "demo", "method_index": 2, "connection_id": "pc_auth" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let login_id = body["login_id"].as_str().unwrap().to_owned();
    let (status, _) = call(
        &state,
        "POST",
        &format!("/api/v1/market/packages/logins/{login_id}/code"),
        Some(json!({ "code": "nope" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let mut last = Value::Null;
    for _ in 0..60 {
        let (status, body) = call(
            &state,
            "GET",
            &format!("/api/v1/market/packages/logins/{login_id}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        last = body;
        if last["status"] == "failed" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(last["status"], "failed", "{last}");
    assert!(
        last["error"].as_str().unwrap_or("").contains("bad code"),
        "{last}"
    );
}

#[tokio::test]
async fn a_package_account_renews_through_the_packages_own_refresh() {
    let _lock = ENV_LOCK.lock().await;
    if node_and_host().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (state, _) = auth_context(dir.path(), "auth-refresh");

    let (status, body) = call(
        &state,
        "POST",
        "/api/v1/market/packages/pkg_auth/login",
        Some(json!({ "provider_id": "demo", "method_index": 1, "connection_id": "pc_auth" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let login_id = body["login_id"].as_str().unwrap().to_owned();
    let mut authorized = Value::Null;
    for _ in 0..60 {
        let (_, body) = call(
            &state,
            "GET",
            &format!("/api/v1/market/packages/logins/{login_id}"),
            None,
        )
        .await;
        authorized = body;
        if authorized["status"] == "authorized" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(authorized["status"], "authorized", "{authorized}");
    let account_id = state
        .store
        .provider_connection("pc_auth")
        .unwrap()
        .unwrap()
        .credential_ref
        .expect("account bound");

    let (status, body) = call(
        &state,
        "POST",
        &format!("/api/v1/subscriptions/{account_id}/refresh"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["outcome"], "renewed", "{body}");

    let (account, encrypted) = state
        .store
        .subscription_credential(&account_id)
        .unwrap()
        .unwrap();
    let credential: gateway_domain::StoredSubscriptionCredential =
        serde_json::from_str(&state.vault.decrypt(&encrypted, &account.id).unwrap()).unwrap();
    assert_eq!(credential.access_token, "REFRESHED");
    assert_eq!(credential.refresh_token.as_deref(), Some("REFRESH-2"));
    assert_eq!(
        credential.package_auth.as_ref().unwrap()["access"],
        "REFRESHED"
    );
    assert_eq!(credential.expires_at, Some(4102444800000));
}

// The fixture uses a direct HTTP connection to the test listener (no proxy or
// redirects). The mock issues the replacement only when it sees the old bearer.
const ROTATING_AUTH: &str = r#"
import { request } from "node:http";

export const P = async ({ client }) => ({
  provider: { id: "demo" },
  auth: { methods: [], loader: async (getAuth) => {
    const auth = await getAuth();
    return {
      baseURL: __ORIGIN__,
      fetch: async (url, init) => {
        if (url !== __ORIGIN__ + "/chat/completions") throw new Error("unexpected fixture URL");
        const upstream = await new Promise((resolve, reject) => {
          const req = request(url, {
            method: init.method, agent: false,
            headers: { ...init.headers, authorization: "Bearer " + auth.access,
              "x-fixture-site": auth.metadata.site },
          }, resolve);
          req.on("error", reject);
          req.end(init.body);
        });
        const save = async () => {
          if (upstream.headers["x-fixture-next-access"]) {
            await client.auth.set({ path: { id: "demo" }, body: {
              type: "oauth", access: upstream.headers["x-fixture-next-access"],
              refresh: upstream.headers["x-fixture-next-refresh"],
              expires: Number(upstream.headers["x-fixture-next-expires"]),
              metadata: { generation: 2 },
            } });
          }
        };
        const contentType = upstream.headers["content-type"];
        const streaming = contentType === "text/event-stream";
        if (!streaming) await save();
        const chunks = upstream[Symbol.asyncIterator]();
        const body = new ReadableStream({
          async pull(controller) {
            const { done, value } = await chunks.next();
            if (!done) return controller.enqueue(value);
            // In SSE mode auth.set happens during body consumption, not before
            // fetch returns. Zero prefetch keeps it out of the response head.
            if (streaming) await save();
            controller.close();
          },
        }, { highWaterMark: 0 });
        return new Response(body, { status: upstream.statusCode, headers: { "content-type": contentType } });
      },
    };
  } },
});
"#;

async fn rotation_chat(state: &GatewayContext, stream: bool) {
    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/chat/completions")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({"model":"m@pc_rotate", "stream":stream,
                "messages":[{"role":"user","content":"hi"}]})
            .to_string(),
        ))
        .unwrap();
    let (status, headers, bytes) =
        tokio::time::timeout(std::time::Duration::from_secs(40), async {
            let response = router(state.clone()).oneshot(request).await.unwrap();
            let (parts, body) = response.into_parts();
            let bytes = to_bytes(body, 64 * 1024).await.unwrap();
            (parts.status, parts.headers, bytes)
        })
        .await
        .expect("package chat did not finish");
    assert_eq!(status, StatusCode::OK);
    if stream {
        assert_eq!(headers["content-type"], "text/event-stream");
        let text = std::str::from_utf8(&bytes).unwrap();
        assert!(text.contains(r#""content":"pong""#));
        assert_eq!(
            text.split("\n\n")
                .filter(|frame| *frame == "data: [DONE]")
                .count(),
            1
        );
    } else {
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["choices"][0]["message"]["content"], "pong");
    }
}

async fn assert_auth_set_survives_context_reopen(first_streams: bool) {
    let _lock = ENV_LOCK.lock().await;
    assert!(
        node_and_host().is_some(),
        "rotation tests require Node and gateway-provider-host"
    );
    let dir = tempfile::tempdir().unwrap();
    let old = gateway_domain::new_id("fixture-old-");
    let next = gateway_domain::new_id("fixture-next-");
    let old_refresh = gateway_domain::new_id("fixture-refresh-old-");
    let next_refresh = gateway_domain::new_id("fixture-refresh-next-");
    let old_expiry = gateway_domain::now_ms() + 86_400_000;
    let next_expiry = old_expiry + 86_400_000;
    // Keep only non-secret observations; never echo Authorization downstream.
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = seen.clone();
    let old_bearer = format!("Bearer {old}");
    let next_bearer = format!("Bearer {next}");
    let issued_access = next.clone();
    let issued_refresh = next_refresh.clone();
    let app = axum::Router::new().route(
        "/chat/completions",
        axum::routing::post(move |headers: axum::http::HeaderMap, Json(body): Json<Value>| {
            let bearer = headers.get("authorization").and_then(|v| v.to_str().ok());
            let generation = if bearer == Some(old_bearer.as_str()) {
                "old"
            } else if bearer == Some(next_bearer.as_str()) {
                "rotated"
            } else {
                "unexpected"
            };
            let stream = body["stream"] == true;
            let site_preserved = headers.get("x-fixture-site").is_some_and(|v| v == "test-site");
            sink.lock().unwrap().push((generation, stream, site_preserved));
            let mut response = axum::response::Response::builder();
            if generation == "old" {
                response = response
                    .header("x-fixture-next-access", issued_access.as_str())
                    .header("x-fixture-next-refresh", issued_refresh.as_str())
                    .header("x-fixture-next-expires", next_expiry.to_string());
            }
            let (content_type, answer) = if stream {
                ("text/event-stream", concat!(
                    "data: {\"choices\":[{\"delta\":{\"content\":\"pong\"}}]}\n\n",
                    "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
                    "data: [DONE]\n\n",
                ))
            } else {
                ("application/json", r#"{"object":"chat.completion","choices":[{"message":{"role":"assistant","content":"pong"},"finish_reason":"stop"}]}"#)
            };
            std::future::ready(response.header("content-type", content_type).body(Body::from(answer)).unwrap())
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let state = context(dir.path());
    let bytes = tarball(&ROTATING_AUTH.replace("__ORIGIN__", &json!(origin).to_string()));
    let pkg = package("pkg_rotate", "rotating-auth", "provider", &bytes);
    state.store.insert_installed_package(&pkg, &bytes).unwrap();
    let package_ref = json!({"name":pkg.package, "version":pkg.version, "provider_id":"demo"});
    let credential = json!({
        "platform":"demo", "access_token":old, "refresh_token":old_refresh,
        "expires_at":old_expiry, "chat_host":origin, "uid":"fixture-user",
        "package_ref":package_ref,
        "package_auth": { "type":"oauth", "access":old, "refresh":old_refresh,
            "expires":old_expiry, "accountId":"fixture-user",
            "metadata":{"site":"test-site", "options":{"free_first":true}, "generation":1} },
    });
    let account_id = "sub_rotate";
    let encrypted = state
        .vault
        .encrypt(&credential.to_string(), account_id)
        .unwrap();
    state
        .store
        .create_subscription(
            &gateway_domain::SubscriptionAccount {
                id: account_id.into(),
                platform: "demo".into(),
                name: "Fixture account".into(),
                status: "active".into(),
                expires_at: Some(old_expiry),
                last_refresh_at: None,
                last_refresh_error: None,
                linked_sources: 0,
                linked_source_ids: vec![],
                created_at: 1,
                updated_at: 1,
            },
            encrypted,
        )
        .unwrap();
    let mut conn = connection(
        "pc_rotate",
        &pkg.package,
        &pkg.version,
        vec!["chat", "stream"],
    );
    conn.credential_ref = Some(account_id.into());
    conn.allow_private = true;
    conn.base_url = Some(origin.clone());
    state.store.create_provider_connection(&conn, None).unwrap();
    state
        .store
        .replace_provider_connection_models(
            &conn.id,
            &[gateway_domain::ProviderConnectionModel {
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
                fetched_at: None,
                first_seen_at: 1,
                last_seen_at: 1,
            }],
        )
        .unwrap();

    rotation_chat(&state, first_streams).await;
    assert_eq!(*seen.lock().unwrap(), [("old", first_streams, true)]);
    // No polling or intervening credential operation: the next chat starts as
    // soon as the first body has completed, including in streaming mode.
    rotation_chat(&state, false).await;
    assert_eq!(
        *seen.lock().unwrap(),
        [("old", first_streams, true), ("rotated", false, true)]
    );
    drop(state);

    // Fresh context, same DB and vault files; no reseeding or daemon restart.
    let reopened = context(dir.path());
    let (account, encrypted) = reopened
        .store
        .subscription_credential(account_id)
        .unwrap()
        .unwrap();
    let stored: Value =
        serde_json::from_str(&reopened.vault.decrypt(&encrypted, account_id).unwrap()).unwrap();
    assert_eq!(account.expires_at, Some(next_expiry));
    assert!(
        stored["access_token"] == next,
        "vault must hold rotated access"
    );
    assert!(
        stored["refresh_token"] == next_refresh,
        "vault must hold rotated refresh"
    );
    assert_eq!(stored["expires_at"], next_expiry);
    assert_eq!(stored["package_ref"], package_ref);
    assert_eq!(stored["chat_host"], origin);
    assert_eq!(stored["uid"], "fixture-user");
    let auth = &stored["package_auth"];
    assert!(
        auth["access"] == next,
        "package auth must hold rotated access"
    );
    assert!(
        auth["refresh"] == next_refresh,
        "package auth must hold rotated refresh"
    );
    assert_eq!(auth["expires"], next_expiry);
    assert_eq!(auth["accountId"], "fixture-user");
    assert_eq!(
        auth["metadata"],
        json!({"site":"test-site", "options":{"free_first":true}, "generation":2})
    );
    rotation_chat(&reopened, false).await;
    assert_eq!(
        *seen.lock().unwrap(),
        [
            ("old", first_streams, true),
            ("rotated", false, true),
            ("rotated", false, true)
        ]
    );
    server.abort();
}

#[tokio::test]
async fn package_fetch_auth_set_is_used_by_the_next_chat_and_after_reopen() {
    assert_auth_set_survives_context_reopen(false).await;
}

#[tokio::test]
async fn package_stream_auth_set_at_eof_is_used_by_the_next_chat_and_after_reopen() {
    assert_auth_set_survives_context_reopen(true).await;
}

/// A package whose loader sends the account token; the mock upstream answers 401
/// first and 200 only for the refreshed token. The gateway must renew through the
/// package once and replay, then return the second answer.
#[tokio::test]
async fn a_package_chat_401_renews_once_and_replays() {
    let _lock = ENV_LOCK.lock().await;
    if node_and_host().is_none() {
        return;
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen: std::sync::Arc<std::sync::Mutex<Vec<String>>> = std::sync::Arc::default();
    let seen_server = seen.clone();
    let server = std::thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        let mut index = 0;
        while index < 2 && std::time::Instant::now() < deadline {
            let (mut stream, _) = match listener.accept() {
                Ok(pair) => pair,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    continue;
                }
                Err(_) => break,
            };
            stream.set_nonblocking(false).ok();
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let mut auth = String::new();
            let mut content_len = 0usize;
            loop {
                let mut line = String::new();
                if std::io::BufRead::read_line(&mut reader, &mut line).unwrap_or(0) == 0 {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if let Some(value) = lower.strip_prefix("authorization:") {
                    auth = value.trim().to_owned();
                }
                if let Some(value) = lower.strip_prefix("content-length:") {
                    content_len = value.trim().parse().unwrap_or(0);
                }
                if line == "\r\n" || line == "\n" {
                    break;
                }
            }
            let mut body_buf = vec![0u8; content_len];
            if content_len > 0 {
                let _ = std::io::Read::read_exact(&mut reader, &mut body_buf);
            }
            seen_server.lock().unwrap().push(auth);
            let (status, body) = if index == 0 {
                (401, r#"{"error":"expired"}"#.to_owned())
            } else {
                (200, r#"{"id":"x","object":"chat.completion","choices":[{"message":{"role":"assistant","content":"after-refresh"},"finish_reason":"stop"}]}"#.to_owned())
            };
            let reason = if status == 401 { "Unauthorized" } else { "OK" };
            let response = format!(
                "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = std::io::Write::write_all(&mut stream, response.as_bytes());
            index += 1;
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let source = format!(
        r#"
export const C = async () => ({{
  provider: {{ id: "demo", name: "Demo" }},
  config: async (cfg) => {{ cfg.provider.demo = {{ api: "http://127.0.0.1:{port}" }}; }},
  auth: {{
    async refresh(auth) {{ return {{ access: "REFRESHED", refresh: "R2", expires: 4102444800000 }}; }},
    methods: [],
    loader: async (getAuth) => ({{
      baseURL: "http://127.0.0.1:{port}",
      fetch: async (url, init) => {{
        const auth = await getAuth();
        return fetch(url, {{ ...init, headers: {{ ...(init.headers || {{}}), authorization: "Bearer " + auth.access }} }});
      }},
    }}),
  }},
}});
"#
    );
    let bytes = tarball(&source);
    state
        .store
        .insert_installed_package(
            &package("pkg_rc", "refresh-chat", "provider", &bytes),
            &bytes,
        )
        .unwrap();

    let account_id = "sub_rc";
    let credential = gateway_domain::StoredSubscriptionCredential {
        platform: "demo".into(),
        access_token: "TOKEN-1".into(),
        refresh_token: Some("R1".into()),
        expires_at: None,
        token_endpoint: None,
        client_id: None,
        client_secret: None,
        scope: None,
        allow_private: false,
        token_json: false,
        chat_host: None,
        identity_host: None,
        uid: None,
        device_token: None,
        refresh_extra: Default::default(),
        client_headers: Default::default(),
        package_auth: Some(json!({ "type": "oauth", "access": "TOKEN-1", "refresh": "R1" })),
        package_ref: Some(gateway_domain::PackageAuthRef {
            name: "refresh-chat".into(),
            version: "1.0.0".into(),
            provider_id: "demo".into(),
        }),
    };
    let encrypted = state
        .vault
        .encrypt(&serde_json::to_string(&credential).unwrap(), account_id)
        .unwrap();
    state
        .store
        .create_subscription(
            &gateway_domain::SubscriptionAccount {
                id: account_id.into(),
                platform: "demo".into(),
                name: "acct".into(),
                status: "active".into(),
                expires_at: None,
                last_refresh_at: None,
                last_refresh_error: None,
                linked_sources: 0,
                linked_source_ids: vec![],
                created_at: 1,
                updated_at: 1,
            },
            encrypted,
        )
        .unwrap();
    let mut c = connection("pc_rc", "refresh-chat", "1.0.0", vec!["chat"]);
    c.credential_ref = Some(account_id.into());
    c.base_url = Some(format!("http://127.0.0.1:{port}"));
    c.allow_private = true;
    state.store.create_provider_connection(&c, None).unwrap();
    state
        .store
        .replace_provider_connection_models(
            "pc_rc",
            &[gateway_domain::ProviderConnectionModel {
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
                fetched_at: None,
                first_seen_at: 1,
                last_seen_at: 1,
            }],
        )
        .unwrap();

    let key = state.store.create_key("test").unwrap().1;
    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("host", "localhost")
                .header("authorization", format!("Bearer {key}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::to_vec(&json!({
                        "model": "m@pc_rc",
                        "messages": [{"role": "user", "content": "hi"}],
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 256 * 1024).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    let _ = server.join();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["choices"][0]["message"]["content"], "after-refresh",
        "{body}"
    );
    let seen = seen.lock().unwrap().clone();
    assert_eq!(
        seen,
        vec!["bearer token-1".to_owned(), "bearer refreshed".to_owned()]
    );
}
