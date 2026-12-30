//! Page reads, in the reference's spelling: a page written for magpie asks for
//! `usage:summary` and `providers:list` and declares those permissions at the
//! top level of package.json. This gateway must answer both without the page
//! being rewritten.
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_domain::{RequestRecord, Usage};
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::{packages::InstalledPackage, Store};
use serde_json::{json, Value};
use std::sync::Arc;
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

/// A page package in the reference's layout: `permissions` at the top level,
/// a panel for the built-in Usage page, one row item, and a page that takes the
/// Usage page's place.
fn install(state: &GatewayContext) {
    let files = [
        (
            "package.json",
            r#"{"name":"@magpie-community/page-usage-demo","version":"0.1.0","magpie":{"page":{"title":"Usage glance","file":"page/index.html","replaces":"usage"},"panels":[{"slot":"usage","file":"page/panel.html","title":"Top models"},{"slot":"nowhere","file":"page/x.html"}],"actions":[{"id":"check","menu":"provider","title":"Check balance","titles":{"zh":"查余额"}},{"id":"Bad Id","menu":"provider"}]},"permissions":["usage:summary","providers:list"]}"#,
        ),
        ("page/index.html", "<!doctype html><p>hi</p>"),
        ("page/panel.html", "<!doctype html><p>panel</p>"),
    ];
    let bytes = tarball(&files);
    let package = InstalledPackage {
        id: "pkg_page".into(),
        package: "@magpie-community/page-usage-demo".into(),
        version: "0.1.0".into(),
        integrity: "sha512-test".into(),
        sha256: "b".repeat(64),
        size_bytes: bytes.len() as u64,
        installed_at: 1,
        active: true,
        disabled_at: None,
        manifest: json!({"kind": "page", "page": {"file": "page/index.html"}}).to_string(),
        files: json!([
            "package/page/index.html",
            "package/page/panel.html",
            "package/package.json"
        ])
        .to_string(),
    };
    state
        .store
        .insert_installed_package(&package, &bytes)
        .unwrap();
    let dir = state.data_dir.as_deref().unwrap().join("plugins/pkg_page");
    std::fs::create_dir_all(dir.join("page")).unwrap();
    for (name, source) in files {
        std::fs::write(dir.join(name), source).unwrap();
    }
}

/// A page package that adds a page of its own: no `replaces`, no panels — the
/// shape the console's sidebar has to list as a clickable page.
fn install_plain_page(state: &GatewayContext) {
    let files = [
        (
            "package.json",
            r#"{"name":"@magpie-community/page-fingerprint-demo","version":"0.2.0","magpie":{"page":{"title":"Fingerprint board","file":"page/index.html","icon":"page/icon.svg"}},"permissions":["usage:summary"]}"#,
        ),
        ("page/index.html", "<!doctype html><p>fingerprint</p>"),
    ];
    let bytes = tarball(&files);
    let package = InstalledPackage {
        id: "pkg_plain".into(),
        package: "@magpie-community/page-fingerprint-demo".into(),
        version: "0.2.0".into(),
        integrity: "sha512-test".into(),
        sha256: "c".repeat(64),
        size_bytes: bytes.len() as u64,
        installed_at: 2,
        active: true,
        disabled_at: None,
        manifest: json!({"kind": "page", "page": {"file": "page/index.html"}}).to_string(),
        files: json!(["package/page/index.html", "package/package.json"]).to_string(),
    };
    state
        .store
        .insert_installed_package(&package, &bytes)
        .unwrap();
    let dir = state.data_dir.as_deref().unwrap().join("plugins/pkg_plain");
    std::fs::create_dir_all(dir.join("page")).unwrap();
    for (name, source) in files {
        std::fs::write(dir.join(name), source).unwrap();
    }
}

/// A page package that declares `usage:day` — the read the Coding Daily page
/// uses for one day's spend (a narrower permission than `usage:summary`).
fn install_day_page(state: &GatewayContext) {
    let files = [
        (
            "package.json",
            r#"{"name":"@magpie-community/page-day-card-demo","version":"0.1.0","magpie":{"page":{"title":"Day card","file":"page/index.html"}},"permissions":["usage:day"]}"#,
        ),
        ("page/index.html", "<!doctype html><p>day</p>"),
    ];
    let bytes = tarball(&files);
    let package = InstalledPackage {
        id: "pkg_day".into(),
        package: "@magpie-community/page-day-card-demo".into(),
        version: "0.1.0".into(),
        integrity: "sha512-test".into(),
        sha256: "d".repeat(64),
        size_bytes: bytes.len() as u64,
        installed_at: 3,
        active: true,
        disabled_at: None,
        manifest: json!({"kind": "page", "page": {"file": "page/index.html"}}).to_string(),
        files: json!(["package/page/index.html", "package/package.json"]).to_string(),
    };
    state
        .store
        .insert_installed_package(&package, &bytes)
        .unwrap();
    let dir = state.data_dir.as_deref().unwrap().join("plugins/pkg_day");
    std::fs::create_dir_all(dir.join("page")).unwrap();
    for (name, source) in files {
        std::fs::write(dir.join(name), source).unwrap();
    }
}

async fn post(state: &GatewayContext, uri: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("POST")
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

async fn get(state: &GatewayContext, uri: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("GET")
        .uri(uri)
        .header("host", "localhost")
        .body(Body::empty())
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn put(state: &GatewayContext, uri: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("PUT")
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

fn record(state: &GatewayContext, id: &str, status: &str, input: u64, output: u64, cost: f64) {
    state
        .store
        .record(&RequestRecord {
            id: id.into(),
            source_id: "pc_page".into(),
            model: "m".into(),
            key_id: None,
            status: status.into(),
            status_code: if status == "success" { 200 } else { 500 },
            error_code: None,
            stream: false,
            ttfb_ms: None,
            duration_ms: 5,
            usage: Usage {
                input_tokens: Some(input),
                output_tokens: Some(output),
                total_tokens: Some(input + output),
                ..Default::default()
            },
            purpose: None,
            agent: None,
            cost_usd: Some(cost),
            created_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis() as u64
                - 1_000,
        })
        .unwrap();
}

async fn session(state: &GatewayContext) -> String {
    let (status, opened) = post(
        state,
        "/api/v1/market/packages/pkg_page/page/open",
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{opened}");
    opened["base"].as_str().expect("session base").to_owned()
}

#[tokio::test]
async fn the_reference_reads_work_with_top_level_permissions() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(&state);
    record(&state, "r1", "success", 100, 20, 0.001);
    record(&state, "r2", "error", 50, 0, 0.0);
    let base = session(&state).await;

    let (status, summary) = post(
        &state,
        &format!("{base}/read"),
        json!({"name":"usage:summary","params":{"period":"7d"}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{summary}");
    let data = &summary["data"];
    assert_eq!(data["calls"], 2, "{summary}");
    assert_eq!(data["errors"], 1, "{summary}");
    assert_eq!(data["tokens"], 170, "{summary}");
    assert_eq!(data["cost"], 0.001, "{summary}");
    assert_eq!(data["models"][0]["model"], "m", "{summary}");

    let (status, providers) = post(
        &state,
        &format!("{base}/read"),
        json!({"name":"providers:list"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{providers}");
    assert!(providers["data"].is_array(), "{providers}");
}

#[tokio::test]
async fn an_undeclared_read_and_a_bad_period_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(&state);
    let base = session(&state).await;

    // The page declares usage:summary and providers:list only.
    let (status, body) = post(&state, &format!("{base}/read"), json!({"name":"requests"})).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"]["code"], "PAGE_READ_NOT_PERMITTED");

    let (status, body) = post(
        &state,
        &format!("{base}/read"),
        json!({"name":"usage:summary","params":{"period":"year"}}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "PAGE_READ_PARAMS_INVALID");
}

#[tokio::test]
async fn usage_day_is_served_with_its_window_and_counts() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install_day_page(&state);
    record(&state, "r1", "success", 100, 20, 0.001);
    record(&state, "r2", "error", 50, 0, 0.0);
    // `pkg_page` declares usage:summary only: a page must not get `usage:day`
    // just because its permission names the same family.
    install(&state);
    let base = session(&state).await;
    let (status, refused) = post(
        &state,
        &format!("{base}/read"),
        json!({"name":"usage:day","params":{"date":"2026-12-20"}}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    assert_eq!(refused["error"]["code"], "PAGE_READ_NOT_PERMITTED");

    let dir_day = tempfile::tempdir().unwrap();
    let state = context(dir_day.path());
    install_day_page(&state);
    record(&state, "r1", "success", 100, 20, 0.001);
    record(&state, "r2", "error", 50, 0, 0.0);
    // A session for the package that declares usage:day. `session()` opens
    // pkg_page, so open the day package's own session here.
    let (status, opened) = post(
        &state,
        "/api/v1/market/packages/pkg_day/page/open",
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{opened}");
    let base = opened["base"].as_str().unwrap().to_owned();
    // `record` stamps "now"; ask for today's UTC date so the window contains it.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let days = now / 86_400_000;
    let (y, m, d) = gateway_control::civil_from_days(days as i64);
    let today = format!("{y:04}-{m:02}-{d:02}");

    let (status, body) = post(
        &state,
        &format!("{base}/read"),
        json!({"name":"usage:day","params":{"date":today,"tz":"Asia/Shanghai"}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let data = &body["data"];
    assert_eq!(data["date"], today, "{body}");
    assert_eq!(data["from"], today, "{body}");
    assert_eq!(data["calls"], 2, "{body}");
    assert_eq!(data["errors"], 1, "{body}");
    assert_eq!(data["cost"], 0.001, "{body}");
    // Both rows carried cost_usd (0.0 counts as priced), so nothing is unpriced.
    assert_eq!(data["unpriced"], 0, "{body}");
    assert_eq!(data["models"][0]["model"], "m", "{body}");

    // A week window from `from` to `date` spans both days.
    let (status, body) = post(
        &state,
        &format!("{base}/read"),
        json!({"name":"usage:day","params":{"date":today,"from":"2000-01-01"}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["calls"], 2, "{body}");

    // The Day card's first call is `{ date: "", tz }` — it asks the gateway what
    // today is and which days it has. Refusing that made the card read
    // "Couldn't read usage", so an empty date answers with today's window.
    let (status, body) = post(
        &state,
        &format!("{base}/read"),
        json!({"name":"usage:day","params":{"date":"","tz":"Asia/Shanghai"}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let data = &body["data"];
    assert_eq!(data["date"], today, "{body}");
    assert_eq!(data["today"], today, "{body}");
    assert_eq!(data["calls"], 2, "{body}");
    // `days` is what the card computes its streak, average and cache hit rate
    // from: one row per UTC day with the flat token fields it reads.
    let days = data["days"].as_array().expect("days array");
    assert_eq!(days.len(), 1, "{body}");
    assert_eq!(days[0]["date"], today, "{body}");
    assert_eq!(days[0]["calls"], 2, "{body}");
    assert_eq!(days[0]["input"], 150, "{body}");
    assert_eq!(days[0]["output"], 20, "{body}");
    assert!(days[0].get("cacheRead").is_some(), "{body}");
    assert!(days[0].get("cacheUnknown").is_some(), "{body}");

    // `from: "all"` is the card's "all time" span: every day with traffic, and
    // the literal is echoed back so the page knows it got a window.
    let (status, body) = post(
        &state,
        &format!("{base}/read"),
        json!({"name":"usage:day","params":{"date":today,"from":"all"}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["from"], "all", "{body}");
    assert_eq!(body["data"]["calls"], 2, "{body}");

    // A malformed date is still a parameter error, not a panic.
    for params in [json!({"date":"not-a-date"}), json!({"date":"2026-13-01"})] {
        let (status, body) = post(
            &state,
            &format!("{base}/read"),
            json!({"name":"usage:day","params":params}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "PAGE_READ_PARAMS_INVALID", "{body}");
    }
}

#[tokio::test]
async fn panels_actions_and_the_replaced_page_are_listed() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(&state);

    let (status, body) = get(&state, "/api/v1/market/panels").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let panels = body["panels"].as_array().expect("panels");
    // The slot the reference does not draw is dropped, not invented into another.
    assert_eq!(panels.len(), 1, "{body}");
    assert_eq!(panels[0]["slot"], "usage");
    assert_eq!(panels[0]["file"], "page/panel.html");
    assert_eq!(panels[0]["title"], "Top models");
    assert_eq!(
        panels[0]["permissions"],
        json!(["usage:summary", "providers:list"])
    );
    let pages = body["pages"].as_array().expect("pages");
    assert_eq!(pages.len(), 1, "{body}");
    assert_eq!(pages[0]["replaces"], "usage");
    assert_eq!(pages[0]["name"], "@magpie-community/page-usage-demo");

    let (status, body) = get(&state, "/api/v1/market/actions").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let actions = body["actions"].as_array().expect("actions");
    // The malformed id is refused at the declaration, not handed to a menu.
    assert_eq!(actions.len(), 1, "{body}");
    assert_eq!(actions[0]["id"], "check");
    assert_eq!(actions[0]["menu"], "provider");
    assert_eq!(actions[0]["titles"]["zh"], "查余额");
    assert_eq!(actions[0]["page_title"], "Usage glance");
}

#[tokio::test]
async fn page_entries_list_enabled_page_packages_with_or_without_replaces() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(&state);
    install_plain_page(&state);

    let (status, body) = get(&state, "/api/v1/market/panels").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let entries = body["entries"].as_array().expect("entries");
    assert_eq!(entries.len(), 2, "{body}");
    let plain = entries
        .iter()
        .find(|entry| entry["package_id"] == "pkg_plain")
        .expect("plain page entry");
    assert_eq!(plain["title"], "Fingerprint board");
    assert_eq!(plain["icon"], "page/icon.svg");
    assert!(plain["replaces"].is_null(), "{plain}");
    assert_eq!(plain["permissions"], json!(["usage:summary"]));
    let replaced = entries
        .iter()
        .find(|entry| entry["package_id"] == "pkg_page")
        .expect("replacing page entry");
    assert_eq!(replaced["replaces"], "usage");
    // `pages` stays the replaces-only subset; the plain page is in `entries` only.
    let pages = body["pages"].as_array().expect("pages");
    assert_eq!(pages.len(), 1, "{body}");
    assert_eq!(pages[0]["package_id"], "pkg_page");

    // A disabled package drops out of the sidebar list as well as the panels.
    state
        .store
        .disable_installed_package("pkg_plain", 2)
        .unwrap();
    let (status, body) = get(&state, "/api/v1/market/panels").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let entries = body["entries"].as_array().expect("entries");
    assert_eq!(entries.len(), 1, "{body}");
    assert_eq!(entries[0]["package_id"], "pkg_page");
}

#[tokio::test]
async fn a_panel_opens_only_at_a_declared_file() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(&state);

    let (status, opened) = post(
        &state,
        "/api/v1/market/packages/pkg_page/page/open",
        json!({"file": "page/panel.html"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{opened}");
    assert!(opened["frame_url"]
        .as_str()
        .is_some_and(|url| url.ends_with("/page/panel.html")));

    let (status, body) = post(
        &state,
        "/api/v1/market/packages/pkg_page/page/open",
        json!({"file": "page/secret.html"}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"]["code"], "PAGE_FILE_NOT_DECLARED");

    let (status, body) = post(
        &state,
        "/api/v1/market/packages/pkg_page/page/open",
        json!({"file": "../db.sqlite"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "PAGE_FILE_INVALID");
}

#[tokio::test]
async fn a_page_options_write_lands_in_the_store_the_hooks_read() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    install(&state);
    let base = session(&state).await;

    let (status, body) = get(&state, &format!("{base}/options")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["options"], json!({}));

    let (status, body) = put(&state, &format!("{base}/options"), json!({"tone": "brief"})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["options"]["tone"], "brief");
    // The same store the middleware reads: not a copy kept in the console.
    let stored = state.store.package_options("pkg_page").unwrap().unwrap();
    assert_eq!(stored["tone"], "brief");

    // `null` clears the override, as the reference's options editor does.
    let (status, body) = put(&state, &format!("{base}/options"), Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(state.store.package_options("pkg_page").unwrap().is_none());

    // A non-object is refused rather than coerced.
    let (status, body) = put(&state, &format!("{base}/options"), json!([1, 2])).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "PAGE_OPTIONS_NOT_OBJECT");
}

/// The bridge is served verbatim from a Rust string; a syntax error in it breaks
/// every page silently (the frame just stays blank). `node --check` is the same
/// parser the browser's engine family uses, and the host binary needs Node anyway.
#[test]
fn the_page_bridge_parses() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bridge.js");
    std::fs::write(&path, gateway_control::BRIDGE_JS).unwrap();
    let Ok(status) = std::process::Command::new("node")
        .arg("--check")
        .arg(&path)
        .status()
    else {
        eprintln!("node unavailable; skipping");
        return;
    };
    assert!(status.success(), "bridge.js does not parse");
}
