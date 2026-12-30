//! M2 package intake: identity, integrity, staging and version selection.
//!
//! The fixtures are local npm-shaped metadata and tar.gz bytes. They prove the
//! gateway refuses mismatches before a row exists, never runs lifecycle scripts,
//! and never picks a replacement version on its own.
use axum::{
    body::{to_bytes, Body},
    extract::{Path, State},
    http::{header, Request, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::{packages::InstalledPackage, Store};
use serde_json::{json, Value};
use sha2::{Digest, Sha512};
use std::{collections::BTreeMap, io::Write, sync::Arc};
use tower::ServiceExt;

/// `GATEWAY_NPM_REGISTRY` is process-global; tests that set it run one at a time.
/// An async mutex is used because each test holds it across HTTP awaits.
static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn env_lock() -> tokio::sync::MutexGuard<'static, ()> {
    ENV_LOCK.lock().await
}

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
        providers: Arc::new(
            gateway_plugin_registry::providers::load_provider_dir(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/providers"),
            )
            .unwrap(),
        ),
        allowances: Arc::default(),
        routing_cursors: Arc::default(),
        progress: Arc::default(),
        otlp: None,
    }
}

async fn request(
    state: &GatewayContext,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "localhost")
        .header("content-type", "application/json");
    let request = match body {
        Some(body) => builder.body(Body::from(body.to_string())).unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 256 * 1024).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[derive(Clone)]
struct VersionFixture {
    version: String,
    tarball: Vec<u8>,
    claimed_integrity: Option<String>,
    metadata_name: Option<String>,
    tarball_url: Option<String>,
    redirect_tarball: bool,
    metadata_status: StatusCode,
    tarball_status: StatusCode,
}

impl VersionFixture {
    fn new(version: &str, tarball: Vec<u8>) -> Self {
        Self {
            version: version.to_owned(),
            tarball,
            claimed_integrity: None,
            metadata_name: None,
            tarball_url: None,
            redirect_tarball: false,
            metadata_status: StatusCode::OK,
            tarball_status: StatusCode::OK,
        }
    }
}

struct FixtureState {
    package: String,
    port: u16,
    versions: Vec<VersionFixture>,
    dist_index: Option<Value>,
    dist_tarballs: Vec<(String, Vec<u8>)>,
}

async fn metadata_handler(
    State(state): State<Arc<FixtureState>>,
    Path((_package, version)): Path<(String, String)>,
) -> Response {
    let Some(fixture) = state.versions.iter().find(|entry| entry.version == version) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if fixture.metadata_status != StatusCode::OK {
        return fixture.metadata_status.into_response();
    }
    let tarball = if fixture.redirect_tarball {
        format!("http://127.0.0.1:{}/redirect", state.port)
    } else {
        fixture
            .tarball_url
            .clone()
            .unwrap_or_else(|| format!("http://127.0.0.1:{}/tarball/{}", state.port, version))
    };
    let integrity = fixture
        .claimed_integrity
        .clone()
        .unwrap_or_else(|| integrity(&fixture.tarball));
    Json(json!({
        "name": fixture.metadata_name.clone().unwrap_or_else(|| state.package.clone()),
        "version": version,
        "dist": { "integrity": integrity, "tarball": tarball },
    }))
    .into_response()
}

async fn tarball_handler(
    State(state): State<Arc<FixtureState>>,
    Path(version): Path<String>,
) -> Response {
    let Some(fixture) = state.versions.iter().find(|entry| entry.version == version) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if fixture.tarball_status != StatusCode::OK {
        return fixture.tarball_status.into_response();
    }
    (
        [(header::CONTENT_TYPE, "application/octet-stream")],
        fixture.tarball.clone(),
    )
        .into_response()
}

async fn dist_index_handler(State(state): State<Arc<FixtureState>>) -> Response {
    match &state.dist_index {
        Some(index) => Json(index.clone()).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn dist_tarball_handler(
    State(state): State<Arc<FixtureState>>,
    Path(file): Path<String>,
) -> Response {
    let Some((_, bytes)) = state
        .dist_tarballs
        .iter()
        .find(|(name, _)| name.rsplit('/').next() == Some(file.as_str()))
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    (
        [(header::CONTENT_TYPE, "application/octet-stream")],
        bytes.clone(),
    )
        .into_response()
}

/// A 302 to the real tarball path, the way a CDN front end answers.
async fn redirect_handler() -> Response {
    (StatusCode::FOUND, [(header::LOCATION, "/tarball/1.2.0")]).into_response()
}

/// Serve npm-shaped metadata and tarballs. Returns the fixture base URL.
async fn serve(package: &str, versions: Vec<VersionFixture>) -> Arc<FixtureState> {
    serve_parts(package, versions, None, Vec::new()).await
}

async fn serve_dist(
    package: &str,
    versions: Vec<VersionFixture>,
    index: Value,
    tarballs: Vec<(String, Vec<u8>)>,
) -> Arc<FixtureState> {
    serve_parts(package, versions, Some(index), tarballs).await
}

async fn serve_parts(
    package: &str,
    versions: Vec<VersionFixture>,
    dist_index: Option<Value>,
    dist_tarballs: Vec<(String, Vec<u8>)>,
) -> Arc<FixtureState> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let state = Arc::new(FixtureState {
        package: package.to_owned(),
        port,
        versions,
        dist_index,
        dist_tarballs,
    });
    let app = Router::new()
        .route("/meta/:package/:version", get(metadata_handler))
        .route("/tarball/:version", get(tarball_handler))
        .route("/dist/index.json", get(dist_index_handler))
        .route("/dist/tgz/:file", get(dist_tarball_handler))
        .route("/redirect", get(redirect_handler))
        .with_state(state.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    state
}

/// A stand-in for api.github.com and codeload.github.com.
///
/// The commit endpoint answers with a fixed sha; the tarball endpoint serves a
/// repository-shaped archive (one top-level `<owner>-<repo>-<sha>/` directory,
/// not `package/`), which is what codeload really produces.
async fn serve_github(repo: &str, sha: &str, tarball: Vec<u8>) -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let state = Arc::new(GithubFixture {
        repo: repo.to_owned(),
        sha: sha.to_owned(),
        tarball,
    });
    let app = Router::new()
        .route(
            "/api/repos/:owner/:repo/commits/:reference",
            get(commit_handler),
        )
        .route("/codeload/:owner/:repo/tar.gz/:sha", get(codeload_handler))
        .with_state(state);
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    std::env::set_var("GATEWAY_GITHUB_API", format!("http://127.0.0.1:{port}/api"));
    std::env::set_var(
        "GATEWAY_GITHUB_CODELOAD",
        format!("http://127.0.0.1:{port}/codeload"),
    );
    port
}

struct GithubFixture {
    repo: String,
    sha: String,
    tarball: Vec<u8>,
}

async fn commit_handler(
    State(fixture): State<Arc<GithubFixture>>,
    Path((owner, repo, _reference)): Path<(String, String, String)>,
) -> axum::response::Response {
    if format!("{owner}/{repo}") != fixture.repo {
        return StatusCode::NOT_FOUND.into_response();
    }
    Json(json!({ "sha": fixture.sha, "commit": { "message": "fixture" } })).into_response()
}

async fn codeload_handler(
    State(fixture): State<Arc<GithubFixture>>,
    Path((_owner, _repo, sha)): Path<(String, String, String)>,
) -> axum::response::Response {
    if sha != fixture.sha {
        return StatusCode::NOT_FOUND.into_response();
    }
    (
        [(axum::http::header::CONTENT_TYPE, "application/gzip")],
        fixture.tarball.clone(),
    )
        .into_response()
}

/// A repository-shaped archive: one `<owner>-<repo>-<sha>/` root, not `package/`.
fn repository_tarball(package: &str, version: &str, source: &str) -> Vec<u8> {
    let mut manifest = json!({ "name": package, "version": version });
    manifest["main"] = json!("./src/index.js");
    let mut files = BTreeMap::new();
    files.insert(
        "repo-main-abc123/package.json",
        manifest.to_string().into_bytes(),
    );
    files.insert("repo-main-abc123/src/index.js", source.as_bytes().to_vec());
    pack(files)
}

/// A repository install takes its bytes from GitHub, not npm: 511 of the 686
/// tagged packages are published nowhere else. The commit sha becomes the
/// version, so the install is a fixed artefact rather than a moving branch.
#[tokio::test]
async fn a_repository_spec_installs_from_github_and_pins_the_commit() {
    let _lock = env_lock().await;
    let package = "demo-repo-plugin";
    let sha = "abc123def4567890abc123def4567890abc12345";
    let source = r#"
export const RepoPlugin = async () => ({
  provider: { id: "repo-demo", name: "Repo Demo" },
  config: async () => {},
});
"#;
    let tarball = repository_tarball(package, "0.0.0-repo", source);
    serve_github("owner/demo-repo", sha, tarball).await;
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (status, body) = install_spec(&state, package, "", "github:owner/demo-repo").await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(
        body["version"],
        json!(&sha[..12]),
        "the version is the commit, not a branch: {body}"
    );
    assert_eq!(body["manifest"]["spec"], json!("github:owner/demo-repo"));
    assert_eq!(body["manifest"]["commit"], json!(sha));
    assert_eq!(body["manifest"]["kind"], "provider", "{body}");
    assert_eq!(body["manifest"]["provider_ids"], json!(["repo-demo"]));
    // The archive's own top-level directory is not `package/`; the install still
    // reports npm-shaped paths so every later check works unchanged.
    let files = body["files"].as_array().unwrap();
    assert!(
        files.iter().any(|file| file == "package/src/index.js"),
        "repository entries are normalised to package/: {body}"
    );
    assert_eq!(rows(&state).len(), 1);
}

/// A caller that names a version must be naming the commit that is there. This
/// is what stops a stale console from installing a branch head it did not mean.
#[tokio::test]
async fn a_repository_spec_refuses_a_version_that_is_not_the_commit() {
    let _lock = env_lock().await;
    let package = "demo-repo-stale";
    let sha = "fff123def4567890abc123def4567890abc12345";
    let tarball = repository_tarball(package, "0.0.0", "export const X = async () => ({});\n");
    serve_github("owner/stale-repo", sha, tarball).await;
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (status, body) =
        install_spec(&state, package, "000000000000", "github:owner/stale-repo").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "PACKAGE_VERSION_MISMATCH");
    assert!(rows(&state).is_empty());
}

async fn install_spec(
    state: &GatewayContext,
    package: &str,
    version: &str,
    spec: &str,
) -> (StatusCode, Value) {
    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/market/packages/install")
                .header("host", "localhost")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "package": package,
                        "version": version,
                        "spec": spec,
                        "allow_unlisted": true,
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn set_registries(port: u16) {
    std::env::set_var(
        "GATEWAY_NPM_REGISTRY",
        format!("http://127.0.0.1:{port}/meta"),
    );
    std::env::set_var(
        "GATEWAY_PLUGIN_DIST_URL",
        format!("http://127.0.0.1:{port}/dist/"),
    );
}

fn integrity(bytes: &[u8]) -> String {
    format!("sha512-{}", STANDARD.encode(Sha512::digest(bytes)))
}

fn tarball(package: &str, version: &str, os: Option<&[&str]>, scripts: bool) -> Vec<u8> {
    let mut manifest = json!({
        "name": package,
        "version": version,
        "description": "local fixture",
        "license": "MIT",
    });
    if let Some(os) = os {
        manifest["os"] = json!(os);
    }
    if scripts {
        manifest["scripts"] = json!({"postinstall": "node install.js"});
    }
    let mut files = BTreeMap::new();
    files.insert("package/package.json", manifest.to_string().into_bytes());
    files.insert(
        "package/index.mjs",
        b"import { readFile } from \"node:fs/promises\"\nimport { execFile } from \"node:child_process\"\nexport const fixture = true\n".to_vec(),
    );
    if scripts {
        files.insert(
            "package/install.js",
            b"require('fs').writeFileSync('marker.txt','ran')\n".to_vec(),
        );
    }
    pack(files)
}

fn pack(files: BTreeMap<&str, Vec<u8>>) -> Vec<u8> {
    let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut builder = tar::Builder::new(encoder);
    for (path, data) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_mtime(0);
        header.set_entry_type(tar::EntryType::Regular);
        builder
            .append_data(&mut header, path, data.as_slice())
            .unwrap();
    }
    let encoder = builder.into_inner().unwrap();
    let mut encoder = encoder;
    encoder.flush().unwrap();
    encoder.finish().unwrap()
}

/// A tar with `package/../escape.txt`, built by hand because the safe builder
/// refuses to write a traversing path.
fn traversal_tarball() -> Vec<u8> {
    let manifest = json!({"name": "demo-provider", "version": "1.0.0"}).to_string();
    let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut builder = tar::Builder::new(encoder);
    let mut header = tar::Header::new_gnu();
    header.set_size(manifest.len() as u64);
    header.set_mode(0o644);
    header.set_entry_type(tar::EntryType::Regular);
    let name = b"package/package.json";
    header.as_old_mut().name[..name.len()].copy_from_slice(name);
    header.set_cksum();
    builder.append(&header, manifest.as_bytes()).unwrap();
    let mut header = tar::Header::new_gnu();
    header.set_size(4);
    header.set_mode(0o644);
    header.set_entry_type(tar::EntryType::Regular);
    let name = b"package/../escape.txt";
    header.as_old_mut().name[..name.len()].copy_from_slice(name);
    header.set_cksum();
    builder.append(&header, &b"evil"[..]).unwrap();
    let mut encoder = builder.into_inner().unwrap();
    encoder.flush().unwrap();
    encoder.finish().unwrap()
}

fn save_registry(state: &GatewayContext, package: &str, providers: &[&str]) {
    let payload = json!({
        "version": 1,
        "plugins": [{
            "package": package,
            "name": "Demo",
            "providers": providers,
            "summary": {"en": "Fixture", "zh": "夹具"}
        }]
    })
    .to_string();
    state
        .store
        .save_market_cache(
            &payload,
            "http://127.0.0.1/registry.json",
            gateway_domain::now_ms(),
        )
        .unwrap();
}

async fn install(state: &GatewayContext, package: &str, version: &str) -> (StatusCode, Value) {
    request(
        state,
        "POST",
        "/api/v1/market/packages/install",
        Some(json!({"package": package, "version": version})),
    )
    .await
}

async fn install_unlisted(
    state: &GatewayContext,
    package: &str,
    version: &str,
    allow: bool,
) -> (StatusCode, Value) {
    request(
        state,
        "POST",
        "/api/v1/market/packages/install",
        Some(json!({"package": package, "version": version, "allow_unlisted": allow})),
    )
    .await
}

/// A package the registry does not list. `kind` is what its package.json claims
/// in the `magpie` object; `None` leaves it to runtime hook inspection.
fn unlisted_tarball(package: &str, version: &str, kind: Option<&str>) -> Vec<u8> {
    let mut manifest = json!({
        "name": package,
        "version": version,
        "description": "unlisted fixture",
        "license": "MIT",
    });
    if let Some(kind) = kind {
        manifest["magpie"] = json!({
            "kind": kind,
            "providers": ["demo-unlisted"],
        });
    }
    let mut files = BTreeMap::new();
    files.insert("package/package.json", manifest.to_string().into_bytes());
    files.insert(
        "package/index.mjs",
        b"export const fixture = true
"
        .to_vec(),
    );
    pack(files)
}

fn rows(state: &GatewayContext) -> Vec<InstalledPackage> {
    state.store.installed_packages().unwrap()
}

#[tokio::test]
async fn a_listed_provider_is_verified_stored_and_never_executed() {
    let _lock = env_lock().await;
    let fixture = serve(
        "demo-provider",
        vec![VersionFixture::new(
            "1.0.0",
            tarball("demo-provider", "1.0.0", None, true),
        )],
    )
    .await;
    set_registries(fixture.port);
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    save_registry(&state, "demo-provider", &["demo"]);

    let (status, body) = install(&state, "demo-provider", "1.0.0").await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["status"], "installed");
    // `runnable` follows the host binary, not a policy constant: the hooks for
    // this package do run when the host is present. The old hardcoded `false`
    // told the console a working capability was missing.
    assert_eq!(body["runnable"], json!(gateway_control::host_available()));
    if body["runnable"] == true {
        assert_eq!(body["blocked_reason"], Value::Null);
    }
    assert_eq!(body["manifest"]["provider_ids"], json!(["demo"]));
    assert_eq!(body["manifest"]["has_install_scripts"], true);
    assert_eq!(
        body["manifest"]["requires"],
        json!(["node:child_process", "node:fs/promises"])
    );
    assert_eq!(
        body["integrity"],
        Value::String(integrity(&tarball("demo-provider", "1.0.0", None, true)))
    );
    assert!(body["sha256"].as_str().unwrap().len() == 64);
    assert_eq!(body["files"].as_array().unwrap().len(), 3);

    let stored = rows(&state);
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].version, "1.0.0");
    let bytes = state
        .store
        .installed_package_tarball(&stored[0].id)
        .unwrap()
        .unwrap();
    assert_eq!(bytes, tarball("demo-provider", "1.0.0", None, true));

    // Nothing was extracted or executed: the fixture's postinstall script would
    // create marker.txt in the working directory, and no such file exists.
    assert!(!dir.path().join("marker.txt").exists());
    assert!(!dir.path().join("install.js").exists());
    assert!(!dir.path().join("index.mjs").exists());

    // The record survives a restart.
    let reopened = Store::open(&dir.path().join("db.sqlite")).unwrap();
    assert_eq!(reopened.installed_packages().unwrap().len(), 1);
}

#[tokio::test]
async fn integrity_and_identity_mismatches_leave_no_half_install() {
    let _lock = env_lock().await;
    let tarball = tarball("demo-provider", "1.0.0", None, false);
    let mut bad_integrity = VersionFixture::new("1.0.0", tarball.clone());
    bad_integrity.claimed_integrity = Some(integrity(b"different bytes"));
    let fixture = serve("demo-provider", vec![bad_integrity]).await;
    set_registries(fixture.port);
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    save_registry(&state, "demo-provider", &["demo"]);

    let (status, body) = install(&state, "demo-provider", "1.0.0").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "PACKAGE_INTEGRITY_MISMATCH");
    assert!(rows(&state).is_empty());

    // A tarball whose package.json names a different package is refused too.
    let mut wrong_identity =
        VersionFixture::new("1.1.0", tarball_named("1.1.0", "another-package"));
    wrong_identity.metadata_name = Some("demo-provider".into());
    let fixture = serve("demo-provider", vec![wrong_identity]).await;
    set_registries(fixture.port);
    let (status, body) = install(&state, "demo-provider", "1.1.0").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "PACKAGE_IDENTITY_MISMATCH");
    assert!(rows(&state).is_empty());
}

fn tarball_named(version: &str, manifest_name: &str) -> Vec<u8> {
    let manifest = json!({"name": manifest_name, "version": version}).to_string();
    let mut files = BTreeMap::new();
    files.insert("package/package.json", manifest.into_bytes());
    pack(files)
}

#[tokio::test]
async fn only_registry_listed_providers_are_installable() {
    let _lock = env_lock().await;
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());

    // No cached catalogue yet.
    let (status, body) = install(&state, "demo-provider", "1.0.0").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "MARKET_NOT_LOADED");

    // Listed, but not a provider plugin.
    save_registry(&state, "demo-agent", &[]);
    let (status, body) = install(&state, "demo-agent", "1.0.0").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "PLUGIN_TYPE_UNSUPPORTED");

    // Not listed at all: the registry is the identity source.
    save_registry(&state, "demo-provider", &["demo"]);
    let (status, body) = install(&state, "unknown-provider", "1.0.0").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"]["code"], "PACKAGE_NOT_IN_MARKET");
    assert!(rows(&state).is_empty());
}

#[tokio::test]
async fn unsafe_archives_and_platform_mismatches_are_refused_and_a_cdn_redirect_is_followed() {
    let _lock = env_lock().await;
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    save_registry(&state, "demo-provider", &["demo"]);

    let fixture = serve(
        "demo-provider",
        vec![VersionFixture::new("1.0.0", traversal_tarball())],
    )
    .await;
    set_registries(fixture.port);
    let (status, body) = install(&state, "demo-provider", "1.0.0").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "PACKAGE_ARCHIVE_UNSAFE");
    assert!(rows(&state).is_empty());

    let other_os: Vec<&str> = if cfg!(target_os = "windows") {
        vec!["linux"]
    } else {
        vec!["win32"]
    };
    let fixture = serve(
        "demo-provider",
        vec![VersionFixture::new(
            "1.1.0",
            tarball("demo-provider", "1.1.0", Some(&other_os), false),
        )],
    )
    .await;
    set_registries(fixture.port);
    let (status, body) = install(&state, "demo-provider", "1.1.0").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "PACKAGE_PLATFORM_UNSUPPORTED");
    assert!(rows(&state).is_empty());

    // A redirect to another path on the same registry is followed: npm's China
    // mirror answers every tarball with a 302, and refusing redirects made the
    // mirror switch fail every install.
    let mut redirected =
        VersionFixture::new("1.2.0", tarball("demo-provider", "1.2.0", None, false));
    redirected.redirect_tarball = true;
    let fixture = serve("demo-provider", vec![redirected]).await;
    set_registries(fixture.port);
    let (status, body) = install(&state, "demo-provider", "1.2.0").await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(rows(&state).len(), 1, "{body}");
}

#[tokio::test]
async fn failed_dependency_install_leaves_current_version_active() {
    let _lock = env_lock().await;
    let dir = tempfile::tempdir().unwrap();
    let mut state = context(dir.path());
    state.data_dir = Some(dir.path().to_path_buf());
    let old_bytes = tarball("demo-provider", "1.0.0", None, false);
    let new_bytes = pack(BTreeMap::from([
        (
            "package/package.json",
            json!({
                "name": "demo-provider", "version": "2.0.0",
                "dependencies": { "fixture-dependency": "1.0.0" }
            })
            .to_string()
            .into_bytes(),
        ),
        (
            "package/index.mjs",
            b"export const fixture = true;".to_vec(),
        ),
    ]));
    for (id, version, active, bytes) in [
        ("pkg_dep_old", "1.0.0", true, &old_bytes),
        ("pkg_dep_new", "2.0.0", false, &new_bytes),
    ] {
        state
            .store
            .insert_installed_package(
                &InstalledPackage {
                    id: id.into(),
                    package: "demo-provider".into(),
                    version: version.into(),
                    integrity: String::new(),
                    sha256: format!("{:x}", sha2::Sha256::digest(bytes)),
                    size_bytes: bytes.len() as u64,
                    installed_at: 1,
                    active,
                    disabled_at: None,
                    manifest: "{}".into(),
                    files: "[]".into(),
                },
                bytes,
            )
            .unwrap();
    }
    // No npm child or external registry access is needed to prove the gate.
    let previous = std::env::var_os("GATEWAY_NPM");
    std::env::set_var("GATEWAY_NPM", dir.path().join("not-an-installed-npm"));
    let (status, body) = request(
        &state,
        "POST",
        "/api/v1/market/packages/pkg_dep_new/enable",
        Some(json!({})),
    )
    .await;
    match previous {
        Some(value) => std::env::set_var("GATEWAY_NPM", value),
        None => std::env::remove_var("GATEWAY_NPM"),
    }
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "PACKAGE_DEPENDENCIES_NOT_READY");
    assert!(!body.to_string().contains("not-an-installed-npm"));
    assert!(
        state
            .store
            .installed_package("pkg_dep_old")
            .unwrap()
            .unwrap()
            .active
    );
    assert!(
        !state
            .store
            .installed_package("pkg_dep_new")
            .unwrap()
            .unwrap()
            .active
    );
}

#[tokio::test]
async fn enable_disable_and_rollback_never_switch_silently() {
    let _lock = env_lock().await;
    let fixture = serve(
        "demo-provider",
        vec![
            VersionFixture::new("1.0.0", tarball("demo-provider", "1.0.0", None, false)),
            VersionFixture::new("2.0.0", tarball("demo-provider", "2.0.0", None, false)),
        ],
    )
    .await;
    set_registries(fixture.port);
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    save_registry(&state, "demo-provider", &["demo"]);

    let (status, old) = install(&state, "demo-provider", "1.0.0").await;
    assert_eq!(status, StatusCode::CREATED, "{old}");
    let (status, new) = install(&state, "demo-provider", "2.0.0").await;
    assert_eq!(status, StatusCode::CREATED, "{new}");
    let old_id = old["id"].as_str().unwrap().to_owned();
    let new_id = new["id"].as_str().unwrap().to_owned();

    // The old version must be the active one before the connection can follow it.
    let (status, body) = request(
        &state,
        "POST",
        &format!("/api/v1/market/packages/{old_id}/enable"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // A connection following the active version must follow the update, or the
    // console says "updated" while requests keep running the old package.
    let connection = gateway_domain::ProviderConnection {
        id: "pc_update".into(),
        provider_id: "demo".into(),
        display_name: "Demo".into(),
        site: None,
        implementation_kind: "package".into(),
        implementation_id: None,
        package_name: Some("demo-provider".into()),
        package_version: old["version"].as_str().map(str::to_owned),
        package_sha256: old["sha256"].as_str().map(str::to_owned),
        execution_fingerprint: old["execution_fingerprint"].as_str().map(str::to_owned),
        base_url: None,
        allow_private: false,
        auth_kind: "none".into(),
        credential_ref: None,
        capabilities: vec!["chat".into()],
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

    let (status, body) = request(
        &state,
        "POST",
        &format!("/api/v1/market/packages/{new_id}/enable"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "enabled");
    assert_eq!(body["active"], true);
    assert_eq!(body["runnable"], json!(gateway_control::host_available()));
    assert_eq!(body["migrated_connections"], 1);
    let moved = state
        .store
        .provider_connection("pc_update")
        .unwrap()
        .unwrap();
    assert_eq!(moved.package_version.as_deref(), Some("2.0.0"));
    assert_eq!(
        moved.package_sha256,
        new["sha256"].as_str().map(str::to_owned)
    );
    assert_eq!(
        moved.execution_fingerprint,
        new["execution_fingerprint"].as_str().map(str::to_owned)
    );

    let (status, body) = request(
        &state,
        "POST",
        &format!("/api/v1/market/packages/{new_id}/disable"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "disabled");
    assert_eq!(body["active"], false);
    // Disabling one version does not promote another.
    assert!(rows(&state).iter().all(|row| !row.active));

    let (status, body) = request(
        &state,
        "POST",
        &format!("/api/v1/market/packages/{new_id}/enable"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = request(
        &state,
        "POST",
        &format!("/api/v1/market/packages/{new_id}/rollback"),
        Some(json!({"version": "1.0.0"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["version"], "1.0.0");
    assert_eq!(body["active"], true);
    assert_eq!(body["migrated_connections"], 1);
    assert_eq!(
        state
            .store
            .provider_connection("pc_update")
            .unwrap()
            .unwrap()
            .package_version
            .as_deref(),
        Some("1.0.0")
    );
    let after_rollback = rows(&state);
    let active: Vec<&InstalledPackage> = after_rollback.iter().filter(|row| row.active).collect();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].id, old_id);

    // Omitting the target picks the newest other installed version, not a
    // different package.
    let (status, body) = request(
        &state,
        "POST",
        &format!("/api/v1/market/packages/{old_id}/rollback"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["version"], "2.0.0");

    let (status, body) = request(
        &state,
        "POST",
        &format!("/api/v1/market/packages/{new_id}/rollback"),
        Some(json!({"version": "9.9.9"})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"]["code"], "PACKAGE_ROLLBACK_TARGET_NOT_FOUND");

    // Active version and rows survive a restart.
    let reopened = Store::open(&dir.path().join("db.sqlite")).unwrap();
    let persisted = reopened.installed_packages().unwrap();
    assert_eq!(persisted.len(), 2);
    assert_eq!(
        persisted
            .iter()
            .filter(|row| row.active)
            .map(|row| row.version.as_str())
            .collect::<Vec<_>>(),
        vec!["2.0.0"]
    );
}

#[tokio::test]
async fn duplicate_versions_and_missing_versions_are_reported() {
    let _lock = env_lock().await;
    let fixture = serve(
        "demo-provider",
        vec![VersionFixture::new(
            "1.0.0",
            tarball("demo-provider", "1.0.0", None, false),
        )],
    )
    .await;
    set_registries(fixture.port);
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    save_registry(&state, "demo-provider", &["demo"]);

    let (status, body) = install(&state, "demo-provider", "1.0.0").await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (status, body) = install(&state, "demo-provider", "1.0.0").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "PACKAGE_ALREADY_INSTALLED");
    assert_eq!(rows(&state).len(), 1);

    let (status, body) = install(&state, "demo-provider", "2.0.0").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"]["code"], "PACKAGE_VERSION_NOT_FOUND");

    for (package, version, code) in [
        ("../escape", "1.0.0", "PACKAGE_NAME_INVALID"),
        ("demo-provider", "^1.0.0", "PACKAGE_VERSION_INVALID"),
        ("demo-provider", "latest", "PACKAGE_VERSION_INVALID"),
    ] {
        let (status, body) = install(&state, package, version).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], code);
    }
    assert_eq!(rows(&state).len(), 1);
}

#[tokio::test]
async fn scoped_package_names_use_the_npm_encoded_path() {
    let _lock = env_lock().await;
    let package = "@magpie-community/demo-auth";
    let fixture = serve(
        package,
        vec![VersionFixture::new(
            "1.0.0",
            tarball(package, "1.0.0", None, false),
        )],
    )
    .await;
    set_registries(fixture.port);
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    save_registry(&state, package, &["demo-auth"]);

    let (status, body) = install(&state, package, "1.0.0").await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["package"], package);
    assert_eq!(body["manifest"]["provider_ids"], json!(["demo-auth"]));
    assert_eq!(rows(&state).len(), 1);
}

#[tokio::test]
async fn dist_only_packages_install_after_npm_404() {
    let _lock = env_lock().await;
    let bytes = tarball("dist-demo", "1.0.0", None, false);
    let mut npm_404 = VersionFixture::new("1.0.0", bytes.clone());
    npm_404.metadata_status = StatusCode::NOT_FOUND;
    let index = json!({
        "version": 1,
        "packages": {
            "dist-demo": {
                "versions": {
                    "1.0.0": {
                        "file": "tgz/dist-demo-1.0.0.tgz",
                        "integrity": integrity(&bytes),
                        "manifest": {"name": "dist-demo", "version": "1.0.0"}
                    }
                }
            }
        }
    });
    let fixture = serve_dist(
        "dist-demo",
        vec![npm_404],
        index,
        vec![("tgz/dist-demo-1.0.0.tgz".into(), bytes.clone())],
    )
    .await;
    set_registries(fixture.port);
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    save_registry(&state, "dist-demo", &["dist-demo"]);

    let (status, body) = install(&state, "dist-demo", "1.0.0").await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["package"], "dist-demo");
    assert_eq!(body["version"], "1.0.0");
    assert_eq!(body["manifest"]["provider_ids"], json!(["dist-demo"]));
    assert_eq!(body["integrity"], integrity(&bytes));
    assert_eq!(rows(&state).len(), 1);
    assert_eq!(
        state
            .store
            .installed_package_tarball(&rows(&state)[0].id)
            .unwrap()
            .unwrap(),
        bytes
    );
}

#[tokio::test]
async fn dist_integrity_mismatch_and_missing_versions_leave_no_row() {
    let _lock = env_lock().await;
    let bytes = tarball("dist-demo", "1.0.0", None, false);
    let mut npm_404 = VersionFixture::new("1.0.0", bytes.clone());
    npm_404.metadata_status = StatusCode::NOT_FOUND;
    let index = json!({
        "version": 1,
        "packages": {
            "dist-demo": {
                "versions": {
                    "1.0.0": {
                        "file": "tgz/dist-demo-1.0.0.tgz",
                        "integrity": integrity(b"not the tarball"),
                        "manifest": {"name": "dist-demo", "version": "1.0.0"}
                    }
                }
            }
        }
    });
    let fixture = serve_dist(
        "dist-demo",
        vec![npm_404],
        index,
        vec![("tgz/dist-demo-1.0.0.tgz".into(), bytes)],
    )
    .await;
    set_registries(fixture.port);
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    save_registry(&state, "dist-demo", &["dist-demo"]);

    let (status, body) = install(&state, "dist-demo", "1.0.0").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "PACKAGE_INTEGRITY_MISMATCH");
    assert!(rows(&state).is_empty());

    // npm 404 + the dist index has no such version: the original 404 wins.
    let (status, body) = install(&state, "dist-demo", "1.1.0").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"]["code"], "PACKAGE_VERSION_NOT_FOUND");
    assert!(rows(&state).is_empty());
}

#[tokio::test]
async fn a_non_404_npm_failure_is_not_hidden_by_dist() {
    let _lock = env_lock().await;
    let bytes = tarball("dist-demo", "1.0.0", None, false);
    let mut npm_500 = VersionFixture::new("1.0.0", bytes.clone());
    npm_500.metadata_status = StatusCode::INTERNAL_SERVER_ERROR;
    let index = json!({
        "version": 1,
        "packages": {
            "dist-demo": {
                "versions": {
                    "1.0.0": {
                        "file": "tgz/dist-demo-1.0.0.tgz",
                        "integrity": integrity(&bytes)
                    }
                }
            }
        }
    });
    let fixture = serve_dist(
        "dist-demo",
        vec![npm_500],
        index,
        vec![("tgz/dist-demo-1.0.0.tgz".into(), bytes)],
    )
    .await;
    set_registries(fixture.port);
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    save_registry(&state, "dist-demo", &["dist-demo"]);

    let (status, body) = install(&state, "dist-demo", "1.0.0").await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
    assert_eq!(body["error"]["code"], "PACKAGE_REGISTRY_FAILED");
    assert!(rows(&state).is_empty());
}

#[tokio::test]
async fn an_unreachable_dist_host_retries_the_configured_mirror() {
    let _lock = env_lock().await;
    let bytes = tarball("dist-demo", "1.0.0", None, false);
    let mut npm_404 = VersionFixture::new("1.0.0", bytes.clone());
    npm_404.metadata_status = StatusCode::NOT_FOUND;
    let index = json!({
        "version": 1,
        "packages": {
            "dist-demo": {
                "versions": {
                    "1.0.0": {
                        "file": "tgz/dist-demo-1.0.0.tgz",
                        "integrity": integrity(&bytes),
                        "manifest": {"name": "dist-demo", "version": "1.0.0"}
                    }
                }
            }
        }
    });
    // The mirror serves the index and the tarball; the primary dist points at a
    // closed port so every primary transport fails and the mirror must be used.
    let mirror = serve_dist(
        "dist-demo",
        vec![npm_404],
        index,
        vec![("tgz/dist-demo-1.0.0.tgz".into(), bytes.clone())],
    )
    .await;
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_port = closed.local_addr().unwrap().port();
    drop(closed);
    std::env::set_var(
        "GATEWAY_NPM_REGISTRY",
        format!("http://127.0.0.1:{}/meta", mirror.port),
    );
    std::env::set_var(
        "GATEWAY_PLUGIN_DIST_URL",
        format!("http://127.0.0.1:{dead_port}/dist/"),
    );
    std::env::set_var(
        "GATEWAY_PLUGIN_DIST_MIRROR",
        format!("http://127.0.0.1:{}/dist/", mirror.port),
    );
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    save_registry(&state, "dist-demo", &["dist-demo"]);

    let (status, body) = install(&state, "dist-demo", "1.0.0").await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["integrity"], integrity(&bytes));
    assert_eq!(rows(&state).len(), 1);
    std::env::remove_var("GATEWAY_PLUGIN_DIST_MIRROR");
}

#[tokio::test]
async fn detail_returns_readme_and_remove_deletes_unless_pinned() {
    let _lock = env_lock().await;
    let mut files = BTreeMap::new();
    files.insert(
        "package/package.json",
        json!({"name": "demo-provider", "version": "1.0.0"})
            .to_string()
            .into_bytes(),
    );
    files.insert("package/index.mjs", b"import { spawn } from \"node:child_process\"\nexport const p = { auth: { methods: [ { type: \"oauth\", label: \"Demo browser sign-in\", authorize: () => ({}) }, { type: \"api\", label: \"Demo API key\" } ] } }\n".to_vec());
    files.insert(
        "package/README.md",
        b"# Demo\n\nSign in with the platform account.\n".to_vec(),
    );
    let bytes = pack(files);
    let fixture = serve(
        "demo-provider",
        vec![VersionFixture::new("1.0.0", bytes.clone())],
    )
    .await;
    set_registries(fixture.port);
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    save_registry(&state, "demo-provider", &["demo"]);
    let (status, body) = install(&state, "demo-provider", "1.0.0").await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = body["id"].as_str().unwrap().to_owned();

    // Detail carries the README as plain text, read from the stored tarball.
    let (status, detail) = request(
        &state,
        "GET",
        &format!("/api/v1/market/packages/{id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert!(detail["readme"]
        .as_str()
        .unwrap()
        .contains("Sign in with the platform account."));
    // Declared sign-in methods are surfaced statically, and Node dependency flagged.
    assert_eq!(detail["needs_node"], true);
    let methods = detail["auth_methods"].as_array().unwrap();
    assert_eq!(methods.len(), 2);
    assert_eq!(methods[0]["label"], "Demo browser sign-in");
    assert_eq!(methods[0]["type"], "oauth");
    assert_eq!(methods[1]["type"], "api");

    // A connection pinned to this exact version blocks removal.
    let connection = gateway_domain::ProviderConnection {
        id: "pc_pin".into(),
        provider_id: "demo".into(),
        display_name: "Demo".into(),
        site: None,
        implementation_kind: "package".into(),
        implementation_id: None,
        package_name: Some("demo-provider".into()),
        package_version: Some("1.0.0".into()),
        package_sha256: Some(body["sha256"].as_str().unwrap().into()),
        execution_fingerprint: Some("fp".into()),
        base_url: None,
        allow_private: false,
        auth_kind: "oauth".into(),
        credential_ref: None,
        capabilities: vec![],
        enabled: false,
        status: "disabled".into(),
        last_error: None,
        revision: 1,
        created_at: 1,
        updated_at: 1,
        checkin_enabled: true,
    };
    state
        .store
        .create_provider_connection(&connection, None)
        .unwrap();
    let (status, err) = request(
        &state,
        "DELETE",
        &format!("/api/v1/market/packages/{id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{err}");
    assert_eq!(err["error"]["code"], "PACKAGE_IN_USE");
    assert_eq!(rows(&state).len(), 1);

    // Unpinned, removal deletes the row and its tarball.
    state.store.delete_provider_connection("pc_pin").unwrap();
    let (status, _) = request(
        &state,
        "DELETE",
        &format!("/api/v1/market/packages/{id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(rows(&state).is_empty());
    let (status, _) = request(
        &state,
        "GET",
        &format!("/api/v1/market/packages/{id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// A package whose exports are plugin factories is enumerated at runtime (the
/// magpie host `init` shape): every factory's provider + auth.methods appears,
/// including a provider the registry never listed. Skipped when Node is absent.
#[tokio::test]
async fn detail_enumerates_factory_providers_at_runtime() {
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node unavailable; skipping runtime enumeration test");
        return;
    }
    let _lock = env_lock().await;
    let mut files = BTreeMap::new();
    files.insert(
        "package/package.json",
        json!({"name": "demo-factory", "version": "1.0.0"})
            .to_string()
            .into_bytes(),
    );
    // Two exported factories, each a provider with its own methods. The second
    // (team) is NOT in the registry list, mirroring opencode-qoder-auth.
    files.insert("package/index.mjs", br#"
export const AAuthPlugin = async ({ client }) => ({ provider: { id: "demo", name: "Demo" }, auth: { methods: [ { type: "oauth", label: "Sign in with Demo", authorize: () => ({}) } ] } });
export const TeamAuthPlugin = async ({ client }) => ({ provider: { id: "demo-team", name: "Demo Team" }, auth: { methods: [ { type: "oauth", label: "Sign in with Demo Team", authorize: () => ({}) }, { type: "oauth", label: "Sign in with Demo Team PAT", prompts: [ { type: "password", key: "pat", message: "PAT" } ], authorize: () => ({}) } ] } });
"#.to_vec());
    let bytes = pack(files);
    let fixture = serve(
        "demo-factory",
        vec![VersionFixture::new("1.0.0", bytes.clone())],
    )
    .await;
    set_registries(fixture.port);
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    save_registry(&state, "demo-factory", &["demo"]);
    let (status, body) = install(&state, "demo-factory", "1.0.0").await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = body["id"].as_str().unwrap().to_owned();
    let (status, detail) = request(
        &state,
        "GET",
        &format!("/api/v1/market/packages/{id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["methods_source"], "runtime", "{detail}");
    let providers = detail["providers_runtime"].as_array().unwrap();
    let ids: Vec<&str> = providers.iter().filter_map(|p| p["id"].as_str()).collect();
    assert!(ids.contains(&"demo"), "{ids:?}");
    assert!(
        ids.contains(&"demo-team"),
        "runtime must surface the unlisted provider: {ids:?}"
    );
    let team = providers.iter().find(|p| p["id"] == "demo-team").unwrap();
    assert_eq!(team["methods"].as_array().unwrap().len(), 2);
}

/// A failed rollback (no other version, or target is current) must leave the
/// active version exactly as it was — never a half-switched package.
#[tokio::test]
async fn rollback_failure_leaves_active_version_untouched() {
    let _lock = env_lock().await;
    let mut files = BTreeMap::new();
    files.insert(
        "package/package.json",
        json!({"name":"rb","version":"1.0.0"})
            .to_string()
            .into_bytes(),
    );
    files.insert(
        "package/index.mjs",
        b"export const p = { auth: { methods: [] } }\n".to_vec(),
    );
    let bytes = pack(files);
    let fixture = serve("rb", vec![VersionFixture::new("1.0.0", bytes.clone())]).await;
    set_registries(fixture.port);
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    save_registry(&state, "rb", &["demo"]);
    let (status, body) = install(&state, "rb", "1.0.0").await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = body["id"].as_str().unwrap().to_owned();
    // Only one version installed: rollback has no target and must 404, not switch.
    let (status, _) = request(
        &state,
        "POST",
        &format!("/api/v1/market/packages/{id}/rollback"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let after = state.store.installed_package(&id).unwrap().unwrap();
    assert_eq!(
        after.version, "1.0.0",
        "a failed rollback must not switch the version"
    );
    assert_eq!(after.id, id, "the same row remains; nothing half-switched");
}

/// Rollback precheck (O1): a version the operator explicitly disabled must not
/// be re-enabled silently by a rollback, and the current active version must
/// stay in place when the rollback is refused.
#[tokio::test]
async fn rollback_refuses_an_explicitly_disabled_target() {
    let _lock = env_lock().await;
    let fixture = serve(
        "rb2",
        vec![
            VersionFixture::new("1.0.0", tarball("rb2", "1.0.0", None, false)),
            VersionFixture::new("2.0.0", tarball("rb2", "2.0.0", None, false)),
        ],
    )
    .await;
    set_registries(fixture.port);
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    save_registry(&state, "rb2", &["demo"]);

    let (status, old) = install(&state, "rb2", "1.0.0").await;
    assert_eq!(status, StatusCode::CREATED, "{old}");
    let (status, new) = install(&state, "rb2", "2.0.0").await;
    assert_eq!(status, StatusCode::CREATED, "{new}");
    let old_id = old["id"].as_str().unwrap().to_owned();
    let new_id = new["id"].as_str().unwrap().to_owned();

    for id in [&old_id, &new_id] {
        let (status, body) = request(
            &state,
            "POST",
            &format!("/api/v1/market/packages/{id}/enable"),
            Some(json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    // The operator explicitly disables the old version.
    let (status, body) = request(
        &state,
        "POST",
        &format!("/api/v1/market/packages/{old_id}/disable"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Rollback to the disabled version is refused before any switch happens.
    let (status, body) = request(
        &state,
        "POST",
        &format!("/api/v1/market/packages/{new_id}/rollback"),
        Some(json!({"version": "1.0.0"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "PACKAGE_DISABLED");
    let active: Vec<String> = rows(&state)
        .iter()
        .filter(|row| row.active)
        .map(|row| row.version.clone())
        .collect();
    assert_eq!(active, vec!["2.0.0".to_owned()]);

    // An explicit enable clears the disable flag; the rollback then works.
    let (status, body) = request(
        &state,
        "POST",
        &format!("/api/v1/market/packages/{old_id}/enable"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = request(
        &state,
        "POST",
        &format!("/api/v1/market/packages/{new_id}/enable"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = request(
        &state,
        "POST",
        &format!("/api/v1/market/packages/{new_id}/rollback"),
        Some(json!({"version": "1.0.0"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["version"], "1.0.0");
    assert_eq!(body["active"], true);
}

/// O1 follow/pin policy: a package connection pinned to its current version is
/// left alone by an activation switch; an unpinned follower moves with it.
#[tokio::test]
async fn a_pinned_package_connection_does_not_follow_a_version_switch() {
    let _lock = env_lock().await;
    let fixture = serve(
        "pinpkg",
        vec![
            VersionFixture::new("1.0.0", tarball("pinpkg", "1.0.0", None, false)),
            VersionFixture::new("2.0.0", tarball("pinpkg", "2.0.0", None, false)),
        ],
    )
    .await;
    set_registries(fixture.port);
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    save_registry(&state, "pinpkg", &["demo"]);

    let (status, old) = install(&state, "pinpkg", "1.0.0").await;
    assert_eq!(status, StatusCode::CREATED, "{old}");
    let (status, new) = install(&state, "pinpkg", "2.0.0").await;
    assert_eq!(status, StatusCode::CREATED, "{new}");
    let old_id = old["id"].as_str().unwrap().to_owned();
    let new_id = new["id"].as_str().unwrap().to_owned();
    let (status, body) = request(
        &state,
        "POST",
        &format!("/api/v1/market/packages/{old_id}/enable"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    for id in ["pc_pin_a", "pc_pin_b"] {
        let connection = gateway_domain::ProviderConnection {
            id: id.into(),
            provider_id: "demo".into(),
            display_name: id.into(),
            site: None,
            implementation_kind: "package".into(),
            implementation_id: None,
            package_name: Some("pinpkg".into()),
            package_version: old["version"].as_str().map(str::to_owned),
            package_sha256: old["sha256"].as_str().map(str::to_owned),
            execution_fingerprint: old["execution_fingerprint"].as_str().map(str::to_owned),
            base_url: None,
            allow_private: false,
            auth_kind: "none".into(),
            credential_ref: None,
            capabilities: vec!["chat".into()],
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
    }

    // Pin only A (which is on the active version right now).
    let (status, body) = request(
        &state,
        "PATCH",
        "/api/v1/provider-connections/pc_pin_a",
        Some(json!({"package_pin": true})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(state
        .store
        .provider_connection_package_pinned("pc_pin_a")
        .unwrap());
    assert!(!state
        .store
        .provider_connection_package_pinned("pc_pin_b")
        .unwrap());

    // Enabling the new version rebinds only the follower.
    let (status, body) = request(
        &state,
        "POST",
        &format!("/api/v1/market/packages/{new_id}/enable"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["migrated_connections"], 1);
    assert_eq!(
        state
            .store
            .provider_connection("pc_pin_a")
            .unwrap()
            .unwrap()
            .package_version
            .as_deref(),
        Some("1.0.0")
    );
    assert_eq!(
        state
            .store
            .provider_connection("pc_pin_b")
            .unwrap()
            .unwrap()
            .package_version
            .as_deref(),
        Some("2.0.0")
    );

    // Releasing the pin lets the connection follow again.
    let (status, body) = request(
        &state,
        "PATCH",
        "/api/v1/provider-connections/pc_pin_a",
        Some(json!({"package_pin": false})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!state
        .store
        .provider_connection_package_pinned("pc_pin_a")
        .unwrap());
}

/// A withdrawn registry entry cannot be newly installed (magpie RefuseWithdrawn).
#[tokio::test]
async fn a_withdrawn_package_is_refused_for_new_install() {
    let _lock = env_lock().await;
    let mut files = BTreeMap::new();
    files.insert(
        "package/package.json",
        json!({"name":"wd","version":"1.0.0"})
            .to_string()
            .into_bytes(),
    );
    files.insert(
        "package/index.mjs",
        b"export const p = { auth: { methods: [] } }\n".to_vec(),
    );
    let bytes = pack(files);
    let fixture = serve("wd", vec![VersionFixture::new("1.0.0", bytes.clone())]).await;
    set_registries(fixture.port);
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    // Registry entry carries withdrawn:true.
    state.store.save_market_cache(
        "{\"plugins\":[{\"package\":\"wd\",\"name\":\"WD\",\"providers\":[\"demo\"],\"withdrawn\":true}]}",
        "http://x",
        gateway_domain::now_ms(),
    ).unwrap();
    let (status, err) = install(&state, "wd", "1.0.0").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{err}");
    assert_eq!(err["error"]["code"], "PACKAGE_WITHDRAWN");
}

#[tokio::test]
async fn an_explicit_unlisted_npm_package_is_installed_but_not_enabled() {
    let _lock = env_lock().await;
    let package = "demo-unlisted";
    let version = "0.1.0";
    let tarball = unlisted_tarball(package, version, Some("provider"));
    let fixture = serve(package, vec![VersionFixture::new(version, tarball)]).await;
    set_registries(fixture.port);
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());

    // Without a cached catalogue there is no market at all; the explicit flag
    // is still required before any npm-only name is considered.
    let (status, body) = install_unlisted(&state, package, version, false).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "MARKET_NOT_LOADED");

    // A catalogue that lists something else: the unlisted name is still refused
    // unless the operator explicitly asked for it.
    save_registry(&state, "demo-other", &[]);
    let (status, body) = install_unlisted(&state, package, version, false).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"]["code"], "PACKAGE_NOT_IN_MARKET");

    let (status, body) = install_unlisted(&state, package, version, true).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["manifest"]["kind"], "provider", "{body}");
    assert_eq!(body["manifest"]["provider_ids"], json!(["demo-unlisted"]));
    assert_eq!(body["manifest"]["unreviewed"], json!(true));
    assert_eq!(
        body["active"], false,
        "an unlisted install is never auto-enabled"
    );
    assert_eq!(rows(&state).len(), 1);
}

#[tokio::test]
async fn an_unlisted_package_with_no_recognised_kind_is_refused() {
    let _lock = env_lock().await;
    let package = "demo-untyped";
    let version = "0.1.0";
    let tarball = unlisted_tarball(package, version, None);
    let fixture = serve(package, vec![VersionFixture::new(version, tarball)]).await;
    set_registries(fixture.port);
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (status, body) = install_unlisted(&state, package, version, true).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "PLUGIN_TYPE_UNSUPPORTED");
    assert!(rows(&state).is_empty());
}

#[tokio::test]
async fn a_pi_package_is_refused_by_name_not_installed_silently() {
    let _lock = env_lock().await;
    let package = "pi-antigravity";
    let version = "0.1.0";
    let mut files = BTreeMap::new();
    files.insert(
        "package/package.json",
        json!({
            "name": package,
            "version": version,
            "keywords": ["pi-package"],
            "pi": { "extensions": ["./src/index.ts"] },
            "dependencies": { "@earendil-works/pi-coding-agent": "*" },
        })
        .to_string()
        .into_bytes(),
    );
    files.insert("package/src/index.ts", b"export default 1;\n".to_vec());
    let tarball = pack(files);
    let fixture = serve(package, vec![VersionFixture::new(version, tarball)]).await;
    set_registries(fixture.port);
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());

    // This gateway ships no pi runtime, so installing would produce a package
    // that never runs a single request. The refusal names the reason.
    let (status, body) = install_unlisted(&state, package, version, true).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "PI_PACKAGE_UNSUPPORTED");
    assert!(rows(&state).is_empty());
}

#[tokio::test]
async fn an_unlisted_package_can_be_classified_by_its_live_factory() {
    let _lock = env_lock().await;
    let package = "demo-runtime-unlisted";
    let version = "0.1.0";
    let source = r#"
export const P = async () => ({
  provider: { id: "runtime-demo", name: "Runtime Demo" },
  config: async () => {},
});
"#;
    let mut files = BTreeMap::new();
    files.insert(
        "package/package.json",
        json!({ "name": package, "version": version })
            .to_string()
            .into_bytes(),
    );
    files.insert("package/index.mjs", source.as_bytes().to_vec());
    let tarball = pack(files);
    let fixture = serve(package, vec![VersionFixture::new(version, tarball)]).await;
    set_registries(fixture.port);
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (status, body) = install_unlisted(&state, package, version, true).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["manifest"]["kind"], "provider", "{body}");
    assert_eq!(
        body["manifest"]["provider_ids"],
        json!(["runtime-demo"]),
        "{body}"
    );
    assert_eq!(body["manifest"]["unreviewed"], json!(true));
    assert_eq!(body["active"], false);
}

/// A plugin that declares itself only through `auth` — `{ auth: { provider,
/// methods } }` with no `provider` object — is a provider.
///
/// This is the shape `magpie-muse-web` (and others on npm) use. Reading only
/// `plugin.provider.id` classified them as "no recognised kind", so they could
/// not be installed at all, and their sign-in methods were dropped with them.
#[tokio::test]
async fn a_plugin_that_names_its_provider_through_auth_is_a_provider() {
    let _lock = env_lock().await;
    let package = "demo-auth-only";
    let version = "0.1.0";
    let source = r#"
export const AuthOnlyPlugin = async () => ({
  config: async () => {},
  auth: {
    provider: "auth-only",
    name: "Auth Only",
    methods: [{ type: "oauth", label: "Browser sign-in" }],
  },
  "chat.headers": async () => {},
});
"#;
    let mut files = BTreeMap::new();
    files.insert(
        "package/package.json",
        json!({ "name": package, "version": version })
            .to_string()
            .into_bytes(),
    );
    files.insert("package/index.mjs", source.as_bytes().to_vec());
    let tarball = pack(files);
    let fixture = serve(package, vec![VersionFixture::new(version, tarball)]).await;
    set_registries(fixture.port);
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (status, body) = install_unlisted(&state, package, version, true).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["manifest"]["kind"], "provider", "{body}");
    assert_eq!(
        body["manifest"]["provider_ids"],
        json!(["auth-only"]),
        "the id in auth.provider is the provider id: {body}"
    );
}

/// The module is whatever the package says it is: `exports`, `main`, or the
/// file a `magpie.<hook>` names. `src/index.js` (declared as
/// `magpie.middleware`) and `magpie/index.mjs` are real layouts on npm, and the
/// loader's old hard requirement on `package/index.mjs` rejected both.
#[tokio::test]
async fn a_package_whose_module_is_not_index_mjs_still_loads() {
    let _lock = env_lock().await;
    for (package, entry, magpie) in [
        // The real `magpie-turn-guard` shape: no main, no exports.
        (
            "demo-src-entry",
            "package/src/index.js",
            json!({ "middleware": "./src/index.js" }),
        ),
        (
            "demo-nested-entry",
            "package/magpie/index.mjs",
            json!({ "middleware": "./magpie/index.mjs" }),
        ),
        // The declared-main shape, which needs no magpie field at all.
        ("demo-declared-main", "package/host.mjs", json!(null)),
    ] {
        let version = "0.1.0";
        let source = r#"
export const EntryPlugin = async () => ({
  provider: { id: "entry-demo", name: "Entry Demo" },
  config: async () => {},
});
"#;
        let mut manifest = json!({ "name": package, "version": version });
        if package == "demo-declared-main" {
            manifest["main"] = json!("./host.mjs");
        }
        if !magpie.is_null() {
            manifest["magpie"] = magpie;
        }
        let mut files = BTreeMap::new();
        files.insert("package/package.json", manifest.to_string().into_bytes());
        files.insert(entry, source.as_bytes().to_vec());
        let tarball = pack(files);
        let fixture = serve(package, vec![VersionFixture::new(version, tarball)]).await;
        set_registries(fixture.port);
        let dir = tempfile::tempdir().unwrap();
        let state = context(dir.path());
        let (status, body) = install_unlisted(&state, package, version, true).await;
        assert_eq!(status, StatusCode::CREATED, "{package}: {body}");
        assert_eq!(
            body["manifest"]["provider_ids"],
            json!(["entry-demo"]),
            "{package}: {body}"
        );
    }
}

/// A page beside a provider's module is that module's accessory: the package is
/// a provider (`magpie-workbuddy-plus` declares both `main` and `magpie.page`).
#[tokio::test]
async fn a_page_beside_a_provider_module_keeps_the_provider_kind() {
    let _lock = env_lock().await;
    let package = "demo-provider-with-page";
    let version = "0.1.0";
    let source = r#"
export const BothPlugin = async () => ({
  provider: { id: "both-demo", name: "Both Demo" },
  config: async () => {},
});
"#;
    let mut files = BTreeMap::new();
    files.insert(
        "package/package.json",
        json!({
            "name": package,
            "version": version,
            "main": "./index.mjs",
            "magpie": { "page": { "title": "Board", "file": "page/index.html" } }
        })
        .to_string()
        .into_bytes(),
    );
    files.insert("package/index.mjs", source.as_bytes().to_vec());
    files.insert(
        "package/page/index.html",
        b"<!doctype html><title>Board</title>".to_vec(),
    );
    let tarball = pack(files);
    let fixture = serve(package, vec![VersionFixture::new(version, tarball)]).await;
    set_registries(fixture.port);
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let (status, body) = install_unlisted(&state, package, version, true).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["manifest"]["kind"], "provider", "{body}");
    assert_eq!(
        body["manifest"]["provider_ids"],
        json!(["both-demo"]),
        "{body}"
    );
    // The page is still recorded, so the console offers to open it.
    assert_eq!(
        body["manifest"]["page"]["file"], "page/index.html",
        "{body}"
    );
}

/// magpie names a plugin's kind by naming its hook (`magpie.agent`,
/// `magpie.page`, …), not by a `kind` field. Reading only `kind` and `providers`
/// refused every one of them.
#[tokio::test]
async fn a_declarative_hook_kind_is_read_from_the_manifest() {
    let _lock = env_lock().await;
    for (package, hook, expected) in [
        ("demo-declared-page", "page", "page"),
        ("demo-declared-agent", "agent", "agent"),
        ("demo-declared-middleware", "middleware", "middleware"),
        ("demo-declared-tools", "tools", "tools"),
        ("demo-declared-search", "search", "search"),
    ] {
        let version = "0.1.0";
        // `agent` is declared with a file, the rest as settings objects — both
        // spellings are in use.
        let magpie = if hook == "agent" {
            json!({ "agent": "./thing.agent.js" })
        } else {
            json!({ hook: { "title": "Demo" } })
        };
        let mut files = BTreeMap::new();
        files.insert(
            "package/package.json",
            json!({ "name": package, "version": version, "magpie": magpie })
                .to_string()
                .into_bytes(),
        );
        files.insert(
            "package/index.mjs",
            b"export const fixture = true\n".to_vec(),
        );
        files.insert(
            "package/thing.agent.js",
            b"export const agent = 1\n".to_vec(),
        );
        let tarball = pack(files);
        let fixture = serve(package, vec![VersionFixture::new(version, tarball)]).await;
        set_registries(fixture.port);
        let dir = tempfile::tempdir().unwrap();
        let state = context(dir.path());
        let (status, body) = install_unlisted(&state, package, version, true).await;
        assert_eq!(status, StatusCode::CREATED, "{package}: {body}");
        assert_eq!(body["manifest"]["kind"], expected, "{package}: {body}");
    }
}
