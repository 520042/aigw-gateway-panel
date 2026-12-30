//! The live progress stream: `/api/v1/requests/stream` answers with
//! `text/event-stream`, and the first frame is the snapshot as of connecting.
//! What arrives afterwards is driven by `ProgressHub`, which the request path
//! publishes to; the end-to-end request flow is covered by the chat tests.
use axum::body::Body;
use axum::http::{Request, StatusCode};
use gateway_control::{progress::ProgressHub, router};

use std::sync::Arc;
use tower::ServiceExt;



fn context(dir: &std::path::Path) -> gateway_control::GatewayContext {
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
        otlp: None,
    }
}

#[tokio::test]
async fn the_stream_opens_with_a_full_snapshot_over_event_stream() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let hub: Arc<ProgressHub> = state.progress.clone();
    hub.started("req_live", "gpt-5", Some("pc_a"));
    hub.finished("req_done", "claude", Some("pc_b"), "success", 200, None, 420, true);

    let request = Request::builder()
        .method("GET")
        .uri("/api/v1/requests/stream")
        .header("host", "localhost")
        .body(Body::empty())
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let headers = response.headers();
    assert!(
        headers["content-type"].to_str().unwrap().starts_with("text/event-stream"),
        "{headers:?}"
    );

    // Read until the first event frame is complete (the stream never ends on
    // its own, so `frame()` with a timeout is the only safe read).
    let mut body = response.into_body();
    let text = read_until_frame(&mut body, 5).await;
    assert!(text.starts_with("event: update\ndata: "), "{text:?}");
    let json_start = text.find("data: ").unwrap() + "data: ".len();
    let line_end = text[json_start..].find('\n').unwrap() + json_start;
    let snapshot: serde_json::Value = serde_json::from_str(&text[json_start..line_end]).unwrap();
    assert_eq!(snapshot["live_count"], 1, "{snapshot}");
    assert_eq!(snapshot["live"][0]["id"], "req_live", "{snapshot}");
    assert_eq!(snapshot["live"][0]["model"], "gpt-5", "{snapshot}");
    assert_eq!(snapshot["recent"][0]["id"], "req_done", "{snapshot}");
    assert_eq!(snapshot["recent"][0]["status"], "success", "{snapshot}");
    assert!(snapshot["requests_total"].is_number(), "{snapshot}");
}

#[tokio::test]
async fn a_change_after_connecting_is_pushed_as_the_next_frame() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let request = Request::builder()
        .method("GET")
        .uri("/api/v1/requests/stream")
        .header("host", "localhost")
        .body(Body::empty())
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut body = response.into_body();

    // Drain the first frame (the connect-time snapshot: nothing running).
    let text = read_until_frame(&mut body, 5).await;
    let first_json = frame_json(&text);
    assert_eq!(first_json["live_count"], 0, "{first_json}");

    // A request finishes (moving the process counters), then another starts.
    // Every pushed frame carries the counters as of that frame — the hub's
    // broadcast snapshots hold zero there, so a missing stamp shows up as
    // totals falling back to 0 on the second frame.
    state.metrics.record_request("error");
    state.progress.started("req_after", "model-x", None);
    let second = read_until_frame(&mut body, 5).await;
    let second_json = frame_json(&second);
    assert_eq!(second_json["live_count"], 1, "{second_json}");
    assert_eq!(second_json["live"][0]["id"], "req_after", "{second_json}");
    assert_eq!(second_json["requests_total"], 1, "{second_json}");
    assert_eq!(second_json["requests_failed"], 1, "{second_json}");
}

async fn read_until_frame(body: &mut Body, seconds: u64) -> String {
    use http_body_util::BodyExt;
    let mut text = String::new();
    while !text.contains("\n\n") {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(seconds), body.frame())
            .await
            .expect("frame arrives before the timeout")
            .unwrap()
            .unwrap();
        if let Ok(data) = frame.into_data() {
            text.push_str(std::str::from_utf8(&data).unwrap());
        }
    }
    text
}

fn frame_json(frame: &str) -> serde_json::Value {
    let json_start = frame.find("data: ").expect("data line") + "data: ".len();
    let line_end = frame[json_start..].find('\n').unwrap() + json_start;
    serde_json::from_str(&frame[json_start..line_end]).unwrap()
}
