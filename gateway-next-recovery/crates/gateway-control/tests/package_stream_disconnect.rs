//! A package streamed answer whose client goes away must release the upstream.
//!
//! This is the gateway-level half of the disconnect story. Through the real
//! route a streamed package answer travels gateway → provider host → Node runner
//! → the package's fetch → the vendor. When the client stops reading, the
//! gateway's pump stops, `package_chat` tears its host down, the runner's next
//! frame hits a closed pipe, and the vendor connection is released.
//!
//! The mock reports the moment its own client disappears (its body sink stops
//! accepting frames), which is the observable form of "the upstream connection
//! was closed" — and it never closes that connection itself, so the signal can
//! only come from the other side.
//!
//! The disconnect here is the response body being dropped, which is what the
//! HTTP layer does when a client's connection breaks; the process-level pipe
//! case is covered in `package_chat.rs`.
use axum::{
    body::{Body, Bytes},
    http::{Request, StatusCode},
    response::Response,
    routing::post,
    Json, Router,
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_domain::{new_id, ProviderConnection, ProviderConnectionModel};
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::{packages::InstalledPackage, Store};
use serde_json::{json, Value};
use std::{
    io::Write,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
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
    enc.flush().unwrap();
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

fn connection(id: &str, name: &str, port: u16) -> ProviderConnection {
    ProviderConnection {
        id: id.into(),
        provider_id: "demo".into(),
        display_name: "Stream".into(),
        site: None,
        implementation_kind: "package".into(),
        implementation_id: None,
        package_name: Some(name.into()),
        package_version: Some("1.0.0".into()),
        package_sha256: Some("a".repeat(64)),
        execution_fingerprint: Some("fp".into()),
        base_url: Some(format!("http://127.0.0.1:{port}")),
        allow_private: true,
        auth_kind: "api_key".into(),
        credential_ref: None,
        capabilities: vec!["chat".into(), "stream".into()],
        enabled: true,
        status: "ready".into(),
        last_error: None,
        revision: 1,
        created_at: 1,
        updated_at: 1,
        checkin_enabled: false,
    }
}

/// One model row so `m@pc_sd` resolves without a catalogue probe.
fn seed_model(state: &GatewayContext, id: &str) {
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
                fetched_at: None,
                first_seen_at: 1,
                last_seen_at: 1,
            }],
        )
        .unwrap();
}

#[tokio::test]
async fn a_client_that_stops_reading_releases_the_package_upstream() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());

    // The mock keeps producing frames and reports the first one that has
    // nowhere to go: that is its own client (the Node runner) having gone away.
    let (gone_tx, mut gone_rx) = mpsc::channel::<&'static str>(1);
    let gone = Arc::new(Mutex::new(Some(gone_tx)));
    let sink = gone.clone();
    let app = Router::new().route(
        "/chat/completions",
        post(move |Json(_body): Json<Value>| {
            let sink = sink.clone();
            async move {
                let (tx, rx) = mpsc::channel::<Result<String, std::convert::Infallible>>(8);
                tokio::spawn(async move {
                    for index in 0..200 {
                        let frame = format!(
                            "data: {{\"choices\":[{{\"delta\":{{\"content\":\"tick{index}\"}}}}]}}\n\n"
                        );
                        if tx.send(Ok(frame)).await.is_err() {
                            // The sink stopped accepting frames: this mock's own
                            // client is gone. Take the reporter out first so the
                            // lock is not held across an await.
                            let reporter = { sink.lock().unwrap().take() };
                            if let Some(reporter) = reporter {
                                let _ = reporter.send("upstream-closed").await;
                            }
                            return;
                        }
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                });
                Response::builder()
                    .header("content-type", "text/event-stream")
                    .body(Body::from_stream(ReceiverStream::new(rx)))
                    .unwrap()
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let src = format!(
        r#"
export const P = async () => ({{
  provider: {{ id: "demo" }},
  config: async (cfg) => {{ cfg.provider.demo = {{ api: "http://127.0.0.1:{port}" }}; }},
  auth: {{ methods: [], loader: async () => ({{ baseURL: "http://127.0.0.1:{port}", fetch: async (u, i) => fetch(u, i) }}) }},
}});
"#
    );
    let bytes = tarball(&src);
    state
        .store
        .insert_installed_package(&package("pkg_sd", "stream-auth", "provider", &bytes), &bytes)
        .unwrap();
    let secret = state.vault.encrypt(&new_id("fixture_"), "pc_sd").unwrap();
    state
        .store
        .create_provider_connection(&connection("pc_sd", "stream-auth", port), Some(&secret))
        .unwrap();
    seed_model(&state, "pc_sd");

    let request = Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {}", state.store.create_key("disconnect").unwrap().1))
        .body(Body::from(
            json!({"model":"m@pc_sd","stream":true,"messages":[{"role":"user","content":"hi"}]})
                .to_string(),
        ))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    // Read exactly one frame, then walk away — the client-side disconnect.
    use futures_util::StreamExt;
    let mut stream = Body::into_data_stream(response.into_body());
    let first: Option<Bytes> = tokio::time::timeout(Duration::from_secs(40), stream.next())
        .await
        .expect("the first frame arrives")
        .and_then(Result::ok);
    let first = String::from_utf8_lossy(&first.expect("one frame")).to_string();
    assert!(first.contains("tick0"), "{first}");
    drop(stream);

    let signalled = tokio::time::timeout(Duration::from_secs(15), gone_rx.recv()).await;
    server.abort();
    assert_eq!(
        signalled.ok().flatten(),
        Some("upstream-closed"),
        "the vendor connection must be released after the client stopped reading"
    );

    // The request is booked as cancelled, not as a success with a short body.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let mut record = None;
    while std::time::Instant::now() < deadline {
        let rows = state.store.requests().unwrap();
        if let Some(row) = rows.first() {
            record = Some(row.clone());
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let record = record.expect("a request record is written for the cancelled call");
    assert_eq!(record.status, "cancelled", "{record:?}");
    assert_eq!(record.status_code, 499, "{record:?}");
    assert_eq!(record.error_code.as_deref(), Some("CLIENT_CANCELLED"), "{record:?}");
}