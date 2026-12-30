//! Gateway middleware: a package's JS runs in-process before routing.
//!
//! The properties pinned here are the reference's contract, each observed from
//! the wire: a changed model re-routes, `ctx.reject` sends nothing upstream, a
//! throwing or looping hook leaves the request as it was and is counted, and the
//! operator's options reach the hook.
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    response::IntoResponse,
    routing::post,
    Json, Router,
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_domain::{ProviderConnection, ProviderConnectionModel};
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::{packages::InstalledPackage, Store};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tower::ServiceExt;

fn context(dir: &std::path::Path) -> GatewayContext {
    GatewayContext {
        store: Arc::new(Store::open(&dir.join("db.sqlite")).unwrap()),
        data_dir: Some(dir.join("data")),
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

fn tarball(files: &[(&str, &str)]) -> Vec<u8> {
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

/// Install a middleware package. `manifest` is the `magpie` object's inside.
fn install(state: &GatewayContext, magpie: Value, source: &str) {
    let package_json = json!({
        "name": "@magpie-community/middleware-test",
        "version": "0.1.0",
        "type": "module",
        "magpie": magpie,
    })
    .to_string();
    let files = [("package.json", package_json.as_str()), ("mw.mjs", source)];
    let bytes = tarball(&files);
    let package = InstalledPackage {
        id: "pkg_mw".into(),
        package: "@magpie-community/middleware-test".into(),
        version: "0.1.0".into(),
        integrity: "sha512-test".into(),
        sha256: "c".repeat(64),
        size_bytes: bytes.len() as u64,
        installed_at: 1,
        active: true,
        disabled_at: None,
        manifest: json!({"kind": "middleware"}).to_string(),
        files: json!(["package/mw.mjs", "package/package.json"]).to_string(),
    };
    state
        .store
        .insert_installed_package(&package, &bytes)
        .unwrap();
    let dir = state.data_dir.as_deref().unwrap().join("plugins/pkg_mw");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, source) in files {
        std::fs::write(dir.join(name), source).unwrap();
    }
}

fn seed(state: &GatewayContext, base_url: &str) {
    state
        .store
        .create_provider_connection(
            &ProviderConnection {
                id: "pc_mw".into(),
                provider_id: "demo".into(),
                display_name: "mw".into(),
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
                created_at: 1,
                updated_at: 1,
                checkin_enabled: true,
            },
            None,
        )
        .unwrap();
    let model = |name: &str| ProviderConnectionModel {
        model: name.into(),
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
    };
    state
        .store
        .replace_provider_connection_models("pc_mw", &[model("m"), model("m2")])
        .unwrap();
}

struct Mock {
    base_url: String,
    bodies: Arc<Mutex<Vec<Value>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Mock {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Mock {
    async fn start() -> Self {
        Self::with_status(200).await
    }

    async fn with_status(status: u16) -> Self {
        let bodies: Arc<Mutex<Vec<Value>>> = Arc::default();
        let state = bodies.clone();
        let scripted = status;
        let app = Router::new()
            .route(
                "/v1/chat/completions",
                post(move |body: axum::body::Bytes| {
                    let bodies = state.clone();
                    async move {
                        let parsed: Value =
                            serde_json::from_slice(&body).unwrap_or(Value::Null);
                        bodies.lock().unwrap().push(parsed.clone());
                        if scripted != 200 {
                            return (
                                axum::http::StatusCode::from_u16(scripted).unwrap(),
                                Json(json!({"error": {"message": "unavailable", "type": "server_error"}})),
                            )
                                .into_response();
                        }
                        if parsed["stream"].as_bool() == Some(true) {
                            let frames = [
                                "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hello\"},\"finish_reason\":null}]}

",
                                "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":1,\"completion_tokens\":1,\"total_tokens\":2}}

",
                                "data: [DONE]

",
                            ];
                            return (
                                [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
                                frames.concat(),
                            )
                                .into_response();
                        }
                        Json(json!({
                            "id": "cmpl-mock",
                            "object": "chat.completion",
                            "choices": [{"index": 0, "message": {"role": "assistant", "content": "ok"}, "finish_reason": "stop"}],
                            "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
                        }))
                        .into_response()
                    }
                }),
            )
            .with_state(());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        Self {
            base_url,
            bodies,
            task,
        }
    }

    fn bodies(&self) -> Vec<Value> {
        self.bodies.lock().unwrap().clone()
    }
}

async fn chat(state: &GatewayContext, model: &str) -> (StatusCode, Value) {
    let key = state.store.create_key("mw-test").unwrap().1;
    let request = Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {key}"))
        .body(Body::from(
            json!({"model": model, "messages": [{"role": "user", "content": "hi"}]}).to_string(),
        ))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn activity(state: &GatewayContext) -> Value {
    let request = Request::builder()
        .method("GET")
        .uri("/api/v1/market/packages")
        .header("host", "localhost")
        .body(Body::empty())
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    let listed: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    listed["packages"]
        .as_array()
        .and_then(|packages| {
            packages
                .iter()
                .find(|package| package["id"] == "pkg_mw")
                .map(|package| package["activity"].clone())
        })
        .unwrap_or(Value::Null)
}

#[tokio::test]
async fn a_middleware_that_changes_the_model_reroutes_the_request() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    // `magpie.gateway` is the reference's alias for `magpie.middleware`.
    install(
        &state,
        json!({"gateway": "./mw.mjs"}),
        r#"
export function onRequest(body) {
  body.model = "m2";
  return body;
}
"#,
    );
    let mock = Mock::start().await;
    seed(&state, &mock.base_url);

    let (status, body) = chat(&state, "m").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(mock.bodies()[0]["model"], "m2");
}

#[tokio::test]
async fn ctx_reject_turns_the_request_away_before_any_upstream_call() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(
        &state,
        json!({"middleware": "./mw.mjs"}),
        r#"
export function onRequest(body, ctx) {
  return ctx.reject(403, "not this model");
}
"#,
    );
    let mock = Mock::start().await;
    seed(&state, &mock.base_url);

    let (status, body) = chat(&state, "m").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"]["code"], "MIDDLEWARE_REJECTED");
    assert_eq!(body["error"]["message"], "not this model");
    assert!(mock.bodies().is_empty(), "nothing may be sent upstream");
    assert_eq!(activity(&state).await["middleware"], 1);
}

#[tokio::test]
async fn a_throwing_middleware_leaves_the_request_as_it_was_and_is_counted() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(
        &state,
        json!({"middleware": "./mw.mjs"}),
        r#"
export function onRequest() {
  throw new Error("boom");
}
"#,
    );
    let mock = Mock::start().await;
    seed(&state, &mock.base_url);

    let (status, body) = chat(&state, "m").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Fail open: the body is the caller's own.
    assert_eq!(mock.bodies()[0]["model"], "m");
    let activity = activity(&state).await;
    assert_eq!(activity["middleware"], 1);
    assert_eq!(activity["middleware_failures"], 1);
    assert!(
        activity["last_error"]
            .as_str()
            .unwrap_or_default()
            .contains("boom"),
        "{activity}"
    );
}

#[tokio::test]
async fn a_middleware_that_busy_loops_is_interrupted_and_the_request_still_runs() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(
        &state,
        json!({"middleware": "./mw.mjs"}),
        r#"
export function onRequest() {
  while (true) {}
}
"#,
    );
    let mock = Mock::start().await;
    seed(&state, &mock.base_url);

    let (status, body) = chat(&state, "m").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(mock.bodies()[0]["model"], "m");
    let activity = activity(&state).await;
    assert_eq!(activity["middleware_failures"], 1, "{activity}");
    assert!(
        activity["last_error"]
            .as_str()
            .unwrap_or_default()
            .to_lowercase()
            .contains("interrupted"),
        "{activity}"
    );
}

#[tokio::test]
async fn operator_options_reach_the_middleware() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(
        &state,
        json!({"middleware": "./mw.mjs", "options": {"name": "default"}}),
        r#"
export function onRequest(body, ctx) {
  const name = (ctx.options && ctx.options.name) || "";
  return { ...body, messages: [{ role: "system", content: `prefix:${name}` }, ...(body.messages || [])] };
}
"#,
    );
    let mock = Mock::start().await;
    seed(&state, &mock.base_url);
    state
        .store
        .save_package_options("pkg_mw", &json!({"name": "alpha"}), 2)
        .unwrap();

    let (status, body) = chat(&state, "m").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(mock.bodies()[0]["messages"][0]["content"], "prefix:alpha");
}

/// `ctx.protocol` uses the reference's names; a ready-made middleware switches
/// on `chat` and would fall through on any other spelling.
#[tokio::test]
async fn the_context_protocol_uses_the_reference_names() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(
        &state,
        json!({"middleware": "./mw.mjs"}),
        r#"
export function onRequest(body, ctx) {
  return { ...body, messages: [{ role: "system", content: `protocol:${ctx.protocol}` }, ...(body.messages || [])] };
}
"#,
    );
    let mock = Mock::start().await;
    seed(&state, &mock.base_url);

    let (status, body) = chat(&state, "m").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(mock.bodies()[0]["messages"][0]["content"], "protocol:chat");
}

#[tokio::test]
async fn the_messages_entry_runs_middleware_too() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(
        &state,
        json!({"middleware": "./mw.mjs"}),
        r#"
export function onRequest(body, ctx) {
  if (ctx.protocol === "anthropic") return ctx.reject(429, "slow down");
  return body;
}
"#,
    );
    let mock = Mock::start().await;
    seed(&state, &mock.base_url);

    let key = state.store.create_key("mw-test").unwrap().1;
    let request = Request::builder()
        .method("POST")
        .uri("/v1/messages")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {key}"))
        .body(Body::from(
            json!({"model":"m","max_tokens":16,"messages":[{"role":"user","content":"hi"}]})
                .to_string(),
        ))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    assert_eq!(body["error"]["code"], "MIDDLEWARE_REJECTED", "{body}");
    assert!(mock.bodies().is_empty());
}

async fn chat_stream(state: &GatewayContext, model: &str) -> (StatusCode, String) {
    let key = state.store.create_key("mw-test").unwrap().1;
    let request = Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {key}"))
        .body(Body::from(
            json!({"model": model, "stream": true, "messages": [{"role": "user", "content": "hi"}]})
                .to_string(),
        ))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn onresponse_can_rewrite_a_whole_reply() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(
        &state,
        json!({"middleware": "./mw.mjs"}),
        r#"
export function onResponse(reply, ctx) {
  if (ctx.status !== 200) return;
  reply.choices[0].message.content = "masked";
  return reply;
}
"#,
    );
    let mock = Mock::start().await;
    seed(&state, &mock.base_url);

    let (status, body) = chat(&state, "m").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["choices"][0]["message"]["content"], "masked");
}

#[tokio::test]
async fn onevent_sees_and_rewrites_each_streamed_event() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(
        &state,
        json!({"middleware": "./mw.mjs"}),
        r#"
export function onEvent(event) {
  const choice = event.choices && event.choices[0];
  if (choice && choice.delta && typeof choice.delta.content === "string") {
    choice.delta.content = choice.delta.content.toUpperCase();
    return event;
  }
}
"#,
    );
    let mock = Mock::start().await;
    seed(&state, &mock.base_url);

    let (status, stream) = chat_stream(&state, "m").await;
    assert_eq!(status, StatusCode::OK);
    assert!(stream.contains("\"content\":\"HELLO\""), "{stream}");
    assert!(stream.contains("[DONE]"), "{stream}");
    let activity = activity(&state).await;
    assert!(
        activity["middleware_events"].as_u64().unwrap_or(0) >= 2,
        "{activity}"
    );
}

#[tokio::test]
async fn onevent_can_drop_an_event() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(
        &state,
        json!({"middleware": "./mw.mjs"}),
        r#"
export function onEvent(event) {
  const choice = event.choices && event.choices[0];
  if (choice && choice.finish_reason === "stop") return null;
}
"#,
    );
    let mock = Mock::start().await;
    seed(&state, &mock.base_url);

    let (status, stream) = chat_stream(&state, "m").await;
    assert_eq!(status, StatusCode::OK);
    // The finish frame was dropped from what the client sees, but the gateway
    // still judged the upstream stream complete and closed it with [DONE].
    assert!(!stream.contains("\"finish_reason\":\"stop\""), "{stream}");
    assert!(stream.contains("hello"), "{stream}");
    assert!(stream.contains("[DONE]"), "{stream}");
}

#[tokio::test]
async fn an_events_filter_keeps_nameless_chat_chunks_away() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(
        &state,
        json!({"middleware": "./mw.mjs"}),
        r#"
export const events = ["content_block_delta"];
export function onEvent(event) {
  event.marked = true;
  return event;
}
"#,
    );
    let mock = Mock::start().await;
    seed(&state, &mock.base_url);

    let (status, stream) = chat_stream(&state, "m").await;
    assert_eq!(status, StatusCode::OK);
    // Chat chunks carry no event name, so a named filter never sees them.
    assert!(!stream.contains("\"marked\":true"), "{stream}");
    let activity = activity(&state).await;
    // No activity at all: the package was never asked, so the console has no
    // line for it rather than a row of zeros.
    assert_eq!(
        activity["middleware_events"].as_u64().unwrap_or(0),
        0,
        "{activity}"
    );
}

/// `ctx.state` belongs to the request, not the call: a middleware that holds
/// text back across events (as `think-tags` does) must find it in the next
/// event of the same request.
#[tokio::test]
async fn ctx_state_is_shared_across_the_events_of_one_request() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(
        &state,
        json!({"middleware": "./mw.mjs"}),
        r#"
export function onEvent(ev, ctx) {
  const choice = ev.choices && ev.choices[0];
  if (!choice) return;
  const held = ctx.state.held || "";
  if (choice.delta && typeof choice.delta.content === "string" && !choice.finish_reason) {
    const combined = held + choice.delta.content;
    ctx.state.held = combined.slice(0, 5);
    choice.delta.content = combined.slice(5);
    return ev;
  }
  if (choice.finish_reason && held) {
    choice.delta.content = (choice.delta.content || "") + held;
    ctx.state.held = "";
    return ev;
  }
}
"#,
    );
    let mock = Mock::start().await;
    seed(&state, &mock.base_url);

    let (status, stream) = chat_stream(&state, "m").await;
    assert_eq!(status, StatusCode::OK);
    // The first delta was emptied, and the held text came back on the finish
    // frame — it could only come from the state the previous event left.
    assert!(stream.contains("\"content\":\"\""), "{stream}");
    assert!(stream.contains("\"content\":\"hello\""), "{stream}");
}

/// One more connection, for tests about which provider a body went to.
fn seed_named(state: &GatewayContext, id: &str, provider_id: &str, base_url: &str) {
    state
        .store
        .create_provider_connection(
            &ProviderConnection {
                id: id.into(),
                provider_id: provider_id.into(),
                display_name: id.into(),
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
            id,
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
                fetched_at: Some(1),
                first_seen_at: 1,
                last_seen_at: 1,
            }],
        )
        .unwrap();
}

/// `onProvider` runs per try, with the provider it is going to, and every try
/// starts from the body `onRequest` left — a change for one provider reaches no
/// other.
#[tokio::test]
async fn onprovider_changes_only_the_try_it_names() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(
        &state,
        json!({"middleware": "./mw.mjs"}),
        r#"
export function onProvider(body, ctx) {
  const first = body.messages && body.messages[0];
  if (!first) return;
  if (ctx.provider && ctx.provider.id === "vendor-a") {
    first.content = `for:${ctx.provider.origin || "none"}`;
    return body;
  }
}
"#,
    );
    let failing = Mock::with_status(503).await;
    let healthy = Mock::start().await;
    seed_named(&state, "pc_a", "vendor-a", &failing.base_url);
    seed_named(&state, "pc_b", "vendor-b", &healthy.base_url);
    state
        .store
        .save_route_group(
            "auto",
            None,
            Some("order"),
            &[
                ("pc_a".to_owned(), "m".to_owned(), 1),
                ("pc_b".to_owned(), "m".to_owned(), 1),
            ],
            1,
        )
        .unwrap();

    let (status, body) = chat(&state, "auto").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // The first provider got the rewritten body, with its own origin.
    let first = failing.bodies();
    assert_eq!(first.len(), 1, "{first:?}");
    let content = first[0]["messages"][0]["content"].as_str().unwrap_or("");
    assert!(content.starts_with("for:http://127.0.0.1"), "{first:?}");
    // The second try started over from the caller's body: the change for one
    // provider reached no other.
    let second = healthy.bodies();
    assert_eq!(second[0]["messages"][0]["content"], "hi", "{second:?}");
}

/// `onAccount` runs before anything of a subscription try is done, and
/// `{skip: true}` moves to the next candidate without resting the account.
#[tokio::test]
async fn onaccount_can_pass_an_account_over() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(
        &state,
        json!({"middleware": "./mw.mjs"}),
        r#"
export function onAccount(account) {
  if (account && account.name === "acct-a") return { skip: true };
}
"#,
    );
    let skipped = Mock::start().await;
    let healthy = Mock::start().await;
    state
        .store
        .create_subscription(
            &gateway_domain::SubscriptionAccount {
                id: "acct_a".into(),
                platform: "static_token".into(),
                name: "acct-a".into(),
                status: "active".into(),
                expires_at: None,
                last_refresh_at: None,
                last_refresh_error: None,
                linked_sources: 0,
                linked_source_ids: Vec::new(),
                created_at: 1,
                updated_at: 1,
            },
            "ciphertext-not-used".into(),
        )
        .unwrap();
    // The subscription connection is first; the middleware passes it over, so
    // its credential is never resolved and nothing is sent to it.
    state
        .store
        .create_provider_connection(
            &ProviderConnection {
                id: "pc_sub".into(),
                provider_id: "vendor-sub".into(),
                display_name: "sub".into(),
                site: None,
                implementation_kind: "first_party".into(),
                implementation_id: Some("openai-compatible".into()),
                package_name: None,
                package_version: None,
                package_sha256: None,
                execution_fingerprint: None,
                base_url: Some(skipped.base_url.clone()),
                allow_private: true,
                auth_kind: "static_token".into(),
                credential_ref: Some("acct_a".into()),
                capabilities: vec!["chat".into(), "models".into()],
                enabled: true,
                status: "ready".into(),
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
            "pc_sub",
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
                fetched_at: Some(1),
                first_seen_at: 1,
                last_seen_at: 1,
            }],
        )
        .unwrap();
    seed_named(&state, "pc_b", "vendor-b", &healthy.base_url);
    state
        .store
        .save_route_group(
            "auto",
            None,
            Some("order"),
            &[
                ("pc_sub".to_owned(), "m".to_owned(), 1),
                ("pc_b".to_owned(), "m".to_owned(), 1),
            ],
            1,
        )
        .unwrap();

    let (status, body) = chat(&state, "auto").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        skipped.bodies().is_empty(),
        "the skipped account got a request"
    );
    assert_eq!(healthy.bodies().len(), 1);

    // The pass-over is in the request's skip trace, not just implied.
    let request = Request::builder()
        .method("GET")
        .uri("/api/v1/requests")
        .header("host", "localhost")
        .body(Body::empty())
        .unwrap();
    let listed = router(state.clone()).oneshot(request).await.unwrap();
    let bytes = to_bytes(listed.into_body(), 1 << 20).await.unwrap();
    let rows: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    let id = rows[0]["id"].as_str().expect("request id");
    let request = Request::builder()
        .method("GET")
        .uri(format!("/api/v1/requests/{id}/skips"))
        .header("host", "localhost")
        .body(Body::empty())
        .unwrap();
    let skipped_rows = router(state.clone()).oneshot(request).await.unwrap();
    let bytes = to_bytes(skipped_rows.into_body(), 1 << 20).await.unwrap();
    let skips: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    assert!(
        skips.as_array().is_some_and(|rows| rows
            .iter()
            .any(|row| row["reason"] == "account_skipped_by_middleware")),
        "{skips}"
    );
}

async fn responses(state: &GatewayContext) -> (StatusCode, Value) {
    let key = state.store.create_key("mw-test").unwrap().1;
    let request = Request::builder()
        .method("POST")
        .uri("/v1/responses")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {key}"))
        .body(Body::from(
            json!({"model": "m", "input": "hi"}).to_string(),
        ))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn the_responses_entry_runs_request_middleware_on_responses_shape() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(
        &state,
        json!({"middleware": "./mw.mjs"}),
        r#"
export function onRequest(body, ctx) {
  if (ctx.protocol !== "responses") return ctx.reject(400, "wrong protocol");
  if (typeof body.input !== "string") return ctx.reject(400, "wrong shape");
  body.input = "rewritten";
  return body;
}
export function onProvider(body, ctx) {
  body.messages[0].content = "provider";
  return body;
}
"#,
    );
    let mock = Mock::start().await;
    seed(&state, &mock.base_url);

    let (status, body) = responses(&state).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(mock.bodies()[0]["messages"][0]["content"], "provider");
    assert_eq!(body["output_text"], "ok", "{body}");
}

async fn messages(state: &GatewayContext, stream: bool) -> (StatusCode, String) {
    let key = state.store.create_key("mw-test").unwrap().1;
    let request = Request::builder()
        .method("POST")
        .uri("/v1/messages")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {key}"))
        .body(Body::from(
            json!({"model": "m", "max_tokens": 16, "stream": stream,
                   "messages": [{"role": "user", "content": "hi"}]})
            .to_string(),
        ))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn the_messages_entry_gets_a_whole_reply_hook_too() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(
        &state,
        json!({"middleware": "./mw.mjs"}),
        r#"
export function onResponse(reply, ctx) {
  if (ctx.protocol !== "anthropic") return;
  reply.content = [{ type: "text", text: "masked" }];
  return reply;
}
"#,
    );
    let mock = Mock::start().await;
    seed(&state, &mock.base_url);

    let (status, body) = messages(&state, false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let payload: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    assert_eq!(payload["content"][0]["text"], "masked", "{body}");
}

#[tokio::test]
async fn the_messages_entry_streams_through_onevent() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(
        &state,
        json!({"middleware": "./mw.mjs"}),
        r#"
export const events = ["content_block_delta"];
export function onEvent(event, ctx) {
  if (ctx.protocol !== "anthropic") return;
  if (event.delta && event.delta.type === "text_delta") {
    event.delta.text = String(event.delta.text || "").toUpperCase();
    return event;
  }
}
"#,
    );
    let mock = Mock::start().await;
    seed(&state, &mock.base_url);

    let (status, stream) = messages(&state, true).await;
    assert_eq!(status, StatusCode::OK);
    assert!(stream.contains("\"text\":\"HELLO\""), "{stream}");
}
