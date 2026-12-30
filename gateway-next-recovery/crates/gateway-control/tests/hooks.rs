//! `magpie.hooks`: onRequest replaces the caller's body, onResponse hears a
//! finished request, onSignIn hears a refused credential once per account.
//!
//! Each property is observed from the wire (what the mock upstream received) or
//! from the hook's own state, never from the gateway's opinion of itself.
use axum::{
    body::{to_bytes, Body},
    http::Request,
    response::{IntoResponse, Response},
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
use std::{
    path::PathBuf,
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{net::TcpListener, task::JoinHandle};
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

fn host_binary() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let debug = exe.parent().unwrap().parent().unwrap();
    debug.join(format!(
        "gateway-provider-host{}",
        std::env::consts::EXE_SUFFIX
    ))
}

fn ready() -> bool {
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("node unavailable; skipping");
        return false;
    }
    let host = host_binary();
    if !host.is_file() {
        eprintln!("host missing; skipping");
        return false;
    }
    std::env::set_var("GATEWAY_PROVIDER_HOST", &host);
    true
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

/// The hook module: it stamps a system message with its own counters, and tries
/// to change the model when asked to — which must be rolled back whole.
const HOOKS: &str = r#"
let responses = 0;
let signins = 0;
export async function onRequest(body, ctx) {
  if (!body || typeof body !== "object") return undefined;
  const stamp = `hooked responses=${responses} signins=${signins} agent=${ctx.agent || ""} key=${ctx.key ? ctx.key.name : ""}`;
  // Each protocol gets the stamp where that protocol keeps a system prompt:
  // Anthropic Messages has a top-level `system`, the others a system message.
  const next = ctx.protocol === "anthropic"
    ? { ...body, system: body.system ? stamp + "\n" + body.system : stamp }
    : { ...body, messages: [{ role: "system", content: stamp }, ...(body.messages || [])] };
  const first = body.messages && body.messages[0] && body.messages[0].content;
  return { ...next, model: first === "bad-model" ? "evil" : body.model };
}
export async function onResponse(reply) { responses += 1; }
export async function onSignIn(event) { signins += 1; }
"#;

fn install(state: &GatewayContext) {
    let files = [
        (
            "package.json",
            r#"{"name":"@magpie-community/middleware-hooks-demo","version":"0.1.0","type":"module","magpie":{"hooks":"./hooks.mjs"}}"#,
        ),
        ("hooks.mjs", HOOKS),
    ];
    let bytes = tarball(&files);
    let package = InstalledPackage {
        id: "pkg_hooks".into(),
        package: "@magpie-community/middleware-hooks-demo".into(),
        version: "0.1.0".into(),
        integrity: "sha512-test".into(),
        sha256: "a".repeat(64),
        size_bytes: bytes.len() as u64,
        installed_at: 1,
        active: true,
        disabled_at: None,
        manifest: json!({"kind": "middleware", "hooks": true}).to_string(),
        files: json!(["package/hooks.mjs", "package/package.json"]).to_string(),
    };
    state
        .store
        .insert_installed_package(&package, &bytes)
        .unwrap();
    let dir = state.data_dir.as_deref().unwrap().join("plugins/pkg_hooks");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, source) in files {
        std::fs::write(dir.join(name), source).unwrap();
    }
}

fn seed(state: &GatewayContext, base_url: &str) {
    let now = 1;
    state
        .store
        .create_provider_connection(
            &ProviderConnection {
                id: "pc_hooks".into(),
                provider_id: "demo".into(),
                display_name: "hooks".into(),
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
            "pc_hooks",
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
                fetched_at: Some(now),
                first_seen_at: now,
                last_seen_at: now,
            }],
        )
        .unwrap();
}

struct Mock {
    base_url: String,
    bodies: Arc<Mutex<Vec<Value>>>,
    script: Arc<Mutex<Vec<u16>>>,
    task: JoinHandle<()>,
}

impl Drop for Mock {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Mock {
    /// `script` is one status per call; anything but 200 answers a credential
    /// refusal.
    async fn start(script: Vec<u16>) -> Self {
        let bodies: Arc<Mutex<Vec<Value>>> = Arc::default();
        let script: Arc<Mutex<Vec<u16>>> = Arc::new(Mutex::new(script));
        let state = (bodies.clone(), script.clone());
        let app = Router::new()
            .route("/v1/chat/completions", post(handle))
            .with_state(state);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        Self {
            base_url,
            bodies,
            script,
            task,
        }
    }

    fn bodies(&self) -> Vec<Value> {
        self.bodies.lock().unwrap().clone()
    }

    /// Replace the status script. Used after warming: the warm requests must
    /// succeed, the measured ones get their own statuses.
    fn set_script(&self, script: Vec<u16>) {
        *self.script.lock().unwrap() = script;
    }
}

/// The mock's shared state: bodies it received and the status script left.
type MockState = (Arc<Mutex<Vec<Value>>>, Arc<Mutex<Vec<u16>>>);

async fn handle(
    axum::extract::State((bodies, script)): axum::extract::State<MockState>,
    body: axum::body::Bytes,
) -> Response {
    bodies
        .lock()
        .unwrap()
        .push(serde_json::from_slice(&body).unwrap_or(Value::Null));
    let status = {
        let mut script = script.lock().unwrap();
        if script.is_empty() {
            200
        } else {
            script.remove(0)
        }
    };
    if status != 200 {
        return (
            axum::http::StatusCode::from_u16(status).unwrap(),
            Json(json!({"error": {"message": "Invalid API key", "type": "authentication_error"}})),
        )
            .into_response();
    }
    Json(json!({
        "id": "chatcmpl-mock",
        "object": "chat.completion",
        "choices": [{"index": 0, "message": {"role": "assistant", "content": "ok"}, "finish_reason": "stop"}],
        "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
    }))
    .into_response()
}

async fn chat(state: &GatewayContext, first: &str) -> (axum::http::StatusCode, Value) {
    let key = state.store.create_key("hooks-test").unwrap().1;
    let request = Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {key}"))
        .body(Body::from(
            json!({"model":"m","messages":[{"role":"user","content":first}]}).to_string(),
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

fn system_stamp(body: &Value) -> String {
    body["messages"][0]["content"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// The counters a hook reports, as `(responses, signins)`.
fn counters(body: &Value) -> Option<(u64, u64)> {
    let stamp = system_stamp(body);
    let rest = stamp.strip_prefix("hooked responses=")?;
    let (responses, rest) = rest.split_once(" signins=")?;
    // The stamp may carry more fields after the counters.
    let signins = rest.split_whitespace().next()?;
    Some((responses.parse().ok()?, signins.parse().ok()?))
}

/// One `name=value` field of the stamp (agent, key).
fn stamp_field(body: &Value, name: &str) -> String {
    let stamp = system_stamp(body);
    let needle = format!(" {name}=");
    stamp
        .split_once(&needle)
        .map(|(_, rest)| rest.split_whitespace().next().unwrap_or("").to_owned())
        .unwrap_or_default()
}

/// The first hook call to a freshly spawned host is a cold start: Node has to
/// start and import the module. Under load that can exceed a hook's budget, and
/// by design the request then proceeds *without* the hook. These tests measure
/// warm behaviour, so they warm the host first instead of asserting on whichever
/// attempt happened to be the first.
async fn warm(state: &GatewayContext, mock: &Mock) {
    for attempt in 0..40 {
        let (status, _) = chat(state, &format!("warm-{attempt}")).await;
        assert_eq!(status, 200, "the warm request must reach the upstream");
        if counters(mock.bodies().last().unwrap()).is_some() {
            // Let the fire-and-forget onResponse land before measuring.
            tokio::time::sleep(Duration::from_millis(300)).await;
            return;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("the hooks host never warmed");
}

/// Baseline counters for the measured sequence: a request whose own stamp is
/// read, then everyone after it is asserted as a delta from here.
async fn baseline(state: &GatewayContext, mock: &Mock) -> (u64, u64) {
    let (status, _) = chat(state, "baseline").await;
    assert_eq!(status, 200);
    tokio::time::sleep(Duration::from_millis(300)).await;
    // The stamp was written at the request's *start*; its own completion notice
    // lands during the sleep, so the next request sees one more.
    let (responses, signins) = counters(mock.bodies().last().unwrap()).expect("baseline hook ran");
    (responses + 1, signins)
}

#[tokio::test]
async fn onrequest_replaces_the_body_and_onresponse_hears_the_finished_request() {
    if !ready() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(&state);
    let mock = Mock::start(vec![]).await;
    seed(&state, &mock.base_url);
    warm(&state, &mock).await;
    let (responses, signins) = baseline(&state, &mock).await;

    let (status, _) = chat(&state, "one").await;
    assert_eq!(status, 200);
    // onResponse is fire-and-forget; give it a moment to land before the next
    // request's onRequest reads the counter.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (status, _) = chat(&state, "two").await;
    assert_eq!(status, 200);

    let bodies = mock.bodies();
    // The body was replaced before the upstream saw it, and each finished request
    // notified the hook exactly once.
    assert_eq!(
        counters(&bodies[bodies.len() - 2]),
        Some((responses, signins))
    );
    assert_eq!(
        counters(bodies.last().unwrap()),
        Some((responses + 1, signins))
    );
}

#[tokio::test]
async fn a_hook_that_changes_the_model_is_rolled_back_whole() {
    if !ready() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(&state);
    let mock = Mock::start(vec![]).await;
    seed(&state, &mock.base_url);
    warm(&state, &mock).await;
    let before = mock.bodies().len();

    let (status, _) = chat(&state, "bad-model").await;
    assert_eq!(status, 200);
    let body = mock.bodies().remove(before);
    // The model is the caller's, and the whole result was discarded — the system
    // message the same hook added is not there either.
    assert_eq!(body["model"], "m");
    assert_eq!(body["messages"][0]["content"], "bad-model");
}

#[tokio::test]
async fn onsignin_is_told_once_per_account_until_it_works_again() {
    if !ready() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(&state);
    // Warm and baseline on 200s, then the measured sequence: 401, 401, 200, 401,
    // 200.
    let mock = Mock::start(vec![]).await;
    seed(&state, &mock.base_url);
    warm(&state, &mock).await;
    let (responses, signins) = baseline(&state, &mock).await;
    mock.set_script(vec![401, 401, 200, 401, 200]);

    let mut stamps = Vec::new();
    for first in ["a", "b", "c", "d", "e"] {
        let _ = chat(&state, first).await;
        stamps.push(counters(mock.bodies().last().unwrap()).expect("hook ran"));
        // onSignIn is fire-and-forget like onResponse.
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    // A stamp is written when a request starts, so each row shows the previous
    // request's effect: `a`'s refusal is visible in `b`'s row, `b`'s duplicate is
    // suppressed (the count stays 1), `c`'s success re-arms the notice and `d`
    // raises it again.
    let expected = [
        (responses, signins),
        (responses + 1, signins + 1),
        (responses + 2, signins + 1),
        (responses + 3, signins + 1),
        (responses + 4, signins + 2),
    ];
    assert_eq!(stamps, expected);
}

/// The Messages entry runs the same request hook as the Chat entry: a hook that
/// maps a model or adds a system prompt must not depend on which endpoint the
/// client used.
#[tokio::test]
async fn onrequest_runs_for_the_messages_entry_too() {
    if !ready() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(&state);
    let mock = Mock::start(vec![]).await;
    seed(&state, &mock.base_url);
    warm(&state, &mock).await;

    let before = mock.bodies().len();
    let key = state.store.create_key("hooks-test").unwrap().1;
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
    assert_eq!(response.status(), 200);
    let _ = to_bytes(response.into_body(), 1 << 20).await.unwrap();

    let body = mock.bodies().remove(before);
    // The hook's Anthropic-side stamp (`system`) reached the upstream as the
    // canonical system message.
    assert_eq!(body["messages"][0]["role"], "system", "{body}");
    assert!(
        body["messages"][0]["content"]
            .as_str()
            .unwrap_or_default()
            .starts_with("hooked responses="),
        "{body}"
    );
}

/// `ctx.agent` and `ctx.key` carry the caller's label and key name; both are
/// display-only facts, and the token never appears.
#[tokio::test]
async fn the_hook_context_names_the_agent_and_the_key() {
    if !ready() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(&state);
    let mock = Mock::start(vec![]).await;
    seed(&state, &mock.base_url);
    warm(&state, &mock).await;

    let key = state.store.create_key("hooks-label").unwrap().1;
    let request = Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {key}"))
        .header("x-magpie-agent", "zcode")
        .body(Body::from(
            json!({"model":"m","messages":[{"role":"user","content":"ctx"}]}).to_string(),
        ))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), 200);
    let _ = to_bytes(response.into_body(), 1 << 20).await.unwrap();

    let body = mock.bodies().last().cloned().unwrap();
    assert_eq!(stamp_field(&body, "agent"), "zcode", "{body}");
    assert_eq!(stamp_field(&body, "key"), "hooks-label", "{body}");
}
