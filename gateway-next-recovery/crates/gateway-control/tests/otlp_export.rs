//! OTLP export end to end: a real (mock) collector on loopback receives the
//! spans the gateway queues, with the headers it was configured with, and a
//! dead collector never makes a request wait.
use axum::{
    body::Body,
    http::{Request, StatusCode},
    routing::post,
    Json, Router,
};
use gateway_control::otlp::{OtlpConfig, OtlpExporter};
use gateway_control::router;
use gateway_domain::{RequestRecord, Usage};
use std::sync::Arc;
use tokio::sync::Mutex;
use tower::ServiceExt;

fn context(dir: &std::path::Path, otlp: Option<OtlpExporter>) -> gateway_control::GatewayContext {
    use gateway_credentials::Vault;
    use gateway_plugin_registry::PluginCatalog;
    use gateway_relay::OpenAiRelay;
    use gateway_storage::Store;
    gateway_control::GatewayContext {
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
        otlp,
    }
}

fn record(id: &str) -> RequestRecord {
    RequestRecord {
        id: id.into(),
        source_id: "pc_a".into(),
        model: "gpt-5".into(),
        key_id: None,
        status: "success".into(),
        status_code: 200,
        error_code: None,
        stream: true,
        ttfb_ms: Some(50),
        duration_ms: 300,
        usage: Usage {
            input_tokens: Some(3),
            output_tokens: Some(4),
            total_tokens: Some(7),
            ..Default::default()
        },
        agent: None,
        purpose: None,
        cost_usd: None,
        created_at: 1_700_000_000_000,
    }
}

/// A collector: records every POST (headers + JSON body) and answers 200.
async fn start_collector() -> (
    String,
    Arc<Mutex<Vec<(Vec<(String, String)>, serde_json::Value)>>>,
) {
    let seen: Arc<Mutex<Vec<(Vec<(String, String)>, serde_json::Value)>>> = Arc::default();
    let sink = seen.clone();
    let app = Router::new().route(
        "/v1/traces",
        post(move |headers: axum::http::HeaderMap, Json(body): Json<serde_json::Value>| {
            let sink = sink.clone();
            async move {
                let mut pairs = Vec::new();
                for (name, value) in headers.iter() {
                    pairs.push((name.as_str().to_string(), value.to_str().unwrap_or("").to_string()));
                }
                sink.lock().await.push((pairs, body));
                Json(serde_json::json!({}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://127.0.0.1:{port}/v1/traces"), seen)
}

#[tokio::test]
async fn a_queued_request_reaches_the_collector_with_the_configured_header() {
    let (endpoint, seen) = start_collector().await;
    let config = OtlpConfig::new(
        endpoint,
        vec![("authorization".into(), "Bearer collector-token".into())],
        1.0,
    )
    .unwrap();
    let exporter = OtlpExporter::spawn(config);
    exporter.enqueue(&record("req_otlp_1"));
    exporter.enqueue(&record("req_otlp_2"));

    // The worker batches; wait until at least one POST with both spans lands.
    let mut _delivered = 0usize;
    for _ in 0..80 {
        let posts = seen.lock().await;
        _delivered = posts
            .iter()
            .map(|(_, body)| {
                body["resourceSpans"][0]["scopeSpans"][0]["spans"]
                    .as_array()
                    .map_or(0, Vec::len)
            })
            .sum();
        if _delivered >= 2 {
            break;
        }
        drop(posts);
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    let posts = seen.lock().await;
    assert!(!posts.is_empty(), "collector received nothing");
    let ids: Vec<String> = posts
        .iter()
        .flat_map(|(_, body)| {
            body["resourceSpans"][0]["scopeSpans"][0]["spans"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .map(|span| {
            span["attributes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|attribute| attribute["key"] == "gateway.request.id")
                .unwrap()["value"]["stringValue"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    assert!(ids.contains(&"req_otlp_1".to_string()), "{ids:?}");
    assert!(ids.contains(&"req_otlp_2".to_string()), "{ids:?}");
    // The configured header reached the collector with its value intact.
    let (headers, _) = &posts[0];
    assert!(
        headers
            .iter()
            .any(|(name, value)| name == "authorization" && value == "Bearer collector-token"),
        "{headers:?}"
    );

    let status = exporter.status();
    assert!(status.delivered >= 1, "{status:?}");
    assert_eq!(status.dropped, 0, "{status:?}");
    assert_eq!(status.last_error, None, "{status:?}");
}

#[tokio::test]
async fn a_dead_collector_is_counted_as_a_failure_and_never_delays_the_caller() {
    // Port 9 (discard) on loopback: connection refused, nothing listening.
    let config = OtlpConfig::new("http://127.0.0.1:9/v1/traces".into(), vec![], 1.0).unwrap();
    let exporter = OtlpExporter::spawn(config);
    let mut settled = exporter.settle_watch();
    let started = std::time::Instant::now();
    exporter.enqueue(&record("req_dead_1"));
    // Enqueue is pure queueing: it must return long before the three retries
    // (250 ms + 1 s) and the connection attempt could have finished.
    assert!(
        started.elapsed() < std::time::Duration::from_millis(50),
        "enqueue blocked for {:?}",
        started.elapsed()
    );
    // Wait for the worker's verdict instead of guessing how long the connect
    // refusal and the retry backoff take on this machine.
    tokio::time::timeout(std::time::Duration::from_secs(30), settled.wait_for(|value| *value >= 1))
        .await
        .expect("export POST settles within 30s")
        .unwrap();
    let failed = exporter.status().failed;
    assert!(failed >= 1, "expected one failed export POST: {:?}", exporter.status());
    let status = exporter.status();
    assert!(status.last_error.is_some(), "{status:?}");
    assert_eq!(status.delivered, 0, "{status:?}");
}

#[tokio::test]
async fn the_status_endpoint_reports_disabled_without_configuration_and_counts_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path(), None);
    let request = Request::builder()
        .method("GET")
        .uri("/api/v1/otlp")
        .header("host", "localhost")
        .body(Body::empty())
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["enabled"], false);
    assert_eq!(body["header_names"], serde_json::json!([]));
    assert_eq!(body["queued"], 0);

    // Configured: the endpoint and the header NAMES are visible, values are not.
    let (endpoint, _seen) = start_collector().await;
    let config = OtlpConfig::new(
        endpoint,
        vec![("authorization".into(), "Bearer secret-should-not-leak".into())],
        1.0,
    )
    .unwrap();
    let state = context(dir.path(), Some(OtlpExporter::spawn(config)));
    let request = Request::builder()
        .method("GET")
        .uri("/api/v1/otlp")
        .header("host", "localhost")
        .body(Body::empty())
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let body: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(body["enabled"], true);
    assert_eq!(body["header_names"], serde_json::json!(["authorization"]));
    assert!(text.contains("127.0.0.1"), "{text}");
    assert!(!text.contains("secret-should-not-leak"), "header value leaked: {text}");
}

#[tokio::test]
async fn the_test_endpoint_sends_one_probe_span_and_relays_the_collector_status() {
    let (endpoint, seen) = start_collector().await;
    let dir = tempfile::tempdir().unwrap();
    let config = OtlpConfig::new(endpoint, vec![], 1.0).unwrap();
    let state = context(dir.path(), Some(OtlpExporter::spawn(config)));
    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/otlp/test")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["ok"], true, "{body}");
    assert_eq!(body["delivered"], true, "{body}");
    let posts = seen.lock().await;
    let probe: Vec<_> = posts
        .iter()
        .flat_map(|(_, body)| body["resourceSpans"][0]["scopeSpans"][0]["spans"].as_array().cloned().unwrap_or_default())
        .filter(|span| {
            span["attributes"].as_array().unwrap().iter().any(|attribute| {
                attribute["key"] == "gateway.request.id" && attribute["value"]["stringValue"] == "otlp_probe"
            })
        })
        .collect();
    assert_eq!(probe.len(), 1, "exactly one probe span");

    // Not configured: the probe says so instead of 404 or a 500.
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path(), None);
    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/otlp/test")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["ok"], false);
    assert!(body["message"].as_str().unwrap().contains("not configured"), "{body}");
}
