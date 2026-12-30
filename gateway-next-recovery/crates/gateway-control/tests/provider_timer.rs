//! A provider package's factory sidecar: its timers run between requests.
//!
//! Magpie keeps a provider plugin loaded so a factory's `setInterval` can report
//! vendor load through `input.magpie.load`. This gateway's chat requests are
//! isolated per call, so the factory also gets a sidecar just for its timers.
//! The test pins the observable part: enabling starts it, the report reaches the
//! load table, and disabling stops it.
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
use sha2::{Digest, Sha256};
use std::{path::PathBuf, process::Command, sync::Arc, time::Duration};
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

/// A factory that reports a load immediately and then on a timer, the way a
/// plugin with a vendor load endpoint does.
const PROVIDER: &str = r#"
export const P = async ({ magpie }) => {
  magpie.load("demo", { "m-live": 42 });
  setInterval(() => magpie.load("demo", { "m-live": 42 }), 100);
  return {
    provider: { id: "demo" },
    auth: { methods: [], loader: async () => ({ baseURL: "http://127.0.0.1:1", fetch: async (u, i) => fetch(u, i) }) },
  };
};
"#;

fn install(state: &GatewayContext) {
    let files = [
        (
            "package.json",
            r#"{"name":"@magpie-community/provider-demo","version":"0.1.0","type":"module","main":"./index.mjs"}"#,
        ),
        ("index.mjs", PROVIDER),
    ];
    let bytes = tarball(&files);
    let package = InstalledPackage {
        id: "pkg_provider".into(),
        package: "@magpie-community/provider-demo".into(),
        version: "0.1.0".into(),
        integrity: "sha512-test".into(),
        sha256: format!("{:x}", Sha256::digest(&bytes)),
        size_bytes: bytes.len() as u64,
        installed_at: 1,
        active: false,
        disabled_at: None,
        manifest: json!({"kind": "provider", "provider_ids": ["demo"]}).to_string(),
        files: json!(["package/index.mjs", "package/package.json"]).to_string(),
    };
    state
        .store
        .insert_installed_package(&package, &bytes)
        .unwrap();
}

async fn send(state: &GatewayContext, method: &str, uri: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "localhost")
        .header("content-type", "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn enabling_a_provider_starts_its_timer_sidecar_and_disabling_stops_it() {
    if !ready() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(&state);
    let (status, body) = send(
        &state,
        "POST",
        "/api/v1/market/packages/pkg_provider/enable",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // The factory reports immediately and every 100 ms; the sidecar relays the
    // report on stderr, and the gateway records it.
    let mut seen = None;
    for _ in 0..40 {
        if let Some(percent) = state.metrics.load_of("m-live", gateway_domain::now_ms()) {
            seen = Some(percent);
            break;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    assert_eq!(seen, Some(42), "the timer's report reached the load table");

    let (status, body) = send(
        &state,
        "POST",
        "/api/v1/market/packages/pkg_provider/disable",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Forget the last value, then prove nothing new arrives: the timer is gone.
    state.metrics.clear_load("m-live");
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(
        state.metrics.load_of("m-live", gateway_domain::now_ms()),
        None,
        "a disabled package must not keep reporting"
    );
}
