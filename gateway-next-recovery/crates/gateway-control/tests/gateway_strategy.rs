//! Plugin routing strategies: a gateway module's `strategies` order the seats.
//!
//! The reference contract is `strategies = { <name>: (pool, seats, options) =>
//! [indexes] }` in `*.gateway.js` (or `magpie.gateway`), named `<short>/<name>`.
//! This gateway runs it in the isolated host, one process per decision, so the
//! test also pins what happens when the module throws or answers with something
//! that is not a permutation: the listed order, and a reason the console shows.
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_domain::{ProviderConnection, ProviderConnectionModel};
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::{packages::InstalledPackage, Store};
use serde_json::{json, Value};
use std::{path::PathBuf, process::Command, sync::Arc};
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

const GATEWAY: &str = r#"
// Module state proves the host stays warm: `usage` survives between calls only
// if the module was imported once.
let usage = 0;
export async function onUsage() { usage += 1; }
export const strategies = {
  // The strategy is handed the seats and may only reorder them.
  reverse: (pool, seats) => seats.map((_, index) => seats.length - 1 - index),
  // Rotates by how many usage rows this module has seen.
  shifted: (pool, seats) => seats.map((_, index) => (index + usage) % seats.length),
  broken: () => { throw new Error("the vendor said no"); },
  short: () => [0],
  hang: () => new Promise((resolve) => setTimeout(() => resolve([0]), 5000)),
  // Reads its own option, the way `reserve/ceiling` reads `ceiling`.
  flagged: (pool, seats, options) =>
    options && options.reverse ? seats.map((_, index) => seats.length - 1 - index) : seats.map((_, index) => index),
  // Orders by the seat's decayed token total (`tokens`) — the same figure the
  // built-in `usage` reads. A member with no traffic (`null`) goes first.
  byTokens: (pool, seats) =>
    seats.map((_, index) => index).sort((a, b) => (seats[a].tokens || 0) - (seats[b].tokens || 0)),
  // Orders by the seat's `pace` (allowance per hour to the next deadline),
  // highest first; unknown (`null`) goes last.
  byPace: (pool, seats) =>
    seats.map((_, index) => index).sort((a, b) => {
      const x = seats[a].pace, y = seats[b].pace;
      if (x == null && y == null) return a - b;
      if (x == null) return 1;
      if (y == null) return -1;
      return y - x;
    }),
};
"#;

fn install(state: &GatewayContext) {
    let files = [
        (
            "package.json",
            r#"{"name":"@magpie-community/middleware-demo","version":"0.1.0","type":"module","magpie":{"gateway":"./gw.js"}}"#,
        ),
        ("gw.js", GATEWAY),
    ];
    let bytes = tarball(&files);
    let package = InstalledPackage {
        id: "pkg_gw".into(),
        package: "@magpie-community/middleware-demo".into(),
        version: "0.1.0".into(),
        integrity: "sha512-test".into(),
        sha256: "a".repeat(64),
        size_bytes: bytes.len() as u64,
        installed_at: 1,
        active: true,
        disabled_at: None,
        // The installer records this flag from the manifest; the fixture sets it
        // so the discovery path under test is the same one a real install hits.
        manifest: json!({"kind": "middleware", "gateway": true}).to_string(),
        files: json!(["package/gw.js", "package/package.json"]).to_string(),
    };
    state
        .store
        .insert_installed_package(&package, &bytes)
        .unwrap();
    // Materialise it the way `enable` does: the warm host needs a directory that
    // outlives one decision.
    let dir = state
        .data_dir
        .as_deref()
        .expect("the test context sets data_dir")
        .join("plugins")
        .join("pkg_gw");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, source) in files {
        std::fs::write(dir.join(name), source).unwrap();
    }
}

fn seed(state: &GatewayContext, id: &str) {
    let now = 1;
    state
        .store
        .create_provider_connection(
            &ProviderConnection {
                id: format!("pc_{id}"),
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
            &format!("pc_{id}"),
            &[ProviderConnectionModel {
                model: format!("m-{id}"),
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

fn order(body: &Value) -> Vec<String> {
    body["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| member["source_id"].as_str().unwrap().to_owned())
        .collect()
}

async fn group_with(state: &GatewayContext, strategy: &str, saved: &mut Value) {
    let (status, body) = send(
        state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"auto","strategy":strategy,"members":[
            {"source_id":"pc_a","model":"m-a"},
            {"source_id":"pc_b","model":"m-b"}
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    *saved = body;
}

#[tokio::test]
async fn a_gateway_module_strategy_orders_the_group_and_discovery_lists_it() {
    if !ready() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(&state);
    seed(&state, "a");
    seed(&state, "b");
    let mut saved = Value::Null;
    group_with(&state, "demo/reverse", &mut saved).await;

    // The picker's source lists it under `<short>/<name>`.
    let (status, listing) = send(&state, "GET", "/api/v1/strategies", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{listing}");
    let plugins = listing["plugins"].as_array().unwrap();
    // Every declared strategy is listed; none is filtered by name.
    assert_eq!(plugins.len(), 8, "{listing}");
    assert!(plugins
        .iter()
        .any(|entry| entry["id"] == "demo/reverse" && entry["package_id"] == "pkg_gw"));

    // The plan is what a request would follow: the module's order.
    let (status, planned) = send(&state, "GET", "/api/v1/groups/auto/plan", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{planned}");
    assert_eq!(order(&planned), ["pc_b", "pc_a"]);
    assert_eq!(planned["strategy"], "demo/reverse");
    assert_eq!(planned["strategy_fallback"], Value::Null);
}

/// The Plugins page's "how many calls, how slow, how many failed" line comes
/// from the same decision path that routes traffic.
#[tokio::test]
async fn a_decision_is_counted_in_the_packages_activity() {
    if !ready() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(&state);
    seed(&state, "a");
    seed(&state, "b");
    let mut saved = Value::Null;
    group_with(&state, "demo/reverse", &mut saved).await;
    // One plan read runs the strategy once.
    let (status, _) = send(&state, "GET", "/api/v1/groups/auto/plan", Value::Null).await;
    assert_eq!(status, StatusCode::OK);

    let (status, listed) = send(&state, "GET", "/api/v1/market/packages", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let package = listed["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|package| package["id"] == "pkg_gw")
        .expect("installed package");
    let activity = &package["activity"];
    assert_eq!(activity["strategies"], 1, "{listed}");
    assert_eq!(activity["strategy_failures"], 0, "{listed}");
    // An untouched hook has no line at all rather than a row of zeros.
    assert_eq!(activity["requests"], 0);
    assert!(activity["last_at"].as_u64().unwrap() > 0);
}

/// Options are the operator's override of the package's `magpie.options`, and a
/// strategy receives them. Clearing goes back to the declared defaults.
#[tokio::test]
async fn operator_options_reach_the_strategy_and_clearing_restores_the_defaults() {
    if !ready() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(&state);
    seed(&state, "a");
    seed(&state, "b");
    let mut saved = Value::Null;
    group_with(&state, "demo/flagged", &mut saved).await;

    // No override and no declared default: the strategy sees `{}` and keeps the
    // listed order.
    let (_, planned) = send(&state, "GET", "/api/v1/groups/auto/plan", Value::Null).await;
    assert_eq!(order(&planned), ["pc_a", "pc_b"], "{planned}");

    let (status, stored) = send(
        &state,
        "PUT",
        "/api/v1/market/packages/pkg_gw/options",
        json!({"options": {"reverse": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{stored}");
    assert_eq!(stored["options"]["reverse"], true);
    let (_, planned) = send(&state, "GET", "/api/v1/groups/auto/plan", Value::Null).await;
    assert_eq!(order(&planned), ["pc_b", "pc_a"], "{planned}");

    // A non-object is refused, and so is an oversized one.
    let (status, body) = send(
        &state,
        "PUT",
        "/api/v1/market/packages/pkg_gw/options",
        json!({"options": [1, 2]}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "OPTIONS_NOT_OBJECT");
    let big = "x".repeat(17 * 1024);
    let (status, body) = send(
        &state,
        "PUT",
        "/api/v1/market/packages/pkg_gw/options",
        json!({"options": {"big": big}}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "OPTIONS_TOO_LARGE");

    // `null` clears the override.
    let (status, cleared) = send(
        &state,
        "PUT",
        "/api/v1/market/packages/pkg_gw/options",
        json!({"options": null}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{cleared}");
    assert_eq!(cleared["options"], Value::Null);
    let (_, planned) = send(&state, "GET", "/api/v1/groups/auto/plan", Value::Null).await;
    assert_eq!(order(&planned), ["pc_a", "pc_b"], "{planned}");
}

#[tokio::test]
async fn a_strategy_that_throws_falls_back_to_the_listed_order_with_a_reason() {
    if !ready() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(&state);
    seed(&state, "a");
    seed(&state, "b");
    let mut saved = Value::Null;
    group_with(&state, "demo/broken", &mut saved).await;
    let (status, planned) = send(&state, "GET", "/api/v1/groups/auto/plan", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{planned}");
    assert_eq!(order(&planned), ["pc_a", "pc_b"], "the listed order");
    assert!(
        planned["strategy_fallback"]
            .as_str()
            .is_some_and(|reason| !reason.is_empty()),
        "{planned}"
    );
}

/// The whole point of the warm host: the module is imported once, so its state
/// survives between calls — here, the `onUsage` counter changes the next order.
#[tokio::test]
async fn the_module_stays_loaded_and_onusage_sees_finished_requests() {
    if !ready() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(&state);
    seed(&state, "a");
    seed(&state, "b");
    let mut saved = Value::Null;
    group_with(&state, "demo/shifted", &mut saved).await;

    // Before any finished request the rotation is zero: the listed order.
    let (_, planned) = send(&state, "GET", "/api/v1/groups/auto/plan", Value::Null).await;
    assert_eq!(order(&planned), ["pc_a", "pc_b"], "{planned}");

    // A request that fails at the transport still finishes and records a row.
    let key = state.store.create_key("usage-test").unwrap().1;
    let request = Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {key}"))
        .body(Body::from(
            json!({"model":"m-a@pc_a","messages":[{"role":"user","content":"hi"}]}).to_string(),
        ))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    let _ = to_bytes(response.into_body(), 1 << 20).await;

    // `onUsage` ran in the same host, so the module's counter moved and the next
    // order is rotated. A one-process-per-call host would still say zero.
    let (_, planned) = send(&state, "GET", "/api/v1/groups/auto/plan", Value::Null).await;
    assert_eq!(order(&planned), ["pc_b", "pc_a"], "{planned}");
}

/// A strategy that never answers costs one call: the host is killed, the plan
/// falls back with a reason, and the next decision starts a fresh host.
#[tokio::test]
async fn a_hung_strategy_is_killed_and_the_next_call_still_works() {
    if !ready() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(&state);
    seed(&state, "a");
    seed(&state, "b");
    let mut saved = Value::Null;
    group_with(&state, "demo/hang", &mut saved).await;

    let (status, planned) = send(&state, "GET", "/api/v1/groups/auto/plan", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{planned}");
    assert_eq!(order(&planned), ["pc_a", "pc_b"], "the listed order");
    assert!(
        planned["strategy_fallback"]
            .as_str()
            .is_some_and(|reason| !reason.is_empty()),
        "{planned}"
    );

    // A different strategy on the same package works: the dead host was replaced.
    let (status, _) = send(
        &state,
        "PUT",
        "/api/v1/groups",
        json!({"name":"auto","strategy":"demo/reverse","members":[
            {"source_id":"pc_a","model":"m-a"},
            {"source_id":"pc_b","model":"m-b"}
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, planned) = send(&state, "GET", "/api/v1/groups/auto/plan", Value::Null).await;
    assert_eq!(order(&planned), ["pc_b", "pc_a"], "{planned}");
    assert_eq!(planned["strategy_fallback"], Value::Null);
}

#[tokio::test]
async fn an_answer_that_is_not_a_permutation_is_refused() {
    if !ready() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(&state);
    seed(&state, "a");
    seed(&state, "b");
    let mut saved = Value::Null;
    // `short` returns one index for two seats: adding nothing and dropping a
    // candidate. A strategy may only reorder, so this must not be used.
    group_with(&state, "demo/short", &mut saved).await;
    let (status, planned) = send(&state, "GET", "/api/v1/groups/auto/plan", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{planned}");
    assert_eq!(order(&planned), ["pc_a", "pc_b"]);
    assert!(planned["strategy_fallback"].is_string(), "{planned}");
}

/// A plugin strategy sees the same `tokens` figure the built-in `usage` reads:
/// decayed tokens sent through the member lately. With a trace of traffic on
/// `pc_b` and none on `pc_a`, `byTokens` puts `pc_a` (no traffic) first.
#[tokio::test]
async fn a_plugin_strategy_reads_the_same_token_total_as_the_builtins() {
    if !ready() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(&state);
    seed(&state, "a");
    seed(&state, "b");
    let now = gateway_domain::now_ms();
    let usage = gateway_domain::Usage {
        input_tokens: Some(300),
        output_tokens: Some(200),
        total_tokens: Some(500),
        ..Default::default()
    };
    state
        .store
        .record(&gateway_domain::RequestRecord {
            id: "r_tok".into(),
            source_id: "pc_b".into(),
            model: "m-b".into(),
            key_id: None,
            status: "success".into(),
            status_code: 200,
            error_code: None,
            stream: false,
            ttfb_ms: None,
            duration_ms: 100,
            usage,
            purpose: None,
            agent: None,
            cost_usd: None,
            created_at: now - 1_000,
        })
        .unwrap();
    let mut saved = Value::Null;
    group_with(&state, "demo/byTokens", &mut saved).await;
    let (status, planned) = send(&state, "GET", "/api/v1/groups/auto/plan", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{planned}");
    assert_eq!(planned["strategy_fallback"], Value::Null, "{planned}");
    assert_eq!(order(&planned), ["pc_a", "pc_b"], "{planned}");
}

/// The `pace` figure (allowance left per hour to the soonest deadline) reaches
/// a plugin strategy too: a member with a reading and a deadline sorts ahead of
/// one with no reading (unknown, never treated as zero).
#[tokio::test]
async fn a_plugin_strategy_reads_the_same_pace_figure_as_the_builtin() {
    if !ready() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(&state);
    seed(&state, "a");
    seed(&state, "b");
    // A reading on `pc_b` only: 20% used of a window resetting in an hour ->
    // pace 0.8/h; `pc_a` has no reading at all (unknown).
    let now = gateway_domain::now_ms();
    let reading = gateway_control::allowance::parse_usage(
        &json!({"windows": [{"name": "w", "used": 20, "resetsAt": now + 3_600_000}]}),
        "test",
        now,
    );
    state.allowances.put("pc_b", reading);
    let mut saved = Value::Null;
    group_with(&state, "demo/byPace", &mut saved).await;
    let (status, planned) = send(&state, "GET", "/api/v1/groups/auto/plan", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{planned}");
    assert_eq!(planned["strategy_fallback"], Value::Null, "{planned}");
    // Highest pace first; unknown (pc_a) last.
    assert_eq!(order(&planned), ["pc_b", "pc_a"], "{planned}");
}
