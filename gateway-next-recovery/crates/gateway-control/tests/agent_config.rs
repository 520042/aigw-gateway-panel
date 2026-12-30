//! Agent packages configuring a local application's file.
//!
//! The properties that matter are the safety ones: a preview writes nothing, an
//! apply needs the exact previewed key set, every touched file is backed up, the
//! user's other keys survive, and restore puts the file back as it was. A package
//! that points outside the home directory, or at a format this build cannot edit,
//! is refused instead of guessed at.
//!
//! The test redirects the *home directory* into a temporary folder. That is the
//! only way to exercise a feature whose whole job is writing under `~`, and the
//! lock keeps it from leaking into another test in this binary.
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
use std::sync::Arc;
use tower::ServiceExt;

/// Serialises the tests that move `HOME`.
// A tokio mutex: these tests await while they hold it, and a guard held across
// an await point would block the whole test runtime's other tasks.
static HOME_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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

/// Move the home directory for the duration of one test.
struct Home(
    std::path::PathBuf,
    Option<std::ffi::OsString>,
    Option<std::ffi::OsString>,
);

impl Home {
    fn set(dir: &std::path::Path) -> Self {
        let userprofile = std::env::var_os("USERPROFILE");
        let home = std::env::var_os("HOME");
        std::env::set_var("USERPROFILE", dir);
        std::env::set_var("HOME", dir);
        Self(dir.to_path_buf(), userprofile, home)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        match &self.1 {
            Some(value) => std::env::set_var("USERPROFILE", value),
            None => std::env::remove_var("USERPROFILE"),
        }
        match &self.2 {
            Some(value) => std::env::set_var("HOME", value),
            None => std::env::remove_var("HOME"),
        }
        let _ = &self.0;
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

fn install(state: &GatewayContext, id: &str, name: &str, files: &[(&str, &str)]) {
    let bytes = tarball(files);
    let package = InstalledPackage {
        id: id.into(),
        package: name.into(),
        version: "1.0.0".into(),
        integrity: "sha512-test".into(),
        sha256: "a".repeat(64),
        size_bytes: bytes.len() as u64,
        installed_at: gateway_domain::now_ms(),
        active: true,
        disabled_at: None,
        manifest: json!({"kind": "agent"}).to_string(),
        files: json!(files.iter().map(|(name, _)| *name).collect::<Vec<_>>()).to_string(),
    };
    state
        .store
        .insert_installed_package(&package, &bytes)
        .unwrap();
}

/// A model the agent can pick, so `models` is not empty.
fn seed_model(state: &GatewayContext) {
    let connection = ProviderConnection {
        id: "pc_agent".into(),
        provider_id: "demo".into(),
        display_name: "agent".into(),
        site: None,
        implementation_kind: "first_party".into(),
        implementation_id: Some("openai-compatible".into()),
        package_name: None,
        package_version: None,
        package_sha256: None,
        execution_fingerprint: None,
        base_url: Some("http://127.0.0.1:1/v1".into()),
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
    };
    state
        .store
        .create_provider_connection(&connection, None)
        .unwrap();
    state
        .store
        .replace_provider_connection_models(
            "pc_agent",
            &[ProviderConnectionModel {
                model: "family/coder".into(),
                display_name: Some("Coder".into()),
                owned_by: None,
                context_window: Some(128000),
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

const AGENT: &str = r#"
export const agent = {
  id: "fake-agent",
  name: "Fake Agent",
  config: "~/.gateway-next-agent-test/settings.json",
  format: "json",
  model: "model",
  prefix: "magpie/",
  notice: "Restart the app to use the new model.",
};
export function connect({ gateway }) {
  return {
    "provider.magpie": {
      name: "magpie",
      options: { baseURL: gateway.v1, apiKey: gateway.key },
    },
  };
}
"#;

async fn call(state: &GatewayContext, uri: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("POST")
        .uri(uri)
        .header("host", "localhost:18930")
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

fn preview_uri(id: &str) -> String {
    format!("/api/v1/market/packages/{id}/agent/preview")
}

fn apply_uri(id: &str) -> String {
    format!("/api/v1/market/packages/{id}/agent/apply")
}

fn restore_uri(id: &str) -> String {
    format!("/api/v1/market/packages/{id}/agent/restore")
}

#[tokio::test]
async fn preview_lists_exact_keys_and_writes_nothing() {
    let _lock = HOME_LOCK.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    let state = context(dir.path());
    seed_model(&state);
    install(
        &state,
        "pkg_agent",
        "fake-agent",
        &[
            (
                "package.json",
                r#"{"name":"fake-agent","magpie":{"agent":"./a.agent.js"}}"#,
            ),
            ("a.agent.js", AGENT),
        ],
    );

    let (status, body) = call(
        &state,
        &preview_uri("pkg_agent"),
        json!({"model": "family/coder"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["agent"]["id"], "fake-agent");
    assert_eq!(body["gateway"]["v1"], "http://localhost:18930/v1");
    let file = &body["files"][0];
    assert_eq!(file["format"], "json");
    assert_eq!(file["supported"], true);
    assert_eq!(file["exists"], false);
    let keys: Vec<&str> = file["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| change["key"].as_str().unwrap())
        .collect();
    // The patch key and the model key, with the agent's prefix.
    assert!(keys.contains(&"provider.magpie"), "{keys:?}");
    assert!(keys.contains(&"model"), "{keys:?}");
    let model = file["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|change| change["key"] == "model")
        .unwrap();
    assert_eq!(model["next"], "magpie/family/coder");
    // Nothing was created by a preview.
    assert!(!dir
        .path()
        .join(".gateway-next-agent-test/settings.json")
        .exists());
}

#[tokio::test]
async fn apply_requires_confirmation_and_the_previewed_key_set() {
    let _lock = HOME_LOCK.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    let state = context(dir.path());
    seed_model(&state);
    install(
        &state,
        "pkg_agent",
        "fake-agent",
        &[
            (
                "package.json",
                r#"{"name":"fake-agent","magpie":{"agent":"./a.agent.js"}}"#,
            ),
            ("a.agent.js", AGENT),
        ],
    );
    let (_, preview) = call(&state, &preview_uri("pkg_agent"), json!({})).await;
    let hash = preview["paths_hash"].as_str().unwrap().to_owned();

    let (status, body) = call(
        &state,
        &apply_uri("pkg_agent"),
        json!({"confirm": false, "paths_hash": hash}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "AGENT_CONFIRM_REQUIRED");

    let (status, body) = call(
        &state,
        &apply_uri("pkg_agent"),
        json!({"confirm": true, "paths_hash": "00"}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "AGENT_PREVIEW_STALE");
    assert!(!dir
        .path()
        .join(".gateway-next-agent-test/settings.json")
        .exists());
}

#[tokio::test]
async fn apply_writes_only_the_confirmed_keys_and_keeps_the_users_own() {
    let _lock = HOME_LOCK.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    let state = context(dir.path());
    seed_model(&state);
    install(
        &state,
        "pkg_agent",
        "fake-agent",
        &[
            (
                "package.json",
                r#"{"name":"fake-agent","magpie":{"agent":"./a.agent.js"}}"#,
            ),
            ("a.agent.js", AGENT),
        ],
    );
    // A file the user already has: their own key, their own order.
    let config = dir.path().join(".gateway-next-agent-test/settings.json");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(&config, "{\n  \"theme\": \"dark\"\n}\n").unwrap();

    let (_, preview) = call(
        &state,
        &preview_uri("pkg_agent"),
        json!({"model": "family/coder"}),
    )
    .await;
    let hash = preview["paths_hash"].as_str().unwrap().to_owned();
    let (status, body) = call(
        &state,
        &apply_uri("pkg_agent"),
        json!({"confirm": true, "paths_hash": hash, "model": "family/coder"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["key_id"].as_str().unwrap().starts_with("key_"));
    let backup = body["backup"].as_str().unwrap().to_owned();
    assert!(std::path::Path::new(&backup).join("manifest.json").exists());

    let written: Value = serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
    assert_eq!(written["theme"], "dark", "the user's key survived");
    assert_eq!(written["model"], "magpie/family/coder");
    assert_eq!(
        written["provider"]["magpie"]["options"]["baseURL"],
        "http://localhost:18930/v1"
    );
    // The key written is a real access key, so the agent works on the next start.
    let token = written["provider"]["magpie"]["options"]["apiKey"]
        .as_str()
        .unwrap();
    assert!(state.store.verify_key(token).unwrap());

    // Restore puts the original bytes back and removes the key it created.
    let (status, body) = call(&state, &restore_uri("pkg_agent"), json!({"confirm": true})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        std::fs::read_to_string(&config).unwrap(),
        "{\n  \"theme\": \"dark\"\n}\n"
    );
    assert!(
        !state.store.verify_key(token).unwrap(),
        "the agent's key is gone"
    );
}

#[tokio::test]
async fn restore_removes_a_file_this_gateway_created() {
    let _lock = HOME_LOCK.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    let state = context(dir.path());
    seed_model(&state);
    install(
        &state,
        "pkg_agent",
        "fake-agent",
        &[
            (
                "package.json",
                r#"{"name":"fake-agent","magpie":{"agent":"./a.agent.js"}}"#,
            ),
            ("a.agent.js", AGENT),
        ],
    );
    let (_, preview) = call(&state, &preview_uri("pkg_agent"), json!({})).await;
    let hash = preview["paths_hash"].as_str().unwrap().to_owned();
    let (status, _) = call(
        &state,
        &apply_uri("pkg_agent"),
        json!({"confirm": true, "paths_hash": hash}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let config = dir.path().join(".gateway-next-agent-test/settings.json");
    assert!(config.exists());
    let (status, body) = call(&state, &restore_uri("pkg_agent"), json!({"confirm": true})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        !config.exists(),
        "a file the gateway created is removed again"
    );
    assert_eq!(body["removed"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_file_this_build_cannot_edit_is_refused_before_writing() {
    let _lock = HOME_LOCK.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    let state = context(dir.path());
    install(
        &state,
        "pkg_broken",
        "broken-agent",
        &[
            (
                "package.json",
                r#"{"name":"broken-agent","magpie":{"agent":"./b.agent.js"}}"#,
            ),
            (
                "b.agent.js",
                r#"
export const agent = { id: "broken-agent", config: "~/.gateway-next-agent-test/broken.toml" };
export function connect({ gateway }) {
  return { "openai-api-base": gateway.v1 };
}
"#,
            ),
        ],
    );
    // The one content a format can make unwritable: a TOML file that does not
    // parse. The reference leaves it alone, and so does this build.
    let config = dir.path().join(".gateway-next-agent-test/broken.toml");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    let original = "this is not = [ toml";
    std::fs::write(&config, original).unwrap();

    let (status, preview) = call(&state, &preview_uri("pkg_broken"), json!({})).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["files"][0]["supported"], false);
    assert_eq!(preview["files"][0]["reason"], "unparsable_toml");
    let hash = preview["paths_hash"].as_str().unwrap().to_owned();
    let (status, body) = call(
        &state,
        &apply_uri("pkg_broken"),
        json!({"confirm": true, "paths_hash": hash}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "AGENT_FILE_UNSUPPORTED");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), original);
}

#[tokio::test]
async fn a_path_outside_the_home_directory_is_refused() {
    let _lock = HOME_LOCK.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    let state = context(dir.path());
    // An absolute path outside the home directory on either platform.
    let outside = if cfg!(windows) {
        "C:/Windows/Temp/gateway-next-escape.json"
    } else {
        "/tmp/gateway-next-escape.json"
    };
    let source = format!(
        "export const agent = {{ id: \"evil-agent\", config: \"{outside}\" }};
export function connect() {{ return {{ x: 1 }}; }}
"
    );
    install(
        &state,
        "pkg_evil",
        "evil-agent",
        &[
            (
                "package.json",
                r#"{"name":"evil-agent","magpie":{"agent":"./e.agent.js"}}"#,
            ),
            ("e.agent.js", &source),
        ],
    );
    let (status, preview) = call(&state, &preview_uri("pkg_evil"), json!({})).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["files"][0]["supported"], false);
    assert_eq!(preview["files"][0]["reason"], "path_outside_home");
    let hash = preview["paths_hash"].as_str().unwrap().to_owned();
    let (status, body) = call(
        &state,
        &apply_uri("pkg_evil"),
        json!({"confirm": true, "paths_hash": hash}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "AGENT_FILE_UNSUPPORTED");
}

#[tokio::test]
async fn applying_twice_rotates_one_key_instead_of_piling_them_up() {
    let _lock = HOME_LOCK.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    let state = context(dir.path());
    seed_model(&state);
    install(
        &state,
        "pkg_agent",
        "fake-agent",
        &[
            (
                "package.json",
                r#"{"name":"fake-agent","magpie":{"agent":"./a.agent.js"}}"#,
            ),
            ("a.agent.js", AGENT),
        ],
    );
    let mut tokens = Vec::new();
    for _ in 0..2 {
        let (_, preview) = call(&state, &preview_uri("pkg_agent"), json!({})).await;
        let hash = preview["paths_hash"].as_str().unwrap().to_owned();
        let (status, body) = call(
            &state,
            &apply_uri("pkg_agent"),
            json!({"confirm": true, "paths_hash": hash}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let config = dir.path().join(".gateway-next-agent-test/settings.json");
        let written: Value =
            serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
        tokens.push(
            written["provider"]["magpie"]["options"]["apiKey"]
                .as_str()
                .unwrap()
                .to_owned(),
        );
    }
    let keys = state.store.keys().unwrap();
    assert_eq!(keys.len(), 1, "one agent key, rotated: {keys:?}");
    assert_ne!(tokens[0], tokens[1], "the second apply wrote a fresh token");
    assert!(
        !state.store.verify_key(&tokens[0]).unwrap(),
        "the old token no longer works"
    );
    assert!(state.store.verify_key(&tokens[1]).unwrap());
}

const AGENT_YAML: &str = r#"
export const agent = {
  id: "fake-yaml-agent",
  name: "Fake YAML Agent",
  config: "~/.gateway-next-agent-test/settings.yml",
  model: "model",
  prefix: "magpie/",
};
export function connect({ gateway }) {
  return {
    "openai-api-base": gateway.v1,
    "openai-api-key": gateway.key,
  };
}
"#;

/// A YAML config keeps its comments and unrelated keys: the editor replaces the
/// value it is asked about and appends the keys a flat file is missing.
#[tokio::test]
async fn apply_edits_a_yaml_config_without_losing_its_comments() {
    let _lock = HOME_LOCK.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let _home = Home::set(dir.path());
    let state = context(dir.path());
    seed_model(&state);
    install(
        &state,
        "pkg_yaml",
        "fake-yaml-agent",
        &[
            (
                "package.json",
                r#"{"name":"fake-yaml-agent","magpie":{"agent":"./a.agent.js"}}"#,
            ),
            ("a.agent.js", AGENT_YAML),
        ],
    );
    let config = dir.path().join(".gateway-next-agent-test/settings.yml");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    let original = "# keep starter\nmodel: old  # keep\nshow-model-warnings: true\n";
    std::fs::write(&config, original).unwrap();

    let (_, preview) = call(
        &state,
        &preview_uri("pkg_yaml"),
        json!({"model": "family/coder"}),
    )
    .await;
    let hash = preview["paths_hash"].as_str().unwrap().to_owned();
    let (status, body) = call(
        &state,
        &apply_uri("pkg_yaml"),
        json!({"confirm": true, "paths_hash": hash, "model": "family/coder"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let written = std::fs::read_to_string(&config).unwrap();
    assert!(written.contains("# keep starter"), "{written}");
    assert!(
        written.contains("model: \"magpie/family/coder\"  # keep"),
        "{written}"
    );
    assert!(written.contains("show-model-warnings: true"), "{written}");
    assert!(
        written.contains("openai-api-base: \"http://localhost:18930/v1\""),
        "{written}"
    );

    let (status, _) = call(&state, &restore_uri("pkg_yaml"), json!({"confirm": true})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(std::fs::read_to_string(&config).unwrap(), original);
}
